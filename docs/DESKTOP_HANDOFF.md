# LabUI Desktop — workstream handoff

**Read this first when picking up the desktop-app work.** Companion documents:
`docs/DESKTOP_APP_PLAN.md` (v2 architecture + milestones, decisions settled
with the user 2026-12-07) and the root `SESSION_HANDOFF.md` (state of the live
Python app — still the running system).

The generator and manuscript wording changes are implemented in both
versions. Chat and the picker identify the provider. The writing editor
offers Create manuscript or Update manuscript. The original status keys,
tracker route and project link are preserved.

R4–R7 are implemented and tested locally in both versions. Library review
now previews folder matches and possible title repairs without writing.
Scout checks phrases within a single field, shows off-topic counts and
records scan triggers. Repeating the same successful search within 30
seconds does not queue a second scan. Historic triggers remain unknown.

W8–W10 are implemented locally in both versions. The Writing overviews,
manuscript registries and desktop dashboard distinguish in-progress and
published manuscripts from active submissions. The path now shows Revision
submitted, repeat review and optional proofs. The WebUI timeline shortcut
opens the date editor. See the audit for fixture results.

W11 is implemented locally in both versions. Manuscripts now have ordered
authors, corresponding author, planned journal and HTTP(S) file links.
The target leaves submission history unchanged. Writing preserves the
details. Desktop quick creation shares the registry fields. The WebUI
and desktop reject stale edits and retain drafts for recovery.

The [P2 interactive checks](WEBUI_AUDIT_2026-12-15.md#p2-interactive-verification--18-december-2026)
passed in isolated Chromium and Linux Tauri/WebKitGTK sessions. Fixed the
native permission failure for manuscript links and preferences, and the
WebUI timeline keyboard focus loss. The new permission tests cover the
main window, the local setup wizard and an unrelated port. Both creation
paths, read-only links, stale drafts, journal and paper recovery, Library
and Scout, equipment and Planner, generator and Writing actions passed.
All 675 automated tests passed including socket tests, the private offline
replay and sidecar lifecycle. Both staged engine copies and 382 frontend
files matched. External services were simulated for these UI checks.

Desktop Manuscripts now supports indexed-paper search, paginated offline
metadata lookup, all six paper relationships, notes and source-page links.
Open Evidence on a registry row or choose Manuscript evidence from the
command palette. Project Assistant uses the same tracker links. The editor
keeps manuscript changes separate from link and note saves.

All 680 automated tests passed, including the offline replay and sidecar
lifecycle. Chromium covered both search modes, draft protection, removal
and relinking with both clips intact. Linux Tauri/WebKitGTK covered offline
pagination, a competing note edit and read-only reopening. WebKit reader
and split review passed. The staged engine copies and all 382 frontend
files matched. These checks used disposable libraries and simulated models.

Desktop Library maintenance is implemented locally: Re-OCR repairs, retry
of failed indexing, atomic search-index rebuilds with stop/progress, and
on-demand paper summaries with cached/legacy reading, missing generation,
per-paper regeneration, selective retry and stop. The Upload and Library
pages expose these controls with read-only and indexing guards and provider,
model and cost confirmation. A native disposable fixture passed OCR, retry,
rebuild, summary caching/failure/retry and failure retention, and the
extended desktop Chromium smoke passed summary regeneration and rebuild
confirmation. Python 357, frontend 107, Node 35 and Rust workspace 189 tests
passed (1 ignored); both staged engine copies and all 382 frontend files
match. On 2026-12-18 the user confirmed two real-record edits in the live
Python library: a live experiment record was linked to its manuscript, and
a live manuscript's ACS Nano drafting/withdrawal history was dated
2026-11-03 from its recorded transition timestamps (user may edit later). A
private SQLite backup was kept and integrity checks passed; equipment updates
remain for the user. The live service was not restarted. Keep the demo
question unsent. No commit, push or deployment.

Rust headless private-access parity is implemented locally: `LABUI_ACCESS_POLICY`
now enforces Python's `owner_login` / `Tailscale-User-Login` check and
unforwarded loopback rule, with the same 403 detail, while standalone desktop
mode keeps its per-launch token. A new `labui-api` test covers owner,
non-owner, forwarded, loopback IPv4/IPv6, missing/invalid policy and SPA routes.
Rust workspace 190 passed (1 ignored); Python 357 passed; the debug engine was
rebuilt and both staged engine copies match it. No live restart, record change
or model-setting change; the preview was not restarted.

The hosted Python WebUI was then recovered with explicit user authorization:
the old uvicorn process (PID 422872) had older Python modules in memory while
Jinja templates auto-reloaded from disk, causing 500s on Equipment,
Manuscripts, Manuscripts/New and Submission detail. Live SQLite DBs were
privately backed up and integrity-checked; only `labui.service` was restarted
(uvicorn PID 3830923; LM Studio adapter PID 994 unchanged). Startup applied the
additive JFR schema additions, 56 GET routes passed with no 500s, readiness is
ok with reranker ready, and the confirmed records stayed intact. The desktop
preview was not restarted; no record values or model settings changed.

### Earlier checks

**P0 acceptance is closed (2026-12-16).** `~/labui-check-models` completed two
fresh consecutive serial-reranking passes, each with all 15 stages including
reranked search and cited Chat, exports, restart persistence and unchanged
source PDFs. Private artifacts:
`~/.cache/labui-acceptance/labui-acceptance.niyetv80` and
`~/.cache/labui-acceptance/labui-acceptance.mnf11r08`. Earlier failed
artifacts were kept (`wsczi8v9` failed while the live service's background
`ingest.build_index` loaded embeddings and evicted the reranker; `wi94yh08`
failed at chat reranking; `u_6pnnco` failed Python readiness during a transient
LM Studio load HTTP 500). No hosted restart, model-setting change, live-data
change, commit, or push occurred.

**P0 item 3 closed locally (2026-12-17).** An isolated Python WebUI on a
private copy of the acceptance library exercised GET/POST `/api/rag/search`,
Chat `/api/rag/query`, independent writing citation lookup routes and a timed
40-passage full serial reranker batch against real LM Studio. Both search
routes ranked 3 results with no warning; Chat streamed cited results with
`citations_ok:true` and no warning; 40/40 reranker requests succeeded in
6.43 s total (median 129 ms, max 476 ms). Controlled outage/recovery coverage
now includes the Chat SSE path. Details and private artifact paths are in
[the audit follow-up](WEBUI_AUDIT_2026-12-15.md).

**P0 item 4 closed locally (2026-12-17).** Synthetic-policy isolated WebUI and
live read-only checks confirmed direct loopback access, owner access, and 403
for forwarded non-owner/anonymous requests (the 7 `test_private_access.py`
tests pass). Disposable fixture deletions verified non-owner write denials for
journals, notes, clips, review items, tasks, experiments, writing files/assets/
projects, links, sessions/memory, equipment files and papers; owner deletes
removed only intended rows/files, referenced journals returned 409, notes kept
on folder/experiment deletion, and equipment records survived file removal.
Headless Chromium verified journal and paper `confirm()` cancel/accept on real
templates. P0 item 4 evaluated recoverable deletion: there is no trash/restore
or deleted-content backup, so papers/journals are hard-deleted immediately;
the later P2 implementation is documented in
[the audit follow-up](WEBUI_AUDIT_2026-12-15.md). Evidence:
private cache artifacts `labui-p0-item4.qyeflsbv/report.json` and
`labui-p0-item4-proxy.json`; live service/data/model settings and proxy were not
modified.

**P2 equipment upload validation fixed locally (2026-12-17).** Corrupt image
data raising PIL `SyntaxError` in `jfr/equipment.py:validate_file` now converts
to `EquipmentError`, so malformed PNG uploads return 422 instead of an ASGI
500/connection reset. Added a corrupt-PNG case to `tests/test_equipment.py`;
all 21 equipment tests and the full Python suite (331 tests) pass. No hosted
restart or live-data change.

**Current assessment:** read [DESKTOP_REVIEW.md](DESKTOP_REVIEW.md) before
relying on older milestone or model-readiness claims. The desktop is a partial
port with all 23 original navigation destinations. Tests run on independent
fixtures. The existing preview predates this build. No migration or cutover.

The audit corrected false Chat completion, unsafe/stale document writes,
credential exposure on launch, unauthenticated graph exports, graph refresh
data loss, missing scoped evidence Chat and several release-build assumptions.
The matching engine now reports its bound loopback port on stdout; the shell
sends credentials over stdin. Rebuild both before trying a new preview.

**Real-model gate closed 2026-12-16** by two fresh consecutive serial-reranking
passes of `~/labui-check-models` (see the 2026-12-16 entry below). Earlier
failures are recorded in the audit and review documents; keep retries
explicit and preserve private evidence.

**Primary reference confirmed by the user:** GitHub **`latest@6021832`** is the
closest to the finished app. Use it as the main behaviour/UI reference; keep the
previously requested main@4e97651 dashboard/model-picker reference as a specific
exception, not a reason to replace latest's newer graph/scout/workspace features.

**Latest navigation correction from the user:** keep Lab / Research & AI /
Writing & Publishing tabs at the top, but move their subheadings/tool links to
the **left**, as before. The older all-horizontal navigation entries below are
historical, not the current direction. Dashboard, model picker, Display and
Settings remain global top-bar actions.

**Latest source correction from the user:** use GitHub for the missing dashboard
and global model selector, not only the local web checkout. Fetched `origin/main`
at `4e97651c9b004ed5c4d8778bb35c7451b8527c40`; pinned read-only source snapshot:
`/tmp/opencode/labui-github-main-reference-20261210/source/`, manifest alongside
it. No pull/merge/checkout of working files. `main` and the local `desktop` base
are diverged (main is three commits ahead/five behind the base), so do not
overwrite the working tree wholesale or assume its workspace/provider behaviour
is identical. GitHub `main`'s `base.html` has the global generator picker in the
shared status footer. `dashboard.html` has a focus card, paper/manuscript/
submission/journal counters, review queue, research memory, manuscript list,
conversations and notes; this is distinct from the local workspace overviews.
Port those UI pieces while retaining the user's top navigation, workspace
ownership, global Display and independent data.

**Older local/native provider expansion remains deferred.** The preliminary, unverified provider
changes were preserved in
`/tmp/opencode/labui-provider-wip-preserved-20261210/` (13 files + manifest), then
only those assistant-authored additions were removed from the active source.
The engine does not expose or claim working Ollama/native RAG providers. That
separate work needs validation, discovery, settings integration and parity tests
before reuse. **The newly requested cloud-generation integration is now implemented
separately**, without restoring that WIP: see the 2026-12-12 entry below. Retrieval
embeddings/reranking remain independent LM Studio clients.

Design review (2026-12-10): `docs/DESKTOP_DESIGN_CHECKLIST.md` tracks the remaining
fresh-app setup/import, shared visual system, missing screens, workflow safety,
accessibility and release work. The top navigation is complete; the visual
language has not yet been applied consistently throughout all page content.
The original web UI is authoritative for the remaining design/interaction work;
see `docs/DESKTOP_WEBUI_AUDIT.md`, not just the older milestone completion claims.

## Mission

Rewrite LabUI as a standalone cross-platform desktop app: **Tauri 2 (Rust)
shell + React SPA + full-Rust `labui-engine` binary**, full-local PDF parsing
(ONNX), with an optional headless **server mode** (same binary) so phone/iPad
access via Tailscale Serve survives. User decisions (do not relitigate without
asking): full Rust rewrite (not a Python sidecar), React from day one, full
local parsing bundle, keep server mode.

**Latest user direction:** the desktop build is a clean independent app, not an
automatic migration of the web installation. Use top category tabs and left sub-navigation, keep library
and submissions out of Lab, and promote Lab display to an application-level
action. Existing-library compatibility remains optional and testable.

## Current state (update every session)

- Branch: `desktop` (created from `improved` @ 6021832, same as `origin/latest`).
  **No commits made yet** — project policy: no commit/push unless the user asks.
  All new work is untracked/working-tree only.
- The live Python app is UNAFFECTED: `labui` systemd user service still runs
  from this working tree; new directories (engine/, frontend/, desktop/,
  tests-parity/) don't touch it. Do not restart/stop live services for this
  workstream without asking.
- Live data: `LABUI_DATA_DIR=.data/lm-studio-test`
  (818 papers; rag.db uses remote Qwen3-4B embeddings, 2560 dims). Spikes must
  open live DBs **read-only**.
- Config source: `~/.config/labui/labui.env` (private hosts — never copy values
  into Git-tracked docs/fixtures) is **legacy/headless mode only**.
- Current native preview uses independent app data at
  `~/.local/share/com.labui.desktop/library` with `--standalone --allow-writes`.
  Confirmed empty at launch (papers, chats, tasks, experiments, equipment,
  manuscripts, submissions, notes and writing projects). The preview selection
  was backed up before updating `~/.config/labui-desktop/config.json`.
- Add papers (`/research/upload`) is now a real screen backed by distinct
  paper-import and chat-attachment APIs; dashboard “Add papers” lands there.
- Library follows the original three-pane organiser and opens the local PDF
  reader with saved highlights/figure clips. Split review and explicit metadata
  correction are now implemented; see the acceptance/review entry below.
- Headless mode now enforces `LABUI_ACCESS_POLICY` (`owner_login` vs
  `Tailscale-User-Login`, unforwarded loopback exception, 403 detail matching
  Python); standalone desktop mode remains token-protected and ignores it.

## 2026-12-16 — P0 acceptance and P1 workflow, ranking, and review preview

- **P0:** Two fresh consecutive `~/labui-check-models` runs passed all 15
  stages with Python clients, serial reranking (`rerank_concurrency=1`),
  reranked search and Chat, citations, notes, Markdown/BibTeX/offline HTML,
  restart persistence and unchanged sources. Evidence:
  `labui-acceptance.niyetv80` (run 1) and `labui-acceptance.mnf11r08` (run 2).
  Failure artifacts retained for `wsczi8v9` (live background auto-index
  embedding load evicted reranker during search), `wi94yh08` (chat rerank), and
  `u_6pnnco` (transient LM Studio HTTP 500 during Python readiness).
- **P1 journal recommendations:** prior same-manuscript rejections are marked
  `previously_rejected`, rank `null`, and appended after ranked results; both
  UIs hide them by default with an explicit toggle and score-spread/evidence
  labels. Python and Rust regression tests pass (`labui-journals`: 7 tests).
- **P1 W1–W2:** per-attempt `manuscript_number` and `revision_suffix` with
  additive migration in Python and Rust; last-transition correction requires an
  audit note, validates state/history, preserves transitions, and writes a
  `submission_correction` audit row. Python workflow tests and `labui-lab`
  (17 tests) pass.
- **P1 R2–R3:** read-only `/library/review-preview` in both implementations
  reports verified duplicate candidates and DOI/year/abstract enrichment
  suggestions with explicit `external_lookups:false`, `records_modified:false`;
  no merge or DB write. Rust API tests 29 passed/1 ignored; frontend 81 tests,
  typecheck and production build pass; Python/Rust organiser/reader parity
  27/27 exact.
- Full checks: Python 329 tests OK; Rust workspace 169 passed/1 ignored;
  `git diff --check` clean. No deployment, hosted restart, model-setting edit,
  record merge, external title lookup, commit or push. The native desktop
  preview was not restarted.

## 2026-12-15 — Project assistant on desktop and WebUI

See [Project assistant](PROJECT_ASSISTANT.md) for usage, scope, limits and storage.
Both backends bind each project chat to one writing project or manuscript.
The React and Jinja interfaces use the same project review dialog. Existing
library and tracker schemas stay unchanged. The Python source now includes
the feature. The live service was not restarted and its data was not migrated.

Verification passed for 111 tests across the selected Python suites, three
shared dialog tests, 81 frontend tests, 154 offline engine tests, one native
preferences test and three archived evidence replays. The source inventory
was refreshed for the new static files and three changed templates.
All 382 current web assets and the engine matched the desktop build.
Keep the Python fixture environment separate from Cargo runs. Eleven
socket-dependent engine tests, native startup, browser interaction and
live LM Studio evaluation remain unverified here.

## 2026-12-15 — Citations, planner drafts and Chat follow-ups

- Chat uses the same Markdown-aware parser for reference numbering and
  validation. Both `[1–3]` and `[1 – 3]` cover all three papers. Invalid
  groups produce a warning instead of contributing partial references.
  The Writing audit counts matching library IDs, keys and aliases and lists
  missing keys. These checks establish source linkage only.
- Task and experiment editors guard Close, navigation and unload. After
  600 ms without typing, a recovery copy goes to the selected desktop
  library's `planner-drafts` directory. Open the same item or New task /
  New experiment to recover an unfinished draft. Each existing item has its
  own copy. Each kind has one new-item slot. Save commits the form and
  clears the copy. Discard removes the copy. A stale copy can be downloaded.
  Task and experiment PUT requests now require the detail GET's `revision`
  as `base_revision`. Saving checks the row inside the write transaction,
  including changes from the mirrored Notes editor.
- Regular Chat can include up to four recent completed exchanges within
  12,000 characters, including source IDs and titles. A checkbox controls
  inclusion. Cloud history requires confirmation for each follow-up.
  Paper-scoped requests exclude history. The history is only for generation.
  Search still uses the current question. Uploads, web snippets and style
  samples are not replayed separately. Earlier answers may quote them.
- The local desktop build is refreshed. All 382 current web assets and the
  engine matched their staged copies. Passed 81 frontend tests, 153 offline
  engine tests, one native preferences test and three archived evidence
  replays on temporary copies. Vite still warns about large bundles.
  Eleven engine tests could not open local sockets. Native launch, the
  extended desktop smoke test and live LM Studio verification remain open.
  The browser script passed syntax checking. No preview restart, live
  application edits, commit or push.

## 2026-12-14 follow-up — Global search and command palette

- Use Ctrl+K, Command+K, the header magnifier or Dashboard → Search
  everything. Arrow keys select, Enter opens and Escape dismisses. The
  palette lists all 23 workspace destinations, the agent selector, Phrase
  bank, global utilities, appearance options and write-enabled actions.
  The separate `/lab` manuscript evidence screen is still pending and is
  omitted. The existing navigation guard protects draft transitions.
- Authenticated `GET /api/workspaces/search` uses only the selected desktop
  library. It searches tasks, experiments, equipment, manuscripts, writing
  projects and papers. It accepts 2–120 characters, returns 12 records by
  default and caps results at 30. Unicode folding and literal matching
  cover names, citation keys and metadata. No model, index write or catalog
  sync is needed. Results favor citation key prefixes, title prefixes and
  the current workspace. Equipment details now have direct links.
- Passed 76 frontend and 146 offline engine tests, one native preferences
  test and three archived evidence replays. The new tests check request
  cancellation and late results, read-only commands, link targets, ranking,
  optional catalog data, literal punctuation, fresh and damaged stores.
  Build order was frontend, engine, desktop. All 382 staged web assets and
  13 writing references matched. Vite still warns about bundle size.
  Inventory, pinned GitHub UI, appearance, browser script syntax and tracked
  whitespace checks passed. Logs are under `/tmp/opencode/labui-global-*.log`.
- Loopback still returns EPERM. Eleven socket-dependent tests were excluded.
  Native startup remains ignored. Run the extended browser scenario for
  keyboard navigation, theme changes, record opening and draft protection
  on a socket-enabled host. Large-library latency and real-model acceptance
  remain open. No preview restart, live library changes, commit or push.
- Next workflow gap is indexed-paper lookup and linking in the manuscript
  editor. Keep that separate from the legacy evidence page.

## 2026-12-14 follow-up — Workspace overviews

- The three header tabs now open `/spaces/lab`, `/spaces/research` and
  `/spaces/writing`. Overview comes first in each sidebar. Dashboard remains
  the global home. All 23 labels, paths, positions and owners match the
  inventory from `latest@6021832`. Interaction and visual checks remain open.
- Authenticated `GET /api/workspaces/{space}` reads a snapshot per local
  database. It uses bounded lists and creates no stores on first use. The
  pages distinguish unavailable data from an empty library and gate creation
  on write access. Lab links to planner editors and closed experiment history.
  Research supports agent preselection, saved conversations, memory previews
  and the existing scout with explicit scans and report links. Writing keeps
  projects, manuscripts and submission records separate.
- Passed 71 frontend tests, 143 offline engine tests, the native preferences
  test and three archived evidence replays. The sandbox denies loopback
  sockets (EPERM). Eleven socket-dependent engine cases were excluded. Native
  startup remains ignored. The extended browser smoke passed syntax checking
  only. No new inference or interactive verification. No preview restart,
  live data changes, commit or push.
- Frontend, engine and desktop builds passed in order. All 382 frontend and
  13 writing reference files matched the staged debug copies byte for byte.
  Vite still reports a large bundle. Inventory, GitHub reference, appearance
  and tracked whitespace checks passed. See `/tmp/opencode/labui-spaces-*.log`.
- Recheck the three overview flows in the browser and run the outstanding
  direct LM Studio acceptance on a socket-enabled host.

## 2026-12-14 follow-up — Writing style and phrase bank

- Open Writing & Publishing → Writing style. The dashboard Phrase bank link
  also works. Samples live in the selected library's `rag/style` directory.
  Plain text and Markdown are supported up to 2 MB per sample. Creation is
  atomic and collision-safe. Deletion checks the content revision. Hiding a
  sentence updates `.phrasebank-hidden.json` without modifying the prose.
- Rust reads the original pack on demand. The cached matchers contain only
  reference material. No cache of personal sentences is written. A regression
  checks all 165 reference sentences against the original Python result from
  `latest@6021832` using an ordered digest of IDs, moves and matched patterns.
  All agreed, including 98 matches and 67 unmatched sentences. The reference
  has 39 moves, 151 matchable patterns and 16 connective benchmarks.
- The desktop uses a React phrase browser in place of an HTML iframe. The
  writing editor's Phrases panel offers section-specific patterns plus general
  ones and selects the first slot on insertion. Personal and published examples
  remain separate. Tauri stages the reference Markdown beside the frontend.
- Style Writer uses the writing standard. Select Review writing samples in Chat
  and explicitly include the preview for one turn to share personal text.
  Newest samples come first, capped at 12,000 characters. Hiding a misclassified
  sentence only affects the bank. The preview uses the original samples.
  Changed excerpts require a new review. Cloud sharing also asks for confirmation.
  Graph-scoped questions and other agents reject sample revisions.
- 65 frontend tests, 139 offline engine tests and one native preferences test
  passed. Eleven socket tests were excluded after loopback returned EPERM.
  The ignored offline evidence replay passed separately for all three captures.
  The native startup test remains ignored. Frontend, engine and desktop builds
  passed in order, with 382 frontend and 13 reference files verified byte for
  byte. Inventory, GitHub reference, appearance and browser script syntax checks
  passed. Logs are under `/tmp/opencode/labui-style-*.log`.
- The extended browser smoke and real Style Writer generation still need a
  socket-enabled environment. No inference calls, live changes, preview restart,
  commit or push.

## 2026-12-14 follow-up — Research memory

- Open Research & AI → Research memory or follow the dashboard link. Add
  a local finding, hypothesis, question, insight or note. Save to memory on a
  completed Chat answer stores the full text as a note with a conversation link.
  Automatic extraction and injection into Chat prompts remain unimplemented.
- Listing returns the latest 200 items. Keyword search is local by default.
  Indexing sends one selected memory to the configured embedding server after
  confirmation. Semantic search sends only the submitted query and merges the
  vector and full-text rankings, returning up to ten matches. Search leaves
  access counters unchanged, including in read-only mode. There are no model
  calls on page load. Old indexes without a model ID can only be checked for
  matching dimensions. Use the same embedding model for those indexes.
- Tests exercise legacy text data, read-only storage, ranking with fixture
  vectors, duplicate/stale indexing, rollback on an index deletion failure
  and reopening. Verify the Chat and memory flow interactively and run a
  real embedding check when sockets work. Writing style was subsequently added above.

- 63 frontend and 136 engine workspace tests passed. Eleven socket-dependent
  tests were excluded because the loopback preflight still returned EPERM.
  The ignored evidence replay passed separately on three captures. One native
  preferences test passed and the native startup test was ignored. Frontend,
  engine and shell builds passed. All 378 staged files matched. Browser smoke
  syntax, appearance and reference checks passed. Logs are under
  `/tmp/opencode/labui-memory-*.log`. No LM Studio or cloud inference, service
  or preview restart, changes to the live library, commit or push.

## 2026-12-14 follow-up — priorities 1 and 2

- The socket preflight returned EPERM for IPv4 and IPv6. This follow-up made
  zero LM Studio or cloud inference calls. All three private offline evidence
  replays passed again. The fresh acceptance procedure above is still pending.
- Writing & Publishing now has an independent Manuscripts registry with add
  and edit forms. Dashboard and writing links open records. The History link
  filters submission attempts and preselects the manuscript for a new attempt.
  Attached clips open the paper reader. Journal recommendations retain the ID.
- Tracker edits and updates from a linked writing project compare a revision
  of the stored row inside the write transaction. A stale editor keeps its text.
  The registry preserves figures, abstract format, ID and creation date. New
  custom IDs use up to 128 ASCII letters, digits, hyphens, underscores or dots
  with no leading dot. The original inline submission flow still works.
- 61 frontend tests, 35 API tests and 16 lab tests passed. Five socket-based
  tests were explicitly excluded. Reference, inventory and appearance checks
  passed. The extended browser script passed syntax checks. Verify dashboard →
  registry → edit → history interactively, then finish indexed-paper linking.
  See private logs under `/tmp/opencode/labui-registry-*.log`.
- Frontend, engine and desktop builds passed. Staged SPA files matched. One
  native preferences test passed and the isolated startup test was ignored.
  No preview or service restart, live-library changes, commit or push.

## 2026-12-14 verification and changes

- Two fresh serial attempts, before and after rebuilding, stopped at engine
  startup with EPERM. The sandbox denied socket creation even for loopback.
  No model received a request. Source hashes matched. Private reports remain
  in `/tmp/opencode/labui-acceptance.{s8rukdf9,c4er_253}/`. These are
  startup-only records. Duplicate model bundles from these attempts were
  removed after a temporary storage quota failure. Start fresh next time.
- Three offline replays passed on copies of the closed `.yog6qv0g` fixture
  using streams 1797220371256655126, 1797219957241304996 and
  1797219580268339227. Each checked 2560-dimensional stored-vector retrieval,
  BM25, saved answers, two linked sources, notes, draft citation keys and IDs,
  reopening and Markdown, HTML and BibTeX exports. See
  [the runbook](../tests-parity/README.md). Fresh model reliability is unknown.
- Manuscript create, replace and delete now use a pending JSON journal beside
  manuscripts.db and a transaction marker. Writable access reconciles interrupted
  operations and retains uncommitted new text in hidden recovery copies.
  Preserve the folder and journal on conflict. Six forced exits covered both
  sides of commit and repeated reopening. Legacy unjournaled files stay untouched.
  Tracker failures roll back project links. Duplicate names preserve existing
  manuscripts. Power loss across files or attached databases remains untested.
- Citation sync adds missing keys while retaining existing keys and aliases.
  Search also finds unsynced papers. A 1,101-paper regression checks bibliography
  coverage. Writing now uses CodeMirror 5 with inline completion, section tools,
  preview and manuscript linking. Chat accepts temporary PDF and text excerpts outside
  graph scope. Image attachments and complete offline math/figure rendering remain.
- All 59 frontend tests passed. Frontend, engine and shell debug builds succeeded
  in order and staged SPA files matched. One shell test passed and the isolated
  startup test was ignored. The engine workspace passed 133 tests with 11 EPERM
  failures in localhost fixtures and one ignored replay run separately above.
  Final log is `/tmp/opencode/labui-14-repeat.log`. Inventory, GitHub reference
  and appearance checks passed. The acceptance and browser scripts passed syntax
  checks. Chromium also hit the socket restriction. Run interactive smoke tests
  on the rebuilt app before signing off on editing, attachments or publishing.
- Work remains local on `desktop`. No commit, push, preview restart, live Python
  changes or library migration. Six destinations were missing before the registry follow-up above.

## Environment (this workstation)

- Node v26.14.0, npm 11.21.3, pnpm (mise-managed). Python 3.12 venv at
  `submission_strategy/.venv` (docling 2.145.0, torch 2.15.0+cpu, sqlite_vec).
- Tauri Linux deps present: webkit2gtk-4.1, gtk3, libsoup-3, javascriptcoregtk-4.1.
- Rust: installed via rustup during kickoff (stable, minimal profile) —
  `source ~/.cargo/env` if cargo is not on PATH.
- LM Studio chat, embedding and reranking are remote. Check connectivity per session.

## Progress log

### 2026-12-07 — kickoff (M0 + spikes)

- [x] Plan v2 written and decisions settled (`docs/DESKTOP_APP_PLAN.md`).
- [x] `desktop` branch created.
- [x] Rust toolchain installed (rustup stable 1.100.1; `source ~/.cargo/env`).
- [x] Scaffold landed: `engine/` (core/api/labui-engine/spike-search crates),
      `frontend/` (React 19 + Vite 7 + Tailwind 4 + TanStack Query, builds),
      `desktop/` (Tauri 2 shell, icons generated), `tests-parity/`,
      `.github/workflows/desktop.yml` (4-OS matrix).
- [x] Engine tests pass (5): static sqlite-vec KNN, missing-DB guard, lock
      exclusivity, env parsing, token auth.
- [x] **Spike B PASSED — exact parity** on the live library (818 papers,
      21,441 chunks, remote Qwen3-4B 2560-dim embeddings): title/BM25/dense
      arms + RRF fusion identical between Python and Rust for two queries
      ("nanobubble stability in high salinity brine", "CO2 nanobubble enhanced
      oil recovery extra-low permeability reservoirs"). Outputs + differ in
      `tests-parity/out/` + `spike_b_diff.py`. rusqlite bundled SQLite +
      statically linked sqlite-vec 0.1.9 opens the live rag.db read-only.
- [x] **Spike A PASSED — official ONNX export, exact parity.** docling 2.145
      ships a first-class ONNX engine AND publishes
      `docling-project/docling-layout-heron-onnx` (model.onnx, 171 MB). No
      export work needed. Raw contract verified: inputs `images`
      (N,3,640,640) **uint8** (640×640 bilinear resize; rescale+normalize
      baked into graph) + `orig_target_sizes` (N,2) int64 [w,h]; outputs
      labels/boxes/scores (300 RT-DETR queries, filter by score) in original
      page coords. CPU ~0.7 s/page. Full docling pipeline torch-vs-ONNX on
      TWO real library papers (Cai 2024 CO2 nanobubbles; Cai 2015 fabrication):
      **identical markdown char counts and item counts, ratio 1.000**, ONNX
      faster (6.3s vs 7.7s; 5.0s vs 11.6s). Model cached in
      `.data/desktop-spike/models/layout-heron-onnx/` (gitignored).
      Script: `tests-parity/spike_a_onnx.py`. Scratch venv:
      `/tmp/opencode/spike-a-venv` (onnxruntime 1.32 + pymupdf + pillow;
      project venv untouched). Broader ~50-paper benchmark remains the M2 gate.
- [x] Engine standalone smoke: `/api/ready` reports rust engine, 818 papers,
      sqlite-vec v0.1.9, remote embed config from labui.env; SPA served (200);
      token auth enforced (401 without).
- [x] **Tauri window end-to-end smoke PASSED** (screenshot verified:
      `/tmp/opencode/labui-desktop-smoke.png`): native window shows the React
      shell, workspace switcher, green "Engine ready / rust v0.1.0", and the
      live library (818 papers) through the token-authed loopback API.
- [x] **Parent-death watchdog fixed + verified**: first smoke orphaned the
      engine when the shell was SIGTERM'd (Tauri Exit event doesn't fire on
      signals). Fix: shell spawns engine with `--watch-stdin` + piped stdin;
      engine exits on stdin EOF. Verified with SIGKILL of the shell: engine
      self-terminated, `.labui.lock` released. Works on all OSes (pipe
      semantics), survives even SIGKILL.

### M0 status: COMPLETE (local). CI workflow written but not yet run (needs a
push; no commits/pushes per policy). Next: M1 per plan §7.

### 2026-12-07 — M1 (read path + chat) landed

- [x] `engine/crates/retrieval`: embed (remote Qwen3), rerank (affirmative
      logprobs, concurrency 2), search (4 arms + RRF + diversify), graph
      (50-topic vocabulary exported to `topics.json`, fancy-regex lookaround
      matcher, kg_mentions candidates), websearch (DDG html+lite, academic
      ranking, paced retry).
- [x] `engine/crates/chat`: agents (11 exported verbatim to `agents.json`),
      prompt builder (Python-verbatim incl. NULL→"None" rendering), citations
      (ACS map/references/strip), validate, think filter, LM Studio client
      (stream SSE, model resolution), sessions (memory.db schema; write-gated).
- [x] `engine/crates/api`: /api/rag/{search,query(SSE),models,agents,status,
      papers/sample,paper,sessions,sessions/{id}} + /api/library.
- [x] **Full-search parity**: arms + graph + RRF fusion EXACT; final top-20
      SET-equal. Ordering among near-tied rerank scores is NOT reproducible —
      the Python engine itself reorders between identical runs (LM Studio GPU
      batching nondeterminism; verified python-full vs python-full2). Contract
      documented in `tests-parity/spike_full_diff.py`.
- [x] **Chat SSE live-verified**: session/papers/web_results/token×732/done,
      citations_ok=true, code-built References from live library.
- [x] Frontend M1 pages (subagent): Library/Search/Chat with streaming
      markdown+KaTeX, clickable [n] citations → source cards, sessions
      sidebar, agent/model pickers; 11 unit tests; `pnpm build` green.
      pnpm 12 note: build approvals live in `frontend/pnpm-workspace.yaml`
      (`allowBuilds`), NOT package.json#pnpm.
- [x] Bugs found & fixed during M1 (all regression-tested):
      * rerank model name must come from labui.env (Config.rerank_model),
        not process env (400 unknown model otherwise);
      * chat model list must exclude embedding/rerank ids (adapter parity);
      * thinking off = `reasoning_effort:"none"` for qwen (NOT
        chat_template_kwargs — verified against lm_studio_proxy.py);
      * think-filter holdback must slice CHARS not bytes (multibyte panic);
      * rusqlite Connection is !Send: never hold across await (sync DB scopes);
      * library reader must not read INTEGER year as String (dropped every
        row with a non-null year → "80 papers" instead of 818);
      * library route is /api/rag/library (Python mounts it under /api/rag),
        not /api/library — engine + frontend aligned.
- [x] App relaunched with M1 final build; screenshot verified: Chat page with
      agent/model pickers (default qwen/qwen3.8-27b resolved correctly),
      example chips from live library, sessions sidebar, engine status 818.
      NOTE: `pkill -x labui-engine` also kills a running desktop app's engine
      (same process name) — kill temp engines by PID, never by name.
- [x] M1 shell tail: adoption wizard, tray/single-instance, autostart plugin,
      sidecar staging and graph page. Memory extraction remains deferred.

### 2026-12-07 — M2 (ingest) + M3 (knowledge map) landed & validated

- [x] `engine/crates/ingest`: verbatim chunker (800 tok/150 overlap/4
      chars-per-token), garbled detection, mupdf 0.8 text extraction, ONNX
      layout (official heron export via `ort`), sections, index schema
      (chunks/`chunks_vec`/FTS/`embedding_identity`), scan→parse→embed→index
      pipeline; upload + run + status routes (write-gated 409); auto-index
      poll watcher. `DEVIATIONS.md` tracks the 8 known gaps (TableFormer,
      RapidOCR, DOI/Mendeley metadata, parsed-JSON cache, etc.).
- [x] `engine/crates/knowledge`: Python-compatible `py_json` hashing,
      map build/status/scope/research_map/inspect_node/edges/gaps/comparisons,
      findings extraction, cancel/export. Routes `/api/rag/knowledge/*`.
- [x] **M3 parity EXACT** on a snapshot of the live 818-paper DB: all **818
      fingerprints identical**, **35,497 kg_mentions both sides**; Rust map:
      818 changed, 814 mapped, 50 topics.
- [x] **M2 live ingest validated in an isolated temp dir** (never the live
      data): 3 real PDFs → 3 indexed, 56 chunks, `chunks_vec` populated, then
      `/api/rag/search` returned results from the new DB. Fixed a startup
      panic on fresh data dirs (SessionStore now creates `rag/`).
      Temp fixture: `/tmp/opencode/ingest-test/`.
- [x] `GraphPage.tsx` wired into nav (Research & AI → Research map);
      `pnpm build` green; workspace `cargo build` + **33 tests** green.
- [ ] Remaining M2 quality gate: ~50-paper parse comparison vs docling
      (table/OCR deviations above are the open risk).
- M5 and M6: see current sections below; neither is full release parity yet.

### 2026-12-07 — M4 (writing & publishing) landed & parity-checked

- [x] `engine/crates/writing` (new crate): project/file/asset CRUD over
      `<data>/manuscripts/<project-slug>/<file-slug>.md` + registry DB at
      `<rag data>/manuscripts.db`; same slugs/rules/messages/limits as
      `writing.py` (2 MB files, 15 MB assets, 6 page styles, layout defaults).
- [x] **Manuscripts root resolution fixed for parity:** Python's root is
      `RAG_ROOT/manuscripts`, a sibling of the data dir — so the engine now
      prefers `<data dir>/manuscripts` (the adopted layout), then the dev repo
      bundle, then `<rag data>/manuscripts`. Before this fix the desktop app
      read an empty dir and showed every file as 0 words.
- [x] Citations: catalog schema, key/alias/paper-id resolution, catalog +
      paper search, per-project numbering by first appearance across files,
      BibTeX (incl. `number` field naming) and combined-markdown export.
- [x] Draft audit (`writing/src/audit.rs`): global marker table, section
      targets, exclusive quantiles with the Python `j` clamp, sentence
      splitting with abbreviation guards, hard-flag contexts, report shape.
- [x] Writing standard (`writing/src/skills.rs`): skill listing/frontmatter,
      section map, budgeted brief slices + `brief_stats`, phrasebank path.
- [x] API routes mounted under `/api/rag` (`cite/search`, `citations/*`,
      `projects/*`, `projects/{id}/files/*`, assets upload/serve,
      `writing/audit`, `projects/{id}/audit`, `projects/{id}/export`,
      `skills`, `skills/brief`, `skills/{skill}/phrasebank.html`). All
      mutations 409 when `allow_writes=false`; read paths open SQLite
      read-only. `push-jfr` was initially 501; M5 now implements it.
- [x] **Parity EXACT** on a seeded fixture vs the Python functions:
      `render_export_md` identical, `render_bibtex` identical (after fixing
      the `number` field name), citation order/numbering identical, audit
      report identical on a 237-word fixture (`sentence_length`,
      `paragraph_length`, `markers`, `hard_flags`, `openers`, `summary`),
      brief text identical for intro/methods/results (13282/13255/13673
      chars — the earlier 1-char delta was `println!`).
      Fixture: `/tmp/opencode/wp-parity/`.
- [x] Live read-only check against the real desktop data dir:
      `/api/rag/projects` resolves the `wp_b484ce4f` project with 59 words in
      `introduction`, `/projects/{id}/audit` returns per-file reports,
      `/cite/search?q=nanobubble` hits the 819-row catalog,
      `/skills/brief?section=intro&mode=draft` returns the same 12,282 chars
      as Python, and `POST /projects` correctly 409s.
- [x] `WritingPage.tsx` (nav: Writing & Publishing → Manuscripts): project /
      section tree, markdown editor + split preview (write-only by default on
      narrow windows), implicit-save audit, citations panel with library
      search that inserts `@paper_id` at the cursor, export menu
      (md/bibtex/html). Inline section-create input (no `window.prompt`).
      Panel is a static column at ≥1280px, an overlay with close button below.
- [x] Workspace `cargo build` + **37 tests** green (corrected historical count); `pnpm build` green; app
      relaunched and the page verified on screen.

### 2026-12-08 — M5 equipment + submission tracker

- New `labui-lab` crate preserves Python equipment/record/file IDs (32 hex),
  manuscript/submission IDs, schema/attachments, JSON spacing, validation,
  date rollover, review rounds, publication guards, DOI normalization, and
  workflow/timeline payloads. Seven lab tests; workspace total was **44**.
- **56/56 Python↔Rust snapshots equal**, after normalizing generated IDs and
  timestamps. Covers equipment, validation, files, journal stats, manuscripts,
  transitions, comments/responses, resubmission gate, timeline and publications.
  Durable harness: `tests-parity/lab_python.py`, `compare_snapshots.py` and
  lab's `lab-parity` binary (fresh output directories; refuses overwrites).
- API: `/api/equipment`, journals/manuscripts/submissions/publications,
  all mutations gated 409. Additive `/submissions/{id}/actions` supplies
  authoritative transition choices without changing Python detail payloads.
  `/ready` now exposes `allow_writes`. Writing `push-jfr` is implemented.
- React Equipment/Submissions pages wired under Lab: inventory/filter/detail,
  maintenance/vendor/milestone editors, file upload; journals/Crossref lookup,
  new submission, timeline editing, comments/responses, publication form.
  Read-only controls fail closed until readiness confirms writes enabled.
- Live read-only engine: 818 papers, 1 equipment item, 25 journals, active
  submission read successfully; equipment/journal POSTs return 409.
  Mutating smoke tests use `/tmp/opencode/lab-write-test` ONLY.
- Publication PDF support now implemented: additive
  `/api/submissions/{id}/publication/file` upload/private download, same
  `attachments/publications/<32hex>.pdf` layout, 50 MB cap, local MuPDF
  readable/unencrypted check, sanitized filename, failed-validation cleanup,
  canonical-path containment and private-file headers. React publication
  form accepts PDF-only references. JSON clients cannot supply storage paths.
  Equipment uploads now override axum's default 2 MB body limit (20 MB
  application validation retained). API regression covers PDF validation,
  publication with PDF only, cleanup and traversal rejection.
- **M5 remains incomplete:** corpus refresh/embeddings/journal matching
  are not ported. They use a separate Specter2/768-dimensional + local Qdrant
  space, not the RAG Qwen space; do not silently swap embedding models.
  No fabricated recommendations or Python fallback. M4 tasks/experiments/calendar also remain an
  unimplemented plan item (display may read existing records).

### 2026-12-08 — M6 in progress

- New `labui-scout` crate: Crossref/Europe PMC/arXiv adapters, exact complete
  UTC publication-week window, source precision retention, relevance filter,
  NFKD/case-fold identity hashing, version separation, DOI dedup/enrichment,
  page-level persistence, bounded HTTP retries, SQLite lease/heartbeat,
  stale-run recovery, weekly schedule/hourly retry, startup catch-up.
  Scheduler runs only with `--allow-writes`; shutdown interrupts owned scans.
- `/api/scout/{status,reports,papers,run}` and React Publication scout page.
  Read-only mode opens existing archive without initializing storage or
  scheduling scans; `scheduled=false`/`next_run=null` is an intentional
  safety deviation from Python while its service owns the library.
- `/api/display` read-only aggregate and `/display` SPA kiosk: findings,
  knowledge/sweep progress, tasks/experiments/equipment counts; independent
  empty-state degradation, rotating findings, clock, fullscreen control.
- Server refuses unauthenticated non-loopback binds and the unsafe
  `--no-lock --allow-writes` combination, rejects cross-origin API requests
  and unknown unauthenticated Host headers (DNS rebinding). Private proxy
  hosts may be explicitly listed in `LABUI_TRUSTED_HOSTS`. No cutover performed.
- Scout unit tests: **8 passed** (window, normalization, Unicode identity,
  dedup/version distinction, lease expiry, retry/weekly scheduling,
  missing read-only DB, source fixtures). Full workspace/build checks green.
- **22/22 deterministic scout Python↔Rust snapshots equal**: normalization,
  publication window, identity enrichment/version separation, pagination,
  stale lease recovery, report/status shape, retry claims.
  Harness: `tests-parity/scout_python.py` + `scout-parity`.
- Chromium CDP smoke passes: equipment list/detail, submission detail/title,
  disabled read-only actions/comments/timeline, scout archive, kiosk navigation
  and direct `/display` route, browser-mode settings. No JS runtime errors.
  Runner: `tests-parity/ui-smoke.mjs`; screenshots:
  `/tmp/opencode/labui-ui-smoke/`. Native window also relaunched with live data.
- Display live comparison: **knowledge, lab and recent findings EXACT** vs
  Python. Found/fixed a preexisting M3 signature bug: vocabulary header uses
  Python spaced JSON, but source rows require compact Unicode JSON. A
  Python-derived Unicode golden hash now guards against false `needs_refresh`.
  Source rows are hashed from one SQLite read transaction.
- Native Settings page: tray/autostart controls, explicit check/install update
  flow through `tauri-plugin-updater`; signature + signed-version verification,
  no arbitrary-URL or unsigned install path, no auto-install. Public key/feed
  are deliberately empty in dev, so checks report “not configured” without
  network access. Tauri loopback capability added; no broad updater JS grants.
- Shell rechecks Python activity on each adopted launch, fixes Windows `.exe`
  sidecar resolution and close-without-tray exit handling. Wizard no longer
  preselects stopping Python. No user settings/services were changed by tests.
- Runbook: `docs/DESKTOP_RELEASE.md`; example, **uninstalled** systemd unit:
  `desktop/systemd/labui-engine.service.example`.
- Verification: **57 Rust tests + 17 frontend tests pass**; engine workspace,
  frontend production and native shell builds pass; lab parity still **56/56**.
  CLI negative tests confirm unsafe write/lock and bind configurations fail.
- Still pending: real signed update/install tests, platform signing/notarization,
  cross-platform installer validation, notification/deep-link/drag-drop polish,
  and authorized owner-only headless cutover. Rust did not yet implement
  Python's Tailscale owner-identity middleware in that milestone; it now does
  (see the 2026-12-18 update at the top). Preserve owner-only proxy/ACL
  restrictions. Signing/cutover/publishing require authorization/credentials.
  No commits, pushes, releases, service stops or live DB mutations performed.

### 2026-12-09 — journals, vectors, OCR, title/year parity

- **Journal-fit stack ported** in `labui-journals`: native Qdrant SQLite/pickle
  reader-writer, ONNX Specter2 encoder, Crossref/OpenAlex corpus ingestion,
  TF-IDF + optional dense recommender, policy loader, serialized refresh
  scheduler and `/api/recommend/{id}`, `/api/corpus/*` routes; React
  `JournalFitPage` (registry CRUD remains `/api/journals`).
- **Qdrant interop is bidirectional and verified.** `vectors.rs` now writes
  Python's protocol-4 point encoding instead of a serde pickle: Python reopens
  a Rust-written point, Rust reads a Python point, and a Python nearest-neighbour
  query returns both. Point keys are base64 `pickle.dumps(int, protocol=4)`.
- **Specter2 ONNX** (`allenai/specter2_base`, 768-d) exported to
  `.data/desktop-models/specter2-base-onnx`. Python/Rust fixture parity:
  `max_abs_error 6.98e-08`, `max_cosine_error 1.1e-7` (`journals-check
  specter-parity`). Never substitute the RAG Qwen embeddings.
- **Recommendation parity**: all three live manuscripts (16 + 16 + 16 ranked
  entries) and the `--no-dense` path (11 entries) match the authoritative
  `jfr.matching.engine.recommend` exactly after normalizing only non-
  deterministic raw float64 similarity accumulation (`1e-9` tolerance). Scores,
  policy strings, history, turnaround, rationale, ordering and failure entries
  are exact. Harness: `tests-parity/journals_python.py`,
  `journals_compare.py`; runbook in `tests-parity/README.md`.
- **Native OCR** replaces the Python OCR fallback: PP-OCRv6 small det/rec +
  dict through `oar-ocr`, sharing `labui_core::ort_env::shared()` with layout
  and Specter2. Pages with `<40` non-whitespace chars or `>=0.25` garbage are
  OCRed; OCR lines replace the page's text layer only when cleaner. Model copies
  live in `.data/desktop-models/rapidocr` for the release runtime.
- Bibliographic metadata recovery is implemented, but the original claims of
  faithful parity were premature (see review below). Python explicitly permits
  parsed/OCR section fallbacks for headers and years; it does not categorically
  reject OCR-derived metadata.
- Mini parse comparison: the scanned `TEM_imaging_procedures` now recovers 10
  sections with text F1 `0.967` (previously 0 sections); Agarwal title Jaccard
  `1.0` with the four-author byline. Full 50-PDF gate result is recorded in the
  next entry.

### 2026-12-09 — review of the preceding increment

- Found and fixed an unfinished change that broke compilation: `TextLine.clean`
  was added to PDF extraction but not OCR construction and was not used by the
  metadata row builder.
- Replaced the guessed font-size superscript filter with PyMuPDF's
  raised-baseline rule. Metadata rows now remove publisher private-use icons,
  exclude rotated text, use clean bylines, and use the same narrow institutional
  anchor as Python (copyright is not an anchor). Metadata-only font bounds
  reproduce PyMuPDF's short-ascender/descender correction without changing
  layout-assignment boxes. Preserved the author conjunction spacing after
  superscripts and ported TeX accent recovery.
- Fixed year-helper differences: current-year bound is no longer hardcoded;
  citation/arXiv regexes are case-insensitive; references/recommendation tails
  are excluded from *all* fallbacks; scanned first-page parsed sections supply
  year text when the embedded text is absent.
- Tightened `journals_compare.py`: tolerance applies **only** to raw
  `nearest_articles[*].similarity`, not scores/decomposition or other fields.
  All four existing snapshots still pass (59 entries total), plus four new
  comparator regression tests.
- Fresh Python offline references completed for all 50 selected PDFs at
  `/tmp/opencode/parse-gate-final2-20261209/python`. They intentionally exclude
  library/Mendeley/DOI enrichment to isolate PDF parsing; they are not a claim
  of complete ingest/enrichment parity.
- Audit of the previous native binary against those fresh references:
  **F1 0.9785, heading recall 0.9048, title Jaccard 0.8237; gate FAILED**.
  Authors equal 29/50, years equal 45/50, one paper below F1 .90.
  Report: `/tmp/opencode/parse-audit-current-20261209/report.json`.
- Fast helper oracle: `metadata_python.py` + `title-check` uses identical
  supplied sections for the year fallback (not an end-to-end parse test).
  Initial corrected result: titles 50/50 modulo NFKC ligatures, years 50/50,
  authors 48/50. Both remaining author mismatches were reproduced and corrected
  (font bounds and a dropped `and` separator). Full helper rerun **passes
  50/50 titles (NFKC ligatures), 50/50 exact authors, 50/50 exact years**.
  Durable comparison also passes:
  `metadata_compare.py /tmp/opencode/parse-audit-current-20261209/python-metadata.json
  /tmp/opencode/parse-audit-current-20261209/rust-metadata-v2.json`.
  This uses shared reference sections, so it does not certify native OCR/layout.
- **77 Rust workspace tests + 21 frontend tests pass**; frontend production and
  engine workspace builds pass. Seven new Rust
  regressions cover real synthetic PDF glyph extraction, clean bylines,
  rotated/icon text, institutional anchors, year cutoffs/case handling,
  scanned year fallback and calendar-year bounds.
  Both comparator suites also pass (seven Python tests).
- New full native run (unchanged thresholds, fresh Python references):
  `/tmp/opencode/parse-gate-reviewed-20261209`; comparison runs automatically
  after inference. Do not declare the parse gate passed before its result.
- Python `labui.service` remains active; all test writes are isolated under
  `/tmp/opencode`. No live DB writes, service changes, commits or pushes.
- User-requested native preview relaunched after frontend → engine → desktop
  builds. Updated the stale generated `desktop/target/debug/spa` from
  `frontend/dist`; confirmed the new hashed bundle is served and authenticated
  `/api/ready` reports `allow_writes=false`. Current preview is on loopback
  port 37941 with the existing library; Python remains active. No config changes
  or adoption/cutover performed. Parsing quality gate is still pending.

### 2026-12-09 — user-directed clean desktop and top navigation

- Replaced the left app rail with BENCH-style horizontal workspace/tool
  navigation. Lab owns Calendar / Tasks / Experiments / Equipment inventory;
  Research & AI owns library/research; Writing & Publishing owns projects,
  journal fit and submissions. Lab display and Settings are application actions.
  Links now support deep links, refresh and browser back/forward; planner query
  changes remount the correct view. Navigation ownership has four unit tests.
- First-run defaults to **Start fresh** in an independent platform app-data
  directory. Opening an existing library is an optional advanced action.
  New `serve --standalone --data-dir ...` bypasses legacy env files/path
  overrides and repo manuscripts; it does not stop Python. Model configuration
  also goes through the isolated Config. User content is never bundled.
- Fresh libraries support writes while Python continues using its *different*
  library. Scheduled external scout/corpus population is off by default for
  fresh mode; manual scans/refresh remain available. Headless/adopted behavior
  remains compatible. Core/API tests cover empty data, path isolation and writes.
- Restarted native preview with the updated SPA at loopback port 39145, using
  `~/.local/share/com.labui.desktop/library`; authenticated readiness confirms
  `standalone=true`, `allow_writes=true`. All user-record collections were empty
  at launch. Previous selection backed up as `config.json.before-clean-*`.
  The web library and Python service remain untouched.
- **M4 browser/write-flow gap substantially closed**:
  `node tests-parity/desktop-smoke.mjs` starts its own engine/Chromium in a
  scratch directory with deliberately poisoned legacy path env vars. Passes
  empty-workspace assertions, task/experiment creation, experiment-note
  write-back, standalone notes/folder moves, top-nav ownership, history,
  direct links, display exit, 390px layout and no runtime exceptions.
  Screenshots/fixture: `/tmp/opencode/desktop-smoke.aqJGHb`.
  Writes were only to that fixture, not the user's new empty app.
- Planner/Notes Python↔Rust rerun: **44/44 snapshots equal**. Full source tests:
  **79 Rust + 25 frontend + 7 Python comparator tests pass**.
  Frontend, engine and desktop builds pass. Native preview remains available;
  do not interrupt user inspection merely to stage later parser-only changes.
- Reviewed 50-PDF full run finished: **F1 .9785, headings .9048, titles .9335**,
  one below F1 .90, authors 44/50, years 49/50. Gate **FAILED** on titles;
  thresholds unchanged. Report: `/tmp/opencode/parse-gate-reviewed-20261209`.
- Continued parsing work: Seridou's title/byline was split across layout
  clusters and contaminated by a citation sidebar. Added a conservative,
  embedded-text, heading-column verification fallback for placeholder titles.
  Focused *actual native reparse* now matches title/authors/year with F1 .9934,
  headings 1.0 and titles 1.0:
  `/tmp/opencode/seridou-header-review-v2`.
  Full 50-PDF rerun **PASSES the unchanged quality gate** at
  `/tmp/opencode/parse-gate-header-recovery-20261209`: 50/50 parsed,
  text F1 **.9785**, heading recall **.9048**, title Jaccard **.9535**,
  one paper below F1 .90. End-to-end authors equal **45/50**, years **49/50**;
  this quality gate is not a claim of exact bibliographic or full feature parity.
- Additional M2 gap found during clean-app review: the React library still has
  no Add papers UI, and `api/src/ingest.rs` incorrectly aliases the chat
  `/upload` contract to `/papers/upload` with a non-Python response shape.
  Fix and snapshot-test those distinct contracts, PDF caps/validation and the
  import UI before treating a clean installation as feature-complete.

### 2026-12-10 — original web UI verification, not a generic redesign

- Inventoried 39 source templates (28 page templates, 10 partials, shared shell)
  and original static scripts/theme definitions. Read-only live GET checks:
  all three workspace overviews match `workspaces.py` navigation; live
  `themes.css`/`workspaces.css` hashes match the source. No page JavaScript or
  mutating endpoints were executed against the live service.
- Current web shell has a sidebar. Keep the user's top-navigation adaptation,
  global display action and independent empty desktop data, while following
  the original screen structures, actions and semantic visual tokens.
- Detailed mapping: `docs/DESKTOP_WEBUI_AUDIT.md`. There are 23 original
  workspace links, 13 currently implemented desktop destinations and ten
  absent canonical destinations (some features are nested in combined panels).
  Do not represent this as full UI parity or a feature-completion percentage.
- Concrete drift: missing overviews; simplified library vs original three-pane
  organiser; no PDF reader/split review; textarea vs original CM5 autosave/
  citation/section tools; simplified graph layout and absent graph-to-chat
  handoff (current scope checkbox is disabled); incomplete note reading controls;
  publishing destinations collapsed; simplified display composition.
- Source-only baseline: `frontend/src/reference/webui.json`, generated by
  `tests-parity/webui_inventory.py`. Includes original nav, appearance options,
  tokens, template inventory and source hashes, **no library entries**.
  `--check` detects original-source drift.
- Restored Calendar's original query, Journal recommendations label and exact
  Bench header light/dark colours. Added guards for implemented nav fidelity,
  explicit outstanding destinations and source colour tokens.
- **27 frontend tests + 9 Python reference/comparator tests pass**, frontend
  production build passes. Isolated browser workflow suite still passes:
  `/tmp/opencode/desktop-smoke.7A0HwY`.
  Audit evidence: `/tmp/opencode/webui-design-audit-20261210/`.
  Original web source unchanged, Python still active. Did not restart/reset
  the user's native preview; stage small UI corrections at the next refresh.
- Next design order: original shared components/tokens + three workspace
  overviews, then original import/library/reader path and remaining original
  research/writing/publishing interactions. Native model setup is a necessary
  addition, not a replacement for original tools.

### 2026-12-10 — settings: original themes/fonts and working model controls

- Addressed the user's explicit settings mismatch, not just a checklist update.
  `AppearanceSettings` ports the original Mode, Theme, Fonts and Background
  controls. Original semantic CSS + no-CDN picker manifest are generated by
  `python3 tests-parity/sync_appearance.py`; `--check` detects drift.
- Six palettes, all six font sets, Light/Dark/System and grid/dots/plain work
  immediately. Tailwind dark variants now follow the chosen class, rather than
  ignoring manual mode. The shell/base typography and neutral/accent utility
  ramps use original palette tokens. Individual screen component/layout parity
  remains incomplete; do not call the whole visual system finished.
- Fontsource packages bundle the 13 font families locally (Latin glyphs, system
  fallback for other scripts), with OFL texts under `frontend/public/font-licenses`.
  Regenerate licenses from installed packages with
  `python3 tests-parity/sync_appearance.py --font-licenses`.
- Generation-model choice is shared between Settings and Chat, persists, offers
  refresh/default/unavailable states, and is passed to query requests. Model-list
  errors no longer silently turn into a successful empty list; discovery is
  bounded to eight seconds and avoids the previous duplicate request.
- **Native persistence is in the shell config**, via validated/serialized
  `ui_preferences_get/set`, because its engine port changes at every launch.
  Browser storage alone would lose choices. Native config writes are now atomic
  and UI changes preserve the selected library, tray and startup settings.
  Browser/server mode uses independent `labui-desktop-*` localStorage keys.
- `/api/settings/models` GET/PUT exposes an allowlisted configuration snapshot
  and saves only to `<independent library>/model-settings.json`; adopted/readonly
  mode cannot write. Supports LM Studio URL, default generation model, temperature,
  top-p, paper embedding model/dimensions/instruction, reranking off/LM Studio.
  Save explicitly requires quit/reopen; the running engine is not hot-swapped.
  Pending settings can be discarded. No model download or reindex is triggered.
- Embedding settings lock once an index/identity exists. Startup also rejects
  saved settings that no longer match an index initialized before the restart.
  Invalid saved files fail explicitly rather than silently reverting identity.
  Journal matching keeps its separate Specter2/768 native ONNX encoder.
- Remaining settings gaps: explicit embedding/reranker inference tests, native
  model download/status management, guided safe index rebuild, broader
  WebKit/macOS/Windows rendering checks. Discovery is not inference validation.
- Verification: **32 frontend tests, 28 focused Rust core/API/chat tests, one
  native preference roundtrip test, nine Python reference/comparator tests**.
  Frontend, engine and native debug builds pass. Full 50-PDF parse benchmark was
  not rerun (parser source unchanged); earlier passing baseline remains intact.
- Isolated browser coverage now includes all palettes/font choices, actual local
  font loading, manual/system mode changes, persistent shared model selection,
  model-URL rejection, save/pending/discard, and narrow Settings layout, in
  addition to prior planner/notes/navigation/data isolation flows.
  Latest artifacts: `/tmp/opencode/desktop-smoke.3AIgvb/` (appearance light/dark,
  model settings/pending restart, mobile and prior workflow screenshots).
  Logs: `/tmp/opencode/labui-settings-{frontend-tests,frontend-build,rust-tests,engine-build,native-tests,native-build}.log`.
- No live web files or user-library records were changed. Do not auto-restart
  the open preview or reset its library. Native users must **Quit from the tray
  and reopen** the rebuilt app to load the new shell commands/engine. Merely
  closing the window may hide it in the tray.
  Latest frontend/font/license output was copied and byte-verified into
  `desktop/target/debug/spa/` (162 files); debug shell and engine are rebuilt.
- User subsequently authorized restarting the preview for review. Restarted
  only the native desktop shell; its old engine exited through the stdin
  watchdog. New preview PID `1648215`, port `38043`; confirmed latest SPA and
  `/api/settings/models`, writable standalone mode and the same independent
  library. No library reset/config changes; live Python service remains active.
  Restart log: `/tmp/opencode/labui-review-restart-20261210.log`.

### 2026-12-10 — implement the pinned GitHub dashboard and global picker

- `frontend/src/pages/DashboardPage.tsx` follows GitHub main@4e97651's actual
  dashboard: time-aware greeting/date, manuscript/submission focus card, four
  counters, quick actions, review queue, research memory, manuscripts,
  conversations and notes. Original paper-stock focus styling, decorative
  bubbles, tiles, typography and labels are ported from its shared shell CSS.
  It uses actual independent-library records and honest empty states, not
  copied records or sample content. The author's hardcoded personal name was
  deliberately not copied into the generic desktop greeting.
- `/` and `/dashboard` now resolve to Dashboard. Lab's tools/navigation remain
  separate; Dashboard is a global top-bar action and the logo's home target.
  No left application rail was restored.
- `GlobalModelPicker.tsx` restores the global shared-shell generator picker in
  the user's top bar. Includes active model, refresh, available model list,
  selection/default, loading/empty/offline/unavailable states and persistence
  feedback. Settings, Chat and the global picker use the same preference store.
  Escape closes/restores focus, outside pointer closes, narrow-window placement
  stays within the viewport. The choice still persists through native shell
  storage across ephemeral engine ports.
- `/api/dashboard` is a Rust, authenticated read-only aggregate. Tracker access
  explicitly forces read-only mode even when the selected library is writable;
  it does not initialize missing databases, run models or trigger jobs. Recent
  sessions/memories read the existing schema; note previews strip frontmatter/
  repeated title. Partial read failures produce a visible section warning.
- Dashboard submission links now open real `/submissions/{id}` routes; submission
  back/open actions update history. `/journals` exposes the existing registry
  panel. Dashboard note/session links include their selected record IDs.
- **Not full application parity:** Manuscripts registry/edit, Add papers,
  Research memory and Writing style full screens are still pending. Their
  canonical dashboard links now show an explicit pending-screen message instead
  of silently misrouting to Calendar. Existing dashboard previews/data remain
  real. Search everything is visibly disabled with an explanatory title until
  the original command palette/record search is ported. Do not mark these tools
  complete because the dashboard now exists.
- Source guard: `frontend/src/reference/github-ui.json` pins repository/commit,
  source hashes, section/counter/focus/picker labels. Regenerate/check via
  `python3 tests-parity/github_ui_reference.py [--check]` (requires that Git
  object, fetched from origin/main). Local workspace reference remains separate.
- Verification: **37 frontend tests, 88 Rust workspace library tests, one
  native preference test, nine Python reference/comparator tests** pass.
  Frontend/engine/native debug builds pass. Browser suite covers source-based
  empty/populated/mobile dashboards, actual submission/note/conversation deep links,
  global selection/default/refresh/empty/offline/recovery/Escape, and all prior
  isolated planner/notes/appearance/settings flows.
  Artifacts: `/tmp/opencode/desktop-smoke.WaVxBd/`.
  Logs: `/tmp/opencode/labui-dashboard-*.log`.
- The preview open at that time (PID 1648215, port 38043) was not interrupted
  during the dashboard work; it was later restarted on the Add papers build
  below. Live Python service and original web sources/user-library records
  remain untouched. Latest dashboard SPA/font/license output was staged and
  byte-verified in `desktop/target/debug/spa/` (162 files); engine and native
  binaries are rebuilt.

### 2026-12-10 — Add papers import screen and upload/index contracts

- New `frontend/src/pages/UploadPage.tsx` ports `research_upload.html`: recursive
  file/folder pick and drag-drop, editable pre-upload queue with duplicate
  suppression, sequential per-file uploads with progress, per-file saved name or
  error, Upload all/Clear, saved destination, auto-index interval/status with
  Index now, live per-file index states and explicit read-only gating. Queue
  rows and the dropzone match the original labels and workflow.
- `/research/upload` now resolves to this page instead of the pending screen;
  dashboard “Add papers” links land on it, and it is restored to the Research &
  AI navigation in the original order. `/library` remains the browse action.
- Rust upload routes are no longer aliases. `POST /api/rag/papers/upload`
  accepts `files`, enforces 200 MB per PDF, validates `%PDF-` magic, sanitizes
  POSIX/Windows paths, avoids overwriting or duplicate paper slugs, stages all
  files before committing, and returns per-file `{ok, saved_as, bytes, error}`
  plus `papers_dir`. `POST /api/rag/upload` is the separate single `file` chat
  attachment with a 50 MB cap and image/PDF/text responses; it works in a
  read-only library and never writes the papers directory. Both have explicit
  request-body limits and 409 handling when paper import is disabled.
- Indexer correctness: all missing embeddings are fetched before any library
  write, then paper/chunks/vectors/FTS are committed in one transaction. The
  scan’s known set only treats a paper as complete when its chunks have vectors,
  so an interrupted or failed import is retried instead of looking indexed.
  Per-file states (`queued/parsing/embedding/indexed/duplicate/failed`, with
  errors), `stage`, `completed`, `total`, `current_file` and `last_returncode`
  are exposed in `/api/rag/ingest/status`. Parsing models download atomically
  into temp files; an existing OCR engine is kept alive across papers. At this
  milestone forced full rebuild was refused (501); it was replaced on
  2026-12-18 by the staged atomic rebuild described at the top.
- **Not ported at this milestone:** Re-OCR of papers already in the library,
  paper-summary generation, and legacy bulk-import/embedding-upgrade progress.
  Re-OCR and paper summaries were added on 2026-12-18 (see the top handoff);
  legacy bulk-import/embedding-upgrade progress remains unported.
- Verification: **37 frontend tests, 91 Rust workspace library tests, one native
  preference test, nine Python reference/comparator tests** pass. Frontend,
  engine and native debug builds pass. The browser suite now drives the real
  Add papers file input, uploads a PDF, and verifies it on disk in the isolated
  fixture before continuing all prior dashboard/picker/planner flows.
  Artifacts: `/tmp/opencode/desktop-smoke.0Bt41g/`
  (`add-papers-uploaded.png`; the uploaded fixture file is mode 644).
- Current SPA (162 files) staged into `desktop/target/debug/spa/`; engine and
  native binaries rebuilt and the native preview restarted on this build.

### 2026-12-11 — library organiser, local PDF reader and saved items

- Followed `library.html`/`library.js` and `research_paper_view.html`, preserving
  the user-approved top navigation and independent data. Library has the original
  folders/list/reference-details layout, folder create/delete, page selection,
  bulk and per-paper moves, search/pagination, cached summaries and honest
  import/empty/read-only/error states. Deleting a folder never deletes papers.
- Rust `/api/rag/library/folders` POST/DELETE and `/library/membership` PUT retain
  Python payloads, UUID-style folder IDs, NOCASE uniqueness, atomic moves and
  validation/error messages. Reads use the configured JFR path, tolerate absent
  optional tables without initializing storage, preserve numeric years and use
  Unicode case folding. Invalid pagination fails explicitly; huge page numbers
  cannot overflow. Database failures are surfaced rather than hidden as empty.
- Fixed the fresh-ingest `/api/rag/paper` bug: it assumed both `papers.summary`
  and `citation_catalog` already existed, reported valid papers as not found,
  and could panic preparing sections. Metadata/sections now read fresh schemas
  without adding columns/tables; cached summaries and citation keys still work.
- `/api/rag/pdf` streams authenticated PDFs with byte ranges and private/no-store
  headers. Relocated filenames (including old Windows paths) resolve recursively
  under the selected papers directory. Standalone mode rejects external PDF
  paths/symlink escapes. Adopted mode retains explicit DB-linked PDF compatibility.
- `/research/paper/{id}/view?page=N` is a real reader, not an iframe/raw-link
  substitute: locally bundled PDF.js worker/CMaps/fonts/WASM, selectable text,
  page/zoom controls, text highlights, rubber-band figure capture, optional notes,
  saved-items panel/page jumps, manuscript attachment and To note. Chat source
  cards and Search results open the reader at the provenance page. No CDN.
- `/api/rag/clips` list/create/patch/delete/image uses Python's clips.db schema,
  image layout, JSON and responses. Optional embedding indexing writes the saved
  passage/caption to chunks/vectors/FTS transactionally, with an eight-second
  budget; an offline save reports `indexed:false`, visibly distinguished in UI.
  Deletion removes its search chunk/vector/FTS entry. PNG validation is bounded
  to 8 MiB/16 MP, with canonical containment on serving/deletion and write gates
  on all mutations. Stricter validation is deliberate vs Python's raw-byte save.
- Figure-to-note paths stay portable/credential-free on disk. Markdown rendering
  authenticates only the exact local clip-image route; it never appends the launch
  token to an external URL. Browser checks verify the image actually loads in a
  saved note, not merely that a note record was created.
- Reader drafts guard SPA links/history and reload against unsaved changes;
  navigation is blocked while saving. Other editors' broader unsaved-change
  gaps remain on the checklist. Figure capture is currently pointer-driven;
  keyboard-equivalent region selection/accessibility polish is still needed.
- **Verification:** 101 Rust workspace tests (10 new isolated API tests), 42
  frontend tests, one native preference test, 308 original Python tests and nine
  reference/comparator tests
  pass. **26/26 Python↔Rust organiser/reader snapshots match exactly** after only
  generated IDs/timestamps are normalized:
  `tests-parity/library_reader_parity.py`; artifacts
  `/tmp/opencode/library-reader-parity.lo9n7890/`.
- Full isolated Chromium workflow suite passes, including original dashboard/
  settings/planner/notes/import regressions, library moves/delete preservation,
  real PDF text selection/cropping, saved-item persistence, manuscript/notes,
  Chat/Search page handoffs, unsaved draft navigation and 390px layouts.
  No external browser requests/runtime exceptions. Screenshots:
  `/tmp/opencode/desktop-smoke.5GVQbR/`.
- Additional Linux WebKitGTK 2.54 read-only smoke passes PDF rendering, text layer
  and saved image: `tests-parity/webkit-reader-smoke.py`. Its first *test runner*
  aborted because Gtk.OffscreenWindow cannot supply GL; confirmed SIGABRT/GDK
  diagnostic, not OOM or Rust/native-app failure. The test now explicitly disables
  acceleration for its own offscreen WebView only. No graphics/system config
  changes. This is not macOS/Windows or a full Tauri installer test.
- Original web UI/appearance/GitHub reference guards pass. Frontend/engine/native
  debug builds pass; the passing 50-PDF parser baseline is unchanged (no parser
  edits or new parser benchmark). Logs: `/tmp/opencode/labui-library-*.log`.
- **Still not rewrite/release completion:** split-review, metadata editing,
  Re-OCR/summary generation, memory/style/manuscript/publication screens,
  workspace overviews/global search, rich writing/graph workflow fidelity,
  provider expansion and release/security/platform gates remain. Unsupported
  reader/library actions are visibly disabled instead of silently misrouting.
- The live Python app remains active; no services/config/user-library records
  were changed and no commits/push/releases were made. Do not restart the user's
  open preview without approval. Quit from its tray and reopen to load the rebuilt
  engine/shell/SPA together; window-close may only hide the app.
- Latest generated SPA/resource output was staged and byte-verified in
  `desktop/target/debug/spa/` (**368 files**, including local PDF.js resources).
  No preview process was restarted.
- **Subsequently, user authorized running the new preview (2026-12-11):**
  restarted only the old native shell (PID 1710934); its engine 1710950 exited
  through the stdin watchdog before the replacement was launched. Current shell
  PID **1919763**, engine **1919781**, loopback port **45821**. Authenticated
  readiness confirms `status:ok`, writable standalone mode and the same independent
  library (still zero papers); served SPA bytes match the new build, and the
  organiser/clip read APIs respond correctly. No reset, seeded records, settings
  changes or live-web restart. Launch log:
  `/tmp/opencode/labui-preview-review-20261211.log`.

### 2026-12-11 — user correction: category tabs above, sub-navigation left

- Kept Lab / Research & AI / Writing & Publishing in the top bar, but moved
  only the active category's tool links into a persistent left sidebar.
  Workspace ownership, labels, URLs, active states and navigation guards are
  unchanged. Dashboard/Settings stay full-width; Display remains standalone.
- Below 768px, Tools opens the same navigation in a left drawer, with modal
  semantics, inactive background, active-link focus, Tab/Shift-Tab containment,
  Escape/backdrop closing and trigger focus restoration. Following a tool or
  changing window size closes the drawer. No second horizontal submenu row.
- Frontend build and **44 frontend tests** pass; full isolated Chromium suite
  passes all previous workflows plus sidebar geometry in all three workspaces,
  small-window drawer/focus/keyboard/navigation and resize recovery.
  Latest screenshots: `/tmp/opencode/desktop-smoke.7jJCdI/`.
  Linux WebKit reader rendering also passes on this layout
  (`/tmp/opencode/desktop-smoke.adccry/webkit-reader.json`).
- Staged/byte-verified 368 frontend/resource files and refreshed only the native
  preview. Current desktop **1923482**, engine **1923500**, loopback **45907**;
  readiness confirms the same writable independent library and latest SPA.
  No settings/library reset, live Python changes, backend code changes or commit.
  Logs: `/tmp/opencode/labui-sidebar-*.log`.

### 2026-12-11 — original GitHub versions running for user comparison

- User asked to inspect the latest GitHub UI before more porting, specifically
  scout search-term controls and broader model settings. Fetched/checked all
  published branch heads without checkout/merge/reset. Default `main` is still
  **4e97651c9b004ed5c4d8778bb35c7451b8527c40**; branch `latest` (and `improved`)
  is still **602183240bba4f078f2429ad61722aa42a9803b0**. They are different
  feature lines, not interchangeable versions of the same UI.
- Exported both exact trees into
  `/tmp/opencode/labui-github-review-20261211.40lmhyts/{main,latest}/source`.
  Source hashes/commits are in `manifest.json`; all original source hashes
  verified unchanged. No live data or desktop library was copied.
- Both original web UIs are running on loopback with separate scratch data:
  **main http://127.0.0.1:8781/** (server PID 1924496);
  **latest http://127.0.0.1:8782/** (server PID 1924501), scout at
  `http://127.0.0.1:8782/research/scout`.
  Opened both in a dedicated Chromium profile under the comparison directory,
  not the user's existing browser profile. Browser screenshots/verification
  JSON are alongside the manifest.
- `run_reference.py` is an external bootstrap, not an edit to either source:
  replaces startup lifespan only, initializes original schemas/starter journals,
  and leaves ML loading/inference and automatic indexing/corpus/scout jobs off.
  Models are intentionally disconnected, so degraded AI health/empty model lists
  are expected, not evidence of failed UI startup. Original routes/templates/
  scripts/controls are unchanged. Manual user actions affect scratch data only.
- Important finding: default main has **no publication scout**; latest has one
  but its terms are hard-coded in `jfr/scout/sources.py` and no search-term
  editor route exists. Main's model picker enumerates Ollama models; latest
  supports the configured LM Studio/Ollama adapter, not a cloud-provider settings
  screen. Do not claim editable scout terms/cloud providers were ported, or
  assume those controls exist in these two GitHub references.
- Dashboard/library/chat/style and latest scout/status read checks return 200;
  original compiled CSS loads and actual browser pages render. Scout automatic
  scheduling verified off. Live Python service and Rust preview left running,
  without config changes, reindexing, commits or publishing. Await user's
  identification of the intended reference before extending those features.
  **Follow-up:** user confirmed `latest` is closest to the finished version.
  Confirmed it includes the new source-backed knowledge/GraphRAG implementation,
  hybrid graph candidates, validated findings and graph-scoped evidence chat.
  Comparison graph/status GETs return 200; its empty scratch library has zero
  findings and no running extraction. Do not confuse missing comparison data
  with missing implementation.

### 2026-12-12 — cloud generation settings and configurable publication scout

- Added generation profiles for LM Studio, OpenAI, Anthropic Claude,
  Alibaba/Qwen regular DashScope APIs, and custom OpenAI-compatible gateways.
  Settings supports exact model IDs, optional catalogue discovery, explicit
  fixed-prompt model tests, output limits and structured-output compatibility.
  Discovery is not presented as inference validation.
- New `/api/settings/generation` GET/PUT and explicit POST `models` / `test`
  routes are token/origin protected by the existing API middleware, write-gated
  to independent libraries, body-limited, and return no credential values.
  Generation updates apply to subsequent requests without restarting. Every
  in-flight request/extraction batch retains its original immutable profile.
- Keys default to engine-session-only. Explicit “remember” stores them
  **unencrypted** at `<independent-library>/.credentials/generation.json`;
  Unix directory/file modes are 0700/0600. Atomic replacement, symlink rejection,
  redacted snapshots/errors, no credential-bearing Debug, no redirects, no
  automatic paid retries/fallback, and key re-entry on endpoint changes are
  implemented. `.credentials/` is gitignored. This is not OS-keychain storage;
  protect app-data backups. Session keys must be entered again after restart.
- Cloud activation requires research-context consent. Findings extraction
  requires an additional explicit opt-in and uses provider-native JSON output
  plus the existing local exact-quote/claim validation. Findings checkpoints
  include cloud provider and endpoint identity, not only a possibly shared model
  name. Embedding identity, journal Specter2 and retrieval settings are unchanged.
- Shared model overrides are scoped to provider/endpoint, including native
  persistence across ephemeral engine ports. Chat carries the selected scope;
  stale/missing cloud scopes are rejected before retrieval or sending a prompt.
  Cloud notices and an explicit web-search toggle are visible in Chat. An empty
  library can chat without requiring a non-existent embedding index; scoped
  evidence chat still requires indexed passages.
- Alibaba clarification verified against official
  [generic integration docs](https://www.alibabacloud.com/help/en/model-studio/more-tools)
  and [base URLs](https://www.alibabacloud.com/help/en/model-studio/base-url):
  Token/Coding Plans permit supported coding tools/agents, but explicitly exclude
  custom application backends. LabUI therefore supports regular DashScope APIs,
  not those restricted subscription endpoints. Keys, billing plan and region
  must match. ChatGPT/Claude consumer subscriptions are not API billing.
- Added a scout phrase editor in Settings and Publication scout. Validated
  literal phrases feed Crossref, Europe PMC and arXiv queries **and** the local
  title/abstract relevance filter. Original nanobubble defaults retain their
  exact queries/filtering. Each scan stores a phrase snapshot at lease claim,
  so edits during a scan affect only future scans. Saving does not run scans,
  change scheduling, delete history, or modify the live Python source. Old
  read-only scout databases work without migration.
- Validation: **116 Rust workspace tests**, **49 frontend tests**, **1 native
  preference test** pass; engine/frontend/native builds pass. All **22** scout
  Python/Rust parity snapshots still match. Chromium workflow suite covers
  cloud settings/discovery/probe/streamed Chat, rejected consent/stale provider,
  key removal/no fallback, retrieval isolation, scout persistence/navigation
  protection, mobile provider settings and all prior organiser/reader flows.
  Artifacts: `/tmp/opencode/desktop-smoke.TsjYB5/`. Linux WebKitGTK 2.54 also
  passes reader/text-layer/private-image checks on that isolated fixture.
  Logs: `/tmp/opencode/labui-cloud-{workspace-tests,frontend-tests,native-tests,
  browser,webkit,engine-build,frontend-build,native-build}.log`.
  Scout parity: `/tmp/opencode/labui-scout-settings-parity.lp0i54ls/`.
- **No real cloud inference was tested:** no user API credentials were supplied.
  Fake loopback servers test all supported wire protocols, Unicode SSE
  boundaries, provider errors/redirect refusal/truncation and extraction consent.
  Provider-specific model availability/quotas and supported JSON formats still
  require an explicitly approved real-key test in Settings.
- The native executable and staged SPA are rebuilt; staged index equals the new
  frontend build. The user's open native preview remains desktop PID **1923482**
  / engine **1923500**, port **45907**, intentionally not interrupted to avoid
  discarding any edits. Quit/reopen to load these additions. The live Python
  service, real libraries and GitHub comparison processes remain unchanged.
  No commits/pushes or service cutover.
- **Subsequently, user requested launching this build (2026-12-12):** restarted
  only the old preview; its engine exited through the stdin watchdog. Updated
  native preview is desktop **2128284**, engine **2128302**, loopback **40555**,
  using the same independent app library and staged SPA. Authenticated readiness,
  five generation profiles and editable scout settings verified; live Python
  service remains active. Log: `/tmp/opencode/labui-preview-cloud-20261212.log`.
- The background tool terminated that launch at its 120-second timeout. Reopened
  detached from the tool's process group, with log/stdin redirected, so the preview
  stays open: **current desktop 2128763**, **engine 2128779**, port **34603**.
  Generation-settings readiness verified again. Current log:
  `/tmp/opencode/labui-preview-cloud-20261212-persistent.log`.

### 2026-12-12 — design frozen; acceptance pass, split review and metadata correction

- User approved keeping this design, validating representative real data, then
  prioritizing paper review/metadata and the rich writing editor. No broad visual
  redesign, library adoption, release publishing or live service switch.
- Added `/review` and the original **Paper review** Research navigation entry,
  with working Library / single-reader handoffs. Two independent continuous PDF
  panes use local PDF.js assets, bounded visible-page rendering, independent
  scrolling/page/zoom controls, Copy page to right / Match L, selectable text,
  normalized bottom-left-coordinate marks, colours, figure previews/captions,
  page-anchored notebook notes, editing/deletion, undo/redo, automatic/manual save,
  reviewed-paper browsing and text export. Keyboard coordinate-entry and tab
  controls are present; broader accessibility/large-document checks remain.
- Review storage follows the original JFR `paper_review`, `review_mark` and
  `review_note` tables and original API route shapes. Native addition:
  `PUT /api/rag/review/paper/{id}/snapshot` commits both collections atomically
  with a revision precondition. A stale window gets 409 without replacing newer
  records. Save failures retain the local state, pause automatic retries, provide
  a local JSON recovery export and require confirmation before reloading.
  Open note drafts have their own save status/navigation protection.
  Read-only reads do not initialize/migrate a real database; mutations are gated.
  Cross-paper annotation-id ownership, geometry, size and page checks are stricter
  than the original. New JSON read responses are private/no-store.
- Added metadata forms in Library and Review → Metadata, with unsaved-change
  protection, revision conflicts and explicit recovery. Native extension:
  `/api/rag/paper/{id}/metadata` GET/PUT; the existing `/api/rag/paper` response
  stays unchanged for original API parity. Bibliographic corrections do not call
  a model. Title corrections require explicit consent to refresh this paper's
  passage embeddings on the **retrieval** server, never the selected chat cloud
  provider. All vectors are obtained before a transaction updates metadata,
  vectors and any existing citation-catalog bibliographic values; a failed
  request or concurrent paper/chunk edit leaves the old saved state intact.
  Stable paper IDs, citation keys, aliases, PDF bytes and chunk text are preserved.
- Additive `paper_metadata_overrides` rows in the RAG DB retain manual corrections
  across later index upserts. Ingest applies overrides before constructing
  title-dependent embedding inputs and detects edits made while indexing. The
  first original title is retained. The UI explicitly requests rebuilding the
  research map after changed metadata; it does not silently run extraction.
- Acceptance uses copied PDFs from the passing 50-PDF manifest, in independent
  scratch data—not the real app library. Three categories: multicolumn text,
  publisher cover and scanned/sparse. Initial real upload/native parse/OCR/index
  and actual embedding inference passed. Continued real-data runs passed PDF
  access/sections, review and metadata persistence, hybrid retrieval, local-model
  evidence Chat with citation validation, notes, draft save/Markdown export and
  restart persistence. Source PDF hashes remain unchanged.
  Successful scratch fixture: `/tmp/opencode/labui-acceptance.yog6qv0g/`;
  reports/logs are private because they contain real paper content/config.
- **Important acceptance qualification:** the successful complete flow explicitly
  disabled reranking in the scratch settings. The real model server returned
  `[500,200]` for two simultaneous reranking requests; sequential fixed-passage
  probes and a serial hybrid search succeeded, but a later model reload returned
  “Engine protocol startup was aborted.” Do not call reranking universally
  reliable or claim the whole flow passed with it enabled. No model server was
  restarted/reconfigured and the user's model settings were not edited.
  Diagnostic fixture: `/tmp/opencode/labui-acceptance.atpjw0wj/`.
- Added an explicit **serial reranking** compatibility setting (original default
  stays 2). Replaced detached rerank tasks with owned, bounded futures so a failed
  or cancelled search does not continue launching the remainder of its batch.
  Added explicit fixed-text embedding/reranker tests in Settings; catalogue
  discovery and a single successful reranker probe do not establish parallel
  capacity. Also hardened generation adapters to accept nullable `error: null`
  fields instead of mistaking them for real API errors. Real cloud accounts
  remain untested; no cloud key or subscription credentials were used.
- Checks: **131 Rust workspace tests**, **51 frontend tests**, **1 native
  preference test**; engine/frontend/native builds. **26** original review
  Python/Rust snapshots match (generated timestamps/native revision normalized),
  in addition to **26** unchanged organiser/reader snapshots. Chromium drives
  independent panes, drawn annotations/figure previews, page notes, persisted
  undo/redo, cross-window 409/recovery, metadata correction/title-vector refresh,
  fixed-text retrieval probes, reload/mobile and all earlier flows. Linux
  WebKitGTK 2.54 passes both the single-reader and read-only split-review checks.
  Browser evidence: `/tmp/opencode/desktop-smoke.HJxxVU/`;
  review parity: `/tmp/opencode/review-parity.smc46eeh/`.
  Logs: `/tmp/opencode/labui-review-{workspace-tests,frontend-tests,frontend-build,
  engine-build,native-build,parity,library-parity,browser,webkit}.log`.
- The new native build is staged, but the user's open preview was not stopped
  or restarted during implementation. Its previous process/port entry above
  remains the old running preview; quit/reopen to load this increment.
  Live Python service/data and original source remain separate. No commit/push.
- **Next:** rich writing editor and citation/autosave/bibliography interactions.
  Summary generation, Re-OCR, research memory/style tools, remaining graph and
  publishing screens, broad accessibility/security/performance and release gates
  remain open. This increment is not full original-screen or release parity.

### 2026-12-19 — release candidate QC and cross-platform unsigned CI builds

- Branch `release/desktop-0.1.0` was pushed to `origin` with the desktop,
  engine, frontend, parity fixtures and CI workflow. Commits: `3cac24e`
  (release-candidate tree), `778d6fe` (dynamic ONNX Runtime import and
  per-platform bundling), `708a71d` (drop shadowed `memory.db` fixture
  connection before Windows temp cleanup) and `a2bef4a` (executable, logged
  and hardened `stage-sidecar.sh`).
- ONNX Runtime was switched from compile-time linking to `ort`
  `load-dynamic` because static prebuilt downloads failed (missing macOS
  x86_64 prebuilt, Ubuntu 22.04 glibc mismatch, Windows CRT mismatch).
  `desktop/scripts/stage-onnxruntime.sh` downloads official ONNX Runtime
  1.23.0 assets with SHA256 verification and stages the platform library into
  `desktop/binaries/onnxruntime/` (gitignored; `.gitkeep` kept). Tauri bundles
  it under `onnxruntime/`. `engine/crates/core/src/ort_env.rs` resolves the
  library via `ORT_DYLIB_PATH`, next to the executable, `onnxruntime/`, macOS
  `../Resources/onnxruntime` and `desktop/binaries/onnxruntime`;
  `desktop/src/main.rs` sets `ORT_DYLIB_PATH` for the sidecar to the bundled
  resource library when unset. The engine has no direct ONNX Runtime link
  dependency.
- Local post-switch QC passed: Rust workspace **190 passed / 1 ignored**,
  desktop tests **3 passed / 1 ignored**, frontend **107 tests across 31
  files**, Node **35 tests**, parity lab **66/66**, scout **23/23**, library
  reader **27/27**, review **26/26**, `node tests-parity/desktop-smoke.mjs`
  PASS, Specter2 parity against `.data/desktop-models/specter2-base-onnx`
  (`dim: 768`, max abs ~`1.19e-7`) and a Linux AppImage build. Pre-switch
  build checks also passed.
- GitHub Actions run `50422432939` on `a2bef4a` is green: all five test jobs
  (engine on Ubuntu 22.04, macOS 15 arm64, macOS 15 Intel, Windows; frontend)
  and all four Tauri bundle jobs (Linux x86_64, macOS arm64, macOS x86_64,
  Windows x86_64). Earlier failed runs `50417297216` (Windows test cleanup)
  and `50419984076` (macOS sidecar hook permissions) were fixed and
  superseded. Workflow path filters do not include docs, so a docs-only
  commit does not start a rebuild.
- Artifacts downloaded outside Git to
  `~/.cache/labui-p0-checks/desktop-ci-50422432939/`: macOS arm64/x86_64
  DMGs and `.app.tar.gz`, Windows x64 MSI and NSIS installer, and Linux
  AppImage/deb/rpm/pacman packages. Inspected contents include
  `labui-desktop`, `labui-engine`, 382 SPA files, 13 writing-standards files
  and the platform ONNX Runtime library (`libonnxruntime.dylib` for both mac
  architectures, `onnxruntime.dll` file version `1.23.25.9251033` in MSI,
  `libonnxruntime.so` in Linux packages). Full sizes and SHA256 sums are in
  `docs/DESKTOP_RELEASE.md`. The zero-byte `.gitkeep` placeholder is also
  packaged (harmless).
- Limits: macOS/Windows installers were verified by archive/PE/MSI inspection
  on Linux, not installed or launched on those operating systems. Builds are
  unsigned/unnotarized, have no updater key/feed and were not published. No
  signing keys, deploy, release or model-setting change occurred. Live
  services untouched: Python WebUI PID `3830923` (8770), LM Studio adapter
  PID `994` (11435), read-only Rust preview PID `3836919` (8771) with
  Chromium `3837040`; confirmed records remain intact. Keep the demo question
  unsent.
- **Next:** install/launch-test on real macOS and Windows hosts, then obtain
  explicit authorization for code signing/notarization, updater feed,
  release publishing and service cutover; real provider validation remains
  open.

## How to run

```bash
# Rust engine (reads ~/.config/labui/labui.env automatically)
source ~/.cargo/env
cd engine && cargo test --workspace && cargo build

# Headless server mode (dev: --no-lock while the Python app owns the data dir)
engine/target/debug/labui-engine serve --port 8771 --no-lock
curl -s http://127.0.0.1:8771/api/ready

# Frontend dev (proxies /api to 127.0.0.1:8771)
cd frontend && pnpm install && pnpm dev

# Desktop app (spawns the engine on a free port + random token; adoption wizard
# defaults to read-only while Python is active)
cd engine && cargo build   # shell resolves ../engine/target/debug/labui-engine
cd desktop && pnpm install && pnpm tauri dev

# Unsigned desktop release bundle from the repo root (use the host target)
cd desktop && bash scripts/stage-onnxruntime.sh x86_64-unknown-linux-gnu \
  && pnpm install --frozen-lockfile && pnpm build
# CI builds all four targets via .github/workflows/desktop.yml (workflow_dispatch)

# Parity spikes (see tests-parity/README.md)
```

## Gotchas / notes

- **Python config path derivation:** `RAG_DATA_DIR`/`JFR_DATA_DIR` are NOT in
  labui.env; the launchers derive them from `LABUI_DATA_DIR` (`$DATA/rag`,
  `$DATA/jfr`). Rust `Config::rag_db_path()` mirrors this fallback; parity
  scripts must derive them too (see spike_b_python.py).
- **ONNX Runtime is dynamically loaded:** the official ONNX Runtime 1.23.0
  library is staged by `desktop/scripts/stage-onnxruntime.sh` into
  `desktop/binaries/onnxruntime/` (gitignored) and bundled under
  `onnxruntime/`. At runtime `ORT_DYLIB_PATH` or the bundled/executable-relative
  search path in `engine/crates/core/src/ort_env.rs` locates it; set
  `ORT_DYLIB_PATH` when running the engine directly outside a bundle.
  `desktop/scripts/stage-sidecar.sh` builds the release engine sidecar for the
  target triple before Tauri bundles it.
- **ONNX layout input is uint8**, not float32 (rescale+normalize baked into
  the official export). 640×640 bilinear; outputs are 300 fixed RT-DETR
  queries — filter by score (~0.5+).
- **Live-service safety:** the Python app does not know about `.labui.lock`;
  the lock only guards Rust-vs-Rust. M0 engine is read-only, so smoke tests
  against the live data dir are safe, but NEVER run Rust write paths against
  it until the adoption wizard (M1) stops the Python service explicitly.
- **pnpm build scripts:** frontend package.json has
  `pnpm.onlyBuiltDependencies: ["esbuild"]` (pnpm 12 blocks postinstalls).
- **rusqlite static sqlite-vec:** core needs `libsqlite3-sys` as a DIRECT
  dependency for `DEP_SQLITE3_INCLUDE` in build.rs; register via
  `sqlite3_auto_extension(Some(sqlite3_vec_init))` (rusqlite 0.37 types it
  with the real extension signature — no transmute).
- **pkill self-match:** `pkill -f labui-desktop` kills your own shell if the
  pattern appears in the command line; use `pgrep -x` + explicit PIDs.
- Tauri dev flow: window is created in Rust setup (no devUrl) pointing at the
  engine URL; `beforeDevCommand` builds the SPA. Engine binary resolved from
  `../engine/target/{debug,release}` or `LABUI_ENGINE_BIN`.
- Scratch venv `/tmp/opencode/spike-a-venv` is disposable; recreate with
  `python3.12 -m venv --system-site-packages` + `pip install onnxruntime
  pymupdf pillow` if gone. Project venv was NOT modified.

## Next steps for the picking-up agent

0. Follow the audited original UI and user-approved adaptations in
   `docs/DESKTOP_WEBUI_AUDIT.md`; the older “complete” milestones establish
   selected API/function checks, not complete screen/interaction fidelity.
1. The header-recovery 50-PDF quality gate passes. Keep its report and helper
   results as the regression baseline; remaining end-to-end author/year
   differences still need review. Keep the fresh offline references and the
   legacy cached-library regression distinct.
2. Journal matching is ported and snapshot-tested, but corpus-refresh/API edge
   parity still needs verification. Preserve Specter2/768 and the live service.
3. M4 primary browser/write flows now pass; cover remaining edit/delete/drag
   regressions as needed. Add papers, library organiser/reader, split review and
    metadata correction are implemented and workflow-tested. Basic writing
    autosave and graph-to-Chat handoff are in place. Next verify the new editor and citations
    interactively, then tackle Re-OCR/summary actions, memory recall,
   manuscripts/publications and workspace overviews.
   Then M2 enrichment / M6 security, polish and release gates. Do not declare
   parity or the rewrite complete.
4. Parity runbooks are now in `tests-parity/README.md`; add fixtures for every
   additional port. Preserve fresh, isolated output dirs for write tests.
5. Release branch `release/desktop-0.1.0` is pushed and unsigned CI artifacts
   are downloaded to `~/.cache/labui-p0-checks/desktop-ci-50422432939/`
   (run `50422432939`). Obtain explicit approval before publishing a release,
   creating/using signing keys, deploying or switching services; native
   macOS/Windows installer launch checks remain pending.
6. Build order: `frontend/pnpm build`, `engine/cargo build`, then
    `desktop/cargo build`; the running desktop uses a staged SPA. For release
    bundles, stage official ONNX Runtime first
    (`desktop/scripts/stage-onnxruntime.sh`) and build via Tauri/CI; the
    sidecar script builds and stages the release engine.
7. Update this file every increment with actual checks, not planned checks.
8. Cloud generation/scout phrase editing now exist; do not reintroduce the
   preserved unverified local-provider WIP. Next model work is real-key validation
   (only when explicitly requested), OS-keychain integration if desired, and
   investigating the real rerank server's reload/concurrency failures. Explicit
   embedding/reranking readiness probes now exist. Remaining original-screen
   gaps above are still open; this increment is not a release-completion claim.
