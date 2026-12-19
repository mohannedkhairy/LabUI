# LabUI Desktop — migration plan (v2, 2026-12-07)

Goal: move LabUI from a hosted web server to a **standalone desktop application**
for **Linux, macOS, and Windows**.

## Decisions (settled with user, 2026-12-07)

1. **Backend: full Rust rewrite** of the Python engine (not a sidecar).
2. **Frontend: React from day one** (no wrap-the-old-UI phase).
3. **PDF parsing: full local** — the desktop app must parse PDFs locally at
   docling-comparable quality, offline-capable.
4. **Phone/iPad: keep optional server mode** — the same engine can run
   headless on the workstation behind Tailscale Serve, as today.
5. **Clean app by default (2026-12-09):** desktop starts with independent,
   empty application data. It must not require or auto-import the web library,
   old conversations, manuscripts, notes or lab records. Opening an existing
   library remains an explicit optional compatibility path, not first-run policy.
6. **Navigation (updated 2026-12-11):** keep the main categories in BENCH-style
   horizontal tabs, with the active category's sub-navigation on the **left**.
   Small windows open those tools in a left drawer. Lab owns calendar/tasks/experiments/equipment;
   Research & AI owns library/research tools; Writing & Publishing owns
   writing/journal-fit/submissions. Lab display is an application-level action.

Consequence of (1)+(3): docling is a Python/torch library with no Rust
equivalent. The plan therefore includes a **Rust-native parsing workstream**
(PDF text extraction + ONNX layout/table/OCR models) with an explicit quality
gate and a documented fallback (§5). This is the single biggest technical risk
in the project and is scheduled early.

Honest scale: this is a rewrite of ~30k lines of behavior-dense Python plus a
React rewrite of 39 templates, plus a new ML parsing pipeline. Expect
**months, not weeks** — but structured so a usable app ships at Milestone 1
and every milestone is shippable on all three OSes.

---

## 1. Target architecture

```
┌─────────────────────────────────────────────────────────┐
│ Tauri 2 shell (Rust)                                    │
│  windows · tray · autostart · single-instance · updater  │
│  kiosk /display window + idle inhibit                    │
│  ┌───────────────────────────────────────────────────┐  │
│  │ React SPA (Vite + TS + TanStack + Tailwind)       │  │
│  └──────────────────────┬────────────────────────────┘  │
│                         │ REST + SSE (loopback, token)  │
│  ┌──────────────────────▼────────────────────────────┐  │
│  │ labui-engine (Rust binary, axum + tokio)          │  │
│  │  API · SQLite(FTS5+sqlite-vec) · ingest pipeline  │  │
│  │  scheduler (scout/corpus/auto-index) · jobs       │  │
│  │  ONNX parsing (layout/table/OCR) · LM Studio HTTP │  │
│  └──────────────────────┬────────────────────────────┘  │
└─────────────────────────┼───────────────────────────────┘
                          │ HTTPS (Tailscale/LAN)
                LM Studio GPU box (chat/embed/rerank)
```

**One engine binary, two modes** — this is how decision (4) stays cheap:

- **Desktop mode:** Tauri spawns `labui-engine` on a random loopback port with
  a per-launch token; the webview loads the React SPA; closing the app stops
  the engine (tray mode keeps it alive for scheduled jobs).
- **Server mode:** the *same binary* runs headless (`labui-engine serve
  --host 127.0.0.1 --port 8770`), serves the built SPA itself, and sits behind
  the existing Tailscale Serve + owner-identity check. systemd unit replaces
  the Python one at cutover. Phone/iPad keep working unchanged.

Single-writer rule: desktop and server modes must never run against the same
live data dir simultaneously (engine takes an advisory lock file; the wizard
explains this). Cross-device sync is explicitly out of scope for v1.

### Repo layout (new branch `desktop`, Python tree untouched)

```
LabUI/
├── engine/            # Rust workspace
│   ├── crates/
│   │   ├── core/      # config, data dirs, DB layer, migrations, domain types
│   │   ├── api/       # axum routers — mirrors the existing /api/* contract
│   │   ├── retrieval/ # FTS5 + sqlite-vec hybrid search, rerank client, web search
│   │   ├── ingest/    # PDF parse → chunk → embed → index; metadata recovery
│   │   ├── parsing/   # pdfium/mupdf text + ONNX layout/table/OCR (§5)
│   │   ├── knowledge/ # topics, findings extraction jobs, graph queries
│   │   ├── jfr/       # journals, corpus refresh, matching, submissions
│   │   ├── lab/       # tasks, experiments, equipment, attachments
│   │   ├── scout/     # Crossref/EuropePMC/arXiv weekly scout
│   │   └── lmstudio/  # chat/embed/rerank client, model listing, proxy compat
│   └── bin/labui-engine.rs
├── frontend/          # React SPA (Vite, TS, TanStack Router/Query, Tailwind,
│                      #   CodeMirror 6, KaTeX, local-SVG graph component)
├── desktop/           # Tauri 2 shell (Rust), bundler config, icons, updater
├── tests-parity/      # golden fixtures + dual-engine comparison harness (§6)
└── (existing Python tree stays as reference oracle until cutover)
```

### Key crate choices

| Concern | Choice | Note |
|---|---|---|
| HTTP/API | axum + tokio + tower | SSE for chat streaming (existing contract) |
| DB | rusqlite (bundled SQLite, FTS5) + sqlite-vec | **Same schemas, same files** — existing libraries open as-is |
| Vector search | sqlite-vec (static-linked C amalgamation) | Avoids extension-loading issues on Windows/macOS |
| PDF text | pdfium-render (or mupdf crate) | Reading order, text, images; replaces PyMuPDF |
| Local ML | ort (ONNX Runtime) | Layout/table/OCR models; optional local embed/rerank later |
| HTTP client | reqwest | LM Studio, Crossref, OpenAlex, arXiv, Europe PMC |
| Web search | scraper + engine fallbacks | Port `web_search.py` behavior (plain query, multi-backend, academic ranking, paced retry) |
| Scheduler | tokio-cron-scheduler | Scout weekly window, corpus refresh, auto-index poll |
| Folder watch | notify | Drop-in PDFs auto-index (replaces 120 s poll, keep poll fallback) |
| Images | image crate | Equipment photo validation/thumbnails (port size/MP limits) |
| Frontend | React 19, Vite, TS, TanStack Router/Query, Tailwind, CM6, KaTeX | Reuse existing design tokens from `tailwind.css` |

## 2. Data compatibility — the linchpin

Optional existing-library mode must still **open existing data unchanged**.
This compatibility work does not mean old data belongs in a clean app build:

- Keep every SQLite schema exactly: `rag.db` (papers, chunks, chunks_vec,
  citation_catalog, paper_year_evidence…), `knowledge.db` (kg_attempts,
  findings, topics…), JFR db (equipment, submissions, writing…),
  `publication_scout.sqlite`. No "improved" redesigns during the port.
- Keep file layout under `LABUI_DATA_DIR` (papers/, attachments, notes,
  imports manifests, sweep checkpoints).
- Keep citation-key policy (`author-year-v1`, aliases), paper IDs, and
  embedding identity rules (dim baked into vec table; remote Qwen3-4B/2560
  is the live config).
- Config compatibility is confined to explicit existing-library/headless mode.
  Clean desktop mode ignores legacy env files, environment data-path overrides,
  and development-repository manuscripts. Existing `.data/lm-studio-test` can
  still be deliberately opened in place; it is never bundled or auto-adopted.
- The Python app remains a **read-compatible rollback** until cutover.

## 3. API contract

Port the existing ~135 routes with the same paths/payloads (`/api/ready`,
`/api/rag/*` incl. SSE query stream, `/api/display`, `/api/scout/*`,
`/api/corpus/*`, `/api/workspaces/search`, equipment/library/writing APIs…).
The React SPA is written against this contract; keeping it identical means:

- the parity harness (§6) can diff Python vs Rust responses directly,
- server mode keeps any existing external consumers (e.g. the Auto Ontology
  pilot reads snapshots, MCP later) working,
- the old UI can still be served by the Python app against the same data
  during development.

New additions only where the SPA needs them: config/setup endpoints,
job-progress SSE, token auth middleware, health.

## 4. Frontend (React from day one)

**GitHub source follow-up (2026-12-10):** the user requested the dashboard and
global model picker from GitHub main@`4e97651`. Those are now ported as the
default `/` dashboard and a top-bar generator picker; actual independent-library
data is read through `/api/dashboard`. The pinned reference is distinct from
the local branch's workspace overviews. See `DESKTOP_HANDOFF.md` for remaining
linked-screen/search gaps; dashboard presence is not full workflow completion.

**2026-12-10 fidelity clarification:** the original live/source web UI is the
design and interaction reference. See `docs/DESKTOP_WEBUI_AUDIT.md` and the
source-fingerprinted `frontend/src/reference/webui.json`. Do not simplify away
screen-specific controls or merge the original tools without an explicit user
decision. Top navigation, global display and clean independent app data are
the user-directed adaptations; React/CodeMirror version changes are implementation
choices, not permission to change the editing/workflow contracts.

Screen inventory (from the 39 templates), built in milestone order:

1. **Shell:** top workspace navigation (Lab / Research & AI / Writing), contextual left tool links,
   global command palette (`/api/workspaces/search`), theme/appearance.
2. **Chat:** streaming answers, inline `[n]` citations + sources panel, web
   results tab, agent modes (gaps/evidence/matrix), saved sessions, model
   dropdown, scope badges from graph.
3. **Library + search + upload:** table with year/summary/reference details,
   hybrid search UI, drag-drop files/folders, auto-index progress panel.
4. **Knowledge graph:** port the existing local-SVG renderer (bounded nodes,
   spanning forest, pan/zoom, keyboard access, shareable URLs) to a React
   component; evidence inspector; findings exports (JSON/CSV).
5. **Writing:** CodeMirror 6 editor; port `writing_citations.js` semantics
   exactly (bare `@`, one-letter prefixes, debounce + abort/stale guards,
   alias keys, full-token insertion, ignore email/inline-code); preview
   bibliography dedupe; exports; Markdown + KaTeX.
6. **Lab:** tasks/experiments planner + calendar, equipment inventory
   (4 tabs, photos/PDFs, maintenance/vendor histories, due filters).
7. **Publishing:** journals list/search/add, manuscripts, submission timeline
   (stage graph, reviewer rounds, date editing, publication recording).
8. **Scout, notes, settings, /display kiosk** (canvas bubble loop ports
   directly; honors reduced motion).

Stack notes: TanStack Query for server state + SSE hooks; Tailwind reusing
current tokens so the app looks like LabUI, not a generic dashboard; no CDN
dependencies (graph/KaTeX/fonts bundled) — matches the existing privacy stance.

## 5. Parsing workstream (risk REDUCED by kickoff spike — 2026-12-07)

Requirement: full-local, docling-comparable PDF → structured text (sections,
reading order, tables, OCR for scans), feeding the existing chunker contract.

**Spike A result:** docling 2.145 ships a first-class ONNX Runtime engine, and
an **official ONNX export is published**:
`docling-project/docling-layout-heron-onnx` (model.onnx, 171 MB). No export
work is needed for layout. Verified on two real library papers: full docling
pipeline torch-vs-ONNX produced **identical output** (char counts + item
counts, ratio 1.000), ONNX faster on CPU. I/O contract for the Rust `ort`
implementation: 640×640 bilinear resize, raw **uint8** NCHW `images` +
int64 `orig_target_sizes` → labels/boxes/scores (300 queries, score-filtered)
in original page coordinates. ~0.7 s/page CPU.

Remaining plan:

1. **Text layer:** pdfium/mupdf extraction with coordinates; port the
   garbled-text detection (replacement/control chars) and header/title/author
   recovery heuristics (`header_metadata.py`, `paper_titles.py`,
   `paper_years.py` — these are pure text logic, very portable).
2. **Layout model:** consume the official ONNX export via `ort` (contract
   above). Models download on first run and cache in the data dir — keeps
   installers reasonable while staying fully local/offline after first run.
   Post-processing (cluster → reading order/sections) ports from docling's
   layout postprocessing stage (pure Python logic → Rust).
3. **Tables:** TableFormer v2 — check for an official ONNX export the same
   way; if absent, export from the installed torch model (spike at M2).
4. **OCR:** RapidOCR ONNX models via `ort` for scanned pages (docling's
   RapidOCR backend is already ONNX — closest parity path).
5. **DOI verification:** port Crossref title/author matching (`doi_metadata.py`).

**Quality gate (end of M2):** benchmark the Rust pipeline vs docling on ~50
real library papers (mix: text PDFs, table-heavy supplements, scanned/OCRed,
RSC covers, two-column). Metrics: section detection, chunk boundary quality,
table text fidelity, title/author recovery, downstream retrieval spot-checks.

**Fallback if the gate fails:** keep a *single narrow* Python worker
(`docling-parse` sidecar) used only for parsing, everything else Rust. This
bends decision (1) minimally and locally; it is the escape hatch that keeps
the overall rewrite on schedule. Decision point with user at the gate.

## 6. Parity & test strategy (replacing the 301-test safety net)

- **Fixture corpus:** export anonymized/fixture DBs + PDFs from the live
  install (papers metadata, chunks, findings, equipment, submissions, scout
  reports). Live private data never enters Git (existing policy).
- **Golden API tests:** for each route group, record Python responses on
  fixtures; Rust integration tests assert identical shapes/values. The
  existing 301 Python tests become the spec catalog — port them group by
  group (scout window policy, citation keys, linking path resolution, sweep
  checkpoint semantics, equipment validation, submission workflow rules…).
- **Dual-run harness** (`tests-parity/`): boots both engines against copies
  of the same fixture DB, diffs responses for a scripted session (search →
  chat scope → link → export). Chat generation itself is remote/model-
  dependent; compare request payloads to LM Studio, not sampled text.
- **Ingest parity:** same PDF through Python and Rust pipelines → compare
  chunk counts/text hashes within tolerance; retrieval top-k overlap checks.
- Frontend: Vitest + Testing Library for components (citation autocomplete,
  timeline rules, palette), Playwright smoke per OS in CI.
- CI matrix (ubuntu/macos-14 arm64/macos-x64/windows): engine tests, frontend
  tests, Tauri bundle build, installer smoke.

## 7. Milestones (each shippable on all 3 OSes)

| # | Scope | Rough effort* |
|---|---|---|
| **M0** | Skeleton: Tauri shell + engine binary + React shell; config/data-dir wizard; adopt existing data dir; CI matrix + installers; loopback token; single-instance + DB lock | 1–2 weeks |
| **M1** | **Read path + chat:** library browse, hybrid search (FTS5+vec+remote rerank), streaming chat with citations/sources/web results, sessions, model dropdown, workspaces shell + palette. Parsing workstream started (text layer + layout export). | 3–4 weeks |
| **M2** | **Ingest:** upload/drop-folder → parse → chunk → remote embed → index; metadata recovery (titles/authors/years/DOI); summaries; auto-index watcher; **parsing quality gate** (§5) | 3–5 weeks |
| **M3** | Knowledge graph read side + evidence inspector + exports; findings extraction jobs (remote chat model, schema-enforced, checkpointed — port sweep semantics incl. anti-starvation & per-chunk resilience); scoped chat | 3–4 weeks |
| **M4** | Writing editor + citations + preview/export; notes; Lab tasks/experiments/calendar | 3–4 weeks |
| **M5** | Equipment inventory (photos/PDFs/history); journals/corpus refresh + matching; manuscripts/submissions timeline | 3–4 weeks |
| **M6** | Scout + scheduler + catch-up; /display kiosk + tray/autostart; server mode hardening + systemd cutover on the workstation; updater + signed releases; polish (notifications, drag-drop, deep links) | 2–3 weeks |

\* With agent-assisted development at the current working pace; the parsing
workstream and submission-workflow parity are the widest error bars. Total to
full parity: **~4–6 months**. First daily-usable app (chat + library over the
existing index): **~5–6 weeks** — the existing library is already indexed, so
M1 delivers real value before ingest is ported.

Cutover rule: the Python service keeps running until the milestone covering a
feature reaches parity; the workstation switches to server mode only at M6
(or earlier per-feature with the dual-run harness green). Rollback = restart
the Python service; data is unchanged throughout.

## 8. Risks

| Risk | Severity | Mitigation |
|---|---|---|
| Rust parsing never reaches docling quality | ~~High~~ **Reduced** | Kickoff spike: official ONNX layout export gives EXACT docling parity on 2 real papers (§5). Remaining: tables/OCR/postprocessing; M2 gate on ~50 papers; narrow Python parse-worker fallback still available |
| Rewrite drifts from Python behavior (scout windows, citation keys, workflow rules) | High | Golden tests + dual-run harness; port the 301 tests as spec; no schema "improvements" mid-port |
| Scope/time overrun (full rewrite + React + ML pipeline at once) | High | Milestones ship independently; M1 value early; Python stays live until parity |
| ONNX model export/licensing (docling models, TableFormer, RapidOCR) | Med | Verify licenses at M1 (docling models: CDLA-Permissive-2.0; RapidOCR: Apache-2.0); export scripts checked into tools/ |
| WebView divergence (SSE, CM6, SVG, uploads) | Med | M0 smoke on all three OSes; Playwright per-OS CI |
| sqlite-vec / bundled SQLite build on Windows+macOS | Med | Static-link amalgamation; CI builds installers from M0 |
| Two writers (desktop + old service) | Med | Engine lock file + wizard that detects a running Python service and offers to stop it |
| Local embed/rerank expectation creep | Low | v1 keeps remote-first ML (as live today); local ONNX embed/rerank is a post-parity option |

## 9. Out of scope for v1

- Cross-device sync (desktop ↔ workstation ↔ phone writes). Server mode is
  read/write on the workstation only; desktop adopts a local or shared-once
  data dir. Sync is a later project.
- Auto Ontology pilot integration (stays as planned against the structured
  records; the Rust engine keeps the same DB/API surface it consumes).
- Local GPU inference in the desktop app (LM Studio remains the model server).
- Mobile apps (phone/iPad continue via server mode + browser).

## 10. Immediate next steps

1. Create `desktop` branch; scaffold `engine/`, `frontend/`, `desktop/`
   workspaces; CI matrix building empty installers on all 3 OSes (M0).
2. Export fixture DBs + a ~50-paper parsing benchmark set from the live
   install into `tests-parity/` (private data stays out of Git).
3. Spike the two scariest unknowns in parallel:
   a. docling-layout-heron → ONNX export + `ort` inference on one real PDF;
   b. rusqlite + statically linked sqlite-vec opening the live `rag.db`
      read-only and reproducing one hybrid search result set.
4. Freeze the API contract list from the Python routers (route inventory
   with payload examples) as the porting checklist.
