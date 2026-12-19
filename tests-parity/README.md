# tests-parity — Python↔Rust parity harness

The Rust rewrite is only safe if it behaves like the Python engine on the
same data (docs/DESKTOP_APP_PLAN.md §6). This directory holds:

- `export_fixtures.py` — snapshot the live SQLite DBs via the backup API into
  `fixtures/` (gitignored; private data never enters Git). Read-only against
  the live install.
- `spike_b_python.py` — Python oracle for Spike B (title/BM25/dense arms +
  RRF on the live rag.db).
- `spike_b_diff.py` — exact-match differ for the two Spike B outputs.

As route groups are ported (M1+), add golden-response fixtures + dual-run
scripts here, one file per route group, mirroring the Python test suite
(the 301 Python tests are the spec catalog).

## Spike B runbook

```bash
# 1. Python oracle (uses the live config + remote embedder)
PYTHONPATH=Local_Rag/rag submission_strategy/.venv/bin/python \
    tests-parity/spike_b_python.py \
    --query "nanobubble stability in high salinity brine" \
    --out tests-parity/out/python.json

# 2. Rust spike (read-only on the live DB)
engine/target/debug/spike-search \
    --query "nanobubble stability in high salinity brine" \
    --out tests-parity/out/rust.json

# 3. Diff
python3 tests-parity/spike_b_diff.py tests-parity/out/python.json tests-parity/out/rust.json
```

Both sides exclude the graph arm (knowledge.candidate_chunks) — that is M1
work. Arms + fused order must match EXACTLY (same SQL, same RRF tie rules).

## M5 lab and M6 scout scenarios (no network)

Use fresh, disposable output directories outside the live data tree:

```bash
export LAB_PARITY_BASE="$(mktemp -d /tmp/opencode/lab-parity.XXXXXX)"
TZ=UTC submission_strategy/.venv/bin/python tests-parity/lab_python.py > "$LAB_PARITY_BASE/py.json"
cargo run --manifest-path engine/Cargo.toml -p labui-lab --bin lab-parity > "$LAB_PARITY_BASE/rs.json"
python3 tests-parity/compare_snapshots.py "$LAB_PARITY_BASE/py.json" "$LAB_PARITY_BASE/rs.json"

export SCOUT_PARITY_BASE="$(mktemp -d /tmp/opencode/scout-parity.XXXXXX)"
submission_strategy/.venv/bin/python tests-parity/scout_python.py > "$SCOUT_PARITY_BASE/py.json"
cargo run --manifest-path engine/Cargo.toml -p labui-scout --bin scout-parity > "$SCOUT_PARITY_BASE/rs.json"
python3 tests-parity/compare_snapshots.py "$SCOUT_PARITY_BASE/py.json" "$SCOUT_PARITY_BASE/rs.json"
```

The comparison ignores generated IDs/timestamps, but not dates, field names,
ordering, review rounds, dedup results, source provenance, or error messages.
Scout scheduling intervals also have deterministic Rust unit assertions.

## Journal-fit recommendation parity (offline)

Snapshot the tracker DB and Qdrant store outside the live tree, then run the
authoritative Python engine and the Rust engine on identical inputs:

```bash
export JFR_PARITY_BASE="$(mktemp -d /tmp/opencode/jfr-parity.XXXXXX)"
python3 - "$JFR_PARITY_BASE" <<'PY'
import sqlite3,sys
src=sqlite3.connect('.data/lm-studio-test/jfr/db.sqlite')
dst=sqlite3.connect(sys.argv[1]+'/db.sqlite');src.backup(dst);dst.close();src.close()
PY
cp -a .data/lm-studio-test/jfr/vectors "$JFR_PARITY_BASE/vectors"

for ms in manuscript_a manuscript_b manuscript_c; do  # replace with your manuscript IDs
  submission_strategy/.venv/bin/python tests-parity/journals_python.py \
    --db "$JFR_PARITY_BASE/db.sqlite" --vectors "$JFR_PARITY_BASE/vectors" \
    --policy submission_strategy/data/policy.toml --manuscript "$ms" \
    --out "$JFR_PARITY_BASE/python-$ms.json"
  cargo run --manifest-path engine/Cargo.toml -p labui-journals --bin journals-check -- \
    recommend "$JFR_PARITY_BASE/db.sqlite" "$JFR_PARITY_BASE/vectors" "$ms" \
    10 25 .data/desktop-models/specter2-base-onnx > "$JFR_PARITY_BASE/rust-$ms.json"
  submission_strategy/.venv/bin/python tests-parity/journals_compare.py \
    "$JFR_PARITY_BASE/python-$ms.json" "$JFR_PARITY_BASE/rust-$ms.json"
done
```

`--no-dense` (Python) and `JFR_NO_DENSE=1` (Rust) cover the scope/TF-IDF-only
path. Rounded scores, policy strings, history, turnaround, rationale, ordering,
and failure entries are exact; raw nearest-article similarities allow 1e-9 for
float64 accumulation order.

## PDF parser and metadata checks

Do not compare current title/year recovery only against old cached parses:
those caches can predate Python's metadata helpers. Keep both the legacy-cache
regression and a fresh **offline PDF-only** oracle. The fresh oracle excludes
library/Mendeley/DOI enrichment; complete ingest/enrichment parity is separate.

```bash
export PARSE_CHECK_BASE="$(mktemp -d /tmp/opencode/parse-check.XXXXXX)"
submission_strategy/.venv/bin/python tests-parity/parse_quality.py prepare \
  --data .data/lm-studio-test --out "$PARSE_CHECK_BASE" --count 50
submission_strategy/.venv/bin/python tests-parity/parse_python.py \
  --manifest "$PARSE_CHECK_BASE/manifest.json" --out "$PARSE_CHECK_BASE/python"

# Fast helper check: both sides use identical parsed sections for year fallback.
submission_strategy/.venv/bin/python tests-parity/metadata_python.py \
  --manifest "$PARSE_CHECK_BASE/python/manifest.json" --out "$PARSE_CHECK_BASE/python-metadata.json"
cargo run --manifest-path engine/Cargo.toml -p labui-ingest --bin title-check -- \
  "$PARSE_CHECK_BASE/python/manifest.json" > "$PARSE_CHECK_BASE/rust-metadata.json"
python3 tests-parity/metadata_compare.py \
  "$PARSE_CHECK_BASE/python-metadata.json" "$PARSE_CHECK_BASE/rust-metadata.json"

# Full parse gate (slow): actual native layout/OCR sections, not helper fixtures.
cp "$PARSE_CHECK_BASE/python/manifest.json" "$PARSE_CHECK_BASE/manifest.json"
RAG_OCR_MODEL_DIR="$PWD/.data/desktop-models/rapidocr" \
  cargo run --manifest-path engine/Cargo.toml -p labui-ingest --bin parse-benchmark -- \
  .data/desktop-spike/models/layout-heron-onnx "$PARSE_CHECK_BASE/manifest.json" "$PARSE_CHECK_BASE/rust"
python3 tests-parity/parse_quality.py compare --out "$PARSE_CHECK_BASE"
```

The helper comparison permits NFKC title ligature equivalence only; author
strings, year values, identifiers and ordering are exact. The full gate retains
its original tokenization and thresholds (F1 .95, headings .90, titles .95,
at most five papers below F1 .90 on the 50-PDF sample). Passing the fast helper
check does not pass the full parser gate.

## Clean desktop and planner/notes browser checks

After building `frontend/` and `engine/`, with Node and Chromium available:

```bash
node tests-parity/desktop-smoke.mjs
```

The runner owns an isolated `/tmp/opencode/desktop-smoke.*` directory, its Rust
engine and its headless Chromium. It does not connect to the live service or
the user's desktop app. It verifies empty startup despite poisoned legacy
path overrides, workspace ownership/top navigation, history/direct routes,
display exit, task/experiment creation, experiment-note write-back, standalone
notes/folder moves and mobile width. Artifacts are kept for inspection.

The manuscript evidence scenario runs after the reader indexes a highlight
and a figure. It searches from an unsaved claim, opens a source page,
checks the title-and-claim search and local DOI lookup, and tests duplicate
prevention, notes, canceling and confirming removal, and relinking. It checks
the saved manuscript and both clips separately. The embedding server uses
synthetic vectors, so the run verifies interactions and data integrity.
It does not measure retrieval quality. The Rust API tests cover all six
relationships, forms, Project Assistant context, stale edits, missing
indexes and read-only access.

For a fresh writable **test** server, independent of web data/config:

```bash
engine/target/debug/labui-engine serve --standalone \
  --data-dir "$(mktemp -d /tmp/opencode/labui-fresh.XXXXXX)" \
  --port 8771 --allow-writes --spa frontend/dist
```

Normal desktop first-run uses its platform app-data directory instead.
Existing-library adoption and headless legacy config remain separate modes.

## Original web UI reference

### Library organiser and PDF reader (2026-12-11)

```bash
submission_strategy/.venv/bin/python tests-parity/library_reader_parity.py
node tests-parity/desktop-smoke.mjs
# Optional Linux native-WebKit read-only check; use the fixture printed above:
python3 tests-parity/webkit-reader-smoke.py /tmp/opencode/desktop-smoke.XXXXXX
```

The parity script creates separate Python/Rust databases and runs **27** original
function vs HTTP snapshots (folders, atomic moves, filtering/pagination, duplicate and
metadata enrichment preview, cached summary/sections/relocated PDF, highlight/figure
persistence, manuscript attachment and deletion). Only generated IDs/timestamps are normalized. It runs no Python
lifespan/models and uses an unreachable local fixture embedding server, never the
real LM Studio instance. Stricter native PNG/path/size validation and read-only
gates are covered by Rust API tests, not claimed as exact Python error parity.

The browser suite also checks the user-selected top-category/left-sub-navigation
layout for every workspace, plus small-window drawer focus, keyboard containment,
Escape, tool selection and resize recovery.

### Split review and safe metadata correction (2026-12-12)

```bash
submission_strategy/.venv/bin/python tests-parity/review_parity.py
node tests-parity/desktop-smoke.mjs
python3 tests-parity/webkit-reader-smoke.py /tmp/opencode/desktop-smoke.XXXXXX
```

The review oracle compares **26** original API snapshots for opening/browsing,
mark/note CRUD, separate snapshots/undo-redo states, text export and paper-scoped
clearing. Generated timestamps and the new native revision are normalized.
Atomic combined snapshots, conflicting-window protection, stricter id/geometry
bounds and read-only behaviour are deliberately tested as native extensions,
not claimed as exact original failure behaviour.

The browser now exercises independent continuous PDF panes, normalized drawn
annotations/figure previews, page notes, autosave, persisted undo/redo, stale
409 recovery and reload/mobile states. Metadata tests cover no-model bibliographic
corrections, an explicitly consented title-dependent embedding refresh, stable
IDs and unsaved forms. Rust tests cover failed refreshes and concurrent edits
without partial writes. The WebKit runner checks both the reader and split review.

### Real-paper / actual LM Studio acceptance (explicit network use)

Unlike the fake-server browser suite, this runner intentionally calls the
configured LM Studio embedding/reranking/generation endpoints. Use only after
approval, with the prior private 50-PDF manifest and existing local model bundles:

```bash
python3 tests-parity/acceptance-real-papers.py \
  --manifest /tmp/opencode/parse-gate-header-recovery-20261209/manifest.json \
  --config "$HOME/.config/labui/labui.env"
```

It copies three representative PDFs (multicolumn, publisher cover, scanned/sparse)
and parser models into a fresh `/tmp/opencode/labui-acceptance.*` library; imports,
parses/indexes, probes actual embeddings, checks PDF/sections, saves review and
metadata, searches, generates an evidence answer with citation checks, creates
notes/a draft/export, then restarts its own engine and checks persistence.
Source PDF hashes are checked. No original DB/service is written or restarted;
cloud credentials are never loaded. Treat scratch logs/config/content as private.

Optional modes are **explicit**, never automatic fallbacks:
- `--serial-reranker`: one outstanding relevance request instead of the original
  two. Some model servers fail during concurrent model initialization.
- `--without-reranker`: tests the no-reranker path and reports that limitation.
- `--skip-generation`: marks generation skipped, not validated.
- `--resume /tmp/opencode/labui-acceptance.XXX`: continue a previously parsed
  scratch fixture after a fix, rather than re-importing real files repeatedly.
- `--trace-model-errors`: temporary loopback diagnostic proxy; failed responses
  remain in the private scratch folder. Never use these artifacts as public logs.

Resume uses the scratch settings unless overridden. `--serial-reranker` explicitly
re-enables LM Studio reranking at concurrency 1 even after a reranking-off run.
Resume rejects symlinks, credentials, mismatched PDF selections and altered copies.
The trace proxy forwards SSE incrementally. Keep `report-*.json` with each run;
`report.json` is only the latest status. A resumed run is not a fresh import.

Initial real reranker concurrency/reload runs failed. Generation also failed
intermittently with reranking disabled. Later direct reranking-off runs passed,
including an exact post-restart answer and note-content check. The current runner
also checks for matching inline citation numbers and static offline HTML export.
These are structural checks; they do not establish scientific correctness.
See `docs/DESKTOP_REVIEW.md` for actual outcomes and limitations.

The runner also records time to headers and total request time, checks effective
model settings and a fixed reranker probe when enabled, then verifies source
cards, saved paper IDs, repeat citation sync, key/ID aliases and BibTeX output.

### Offline replay of a private three-paper capture

Use a successful stream from a stopped acceptance fixture under
`/tmp/opencode/labui-acceptance.*` with checkpointed databases. For example,

```bash
cd engine
LABUI_ACCEPTANCE_SSE=/tmp/opencode/labui-acceptance.yog6qv0g/chat-stream-1797220371256655126.sse \
  cargo test --offline -p labui-api --lib replay_saved_evidence_offline -- --ignored --nocapture
```

The test copies the fixture databases into a temporary directory, queries stored
vectors and BM25, checks the saved answer and sources, then creates a note and
draft and checks reopened exports in process. It makes no model calls. Use the
real runner for fresh embedding, reranking, generation and process restarts.

### Save-race and desktop startup regressions (2026-12-13)

`node tests-parity/desktop-smoke.mjs` now holds back a real save acknowledgement
while a second draft is typed, verifies the second autosave and refreshed
bibliography, simulates competing note and manuscript writers, and checks
discard cancellation, recovery, pending-export protection and publishing links.
It runs the engine with the launch credential on the parent pipe. The real-paper
runner also uses the shell's `--port 0` handshake and records per-run SSE files.

The map workflow refreshes a synthetic one-paper map, selects a topic by
keyboard, checks authenticated JSON/CSV downloads and year filtering, follows
the reader link and asks the evidence agent. It checks that simply opening a
link does not start generation, that web search stays off, and that an empty
selection or a deleted paper cannot broaden the query. Rust tests use a
loopback findings fixture and SQLite failure triggers to exercise rollback,
metadata-only refresh, moved pages, changed source text and stale cloud consent.

Build the matching debug engine (`cargo build --locked -p labui-engine` in
`engine/`) and frontend first. In `desktop/`, run `cargo test --locked --
--include-ignored` to enable the real isolated sidecar startup test alongside
the preference round trip. This checks kernel-selected port reporting, 401/200
authentication and shutdown on parent stdin closure without launching a second
desktop UI. It does not test the platform tray or installer.

The browser suite additionally drives actual local PDF rendering, text
selection, cropped PNGs, saved clips, figure-to-note private images, source-page
handoffs from Chat/Search, unsaved-draft protection and narrow layouts. Its model
discovery/embedding responses are supplied by its own local fake server. Settings
alone still must not request inference. No external browser requests are allowed.

The WebKit check uses system PyGObject/GTK3/WebKit2 4.1 with an ephemeral profile,
an offscreen software-rendered WebView and a separate **read-only** engine.
It requires a GTK display, validates its input is an isolated smoke fixture,
and does not touch/restart the user's native preview or alter graphics settings.
It is not a substitute for Tauri/macOS/Windows installer and hardware checks.

The source-only UI baseline contains original workspace navigation, appearance
options/tokens and source fingerprints, never library records:

```bash
python3 tests-parity/webui_inventory.py --check
python3 -m unittest discover -s tests-parity -p 'test_*.py'
```

After reviewing intentional original-web changes, regenerate with
`python3 tests-parity/webui_inventory.py`. The frontend navigation tests check
implemented links against this source baseline and explicitly enumerate missing
destinations. They do not claim complete screen/workflow parity.

Optional read-only live verification:

```bash
python3 tests-parity/webui_inventory.py --check \
  --live-url http://127.0.0.1:8770 \
  --live-out /tmp/opencode/webui-live-reference.json
```

This GETs only the three source-confirmed read-only workspace overviews and two
static stylesheets. It does not execute page JavaScript, mutate records, send
model requests or persist workspace cookies. Detailed fidelity findings:
`docs/DESKTOP_WEBUI_AUDIT.md`.

### Appearance / settings

```bash
python3 tests-parity/sync_appearance.py --check
# After intentionally updating the original themes.py:
python3 tests-parity/sync_appearance.py
# After updating installed Fontsource packages:
python3 tests-parity/sync_appearance.py --font-licenses
node tests-parity/desktop-smoke.mjs
```

The browser suite supplies a local fake LM Studio model list; it never requests
real inference or writes the user's library. It verifies appearance controls,
local font loading, model selection shared with Chat, connection configuration
validation, pending restart/discard and mobile layout. Native preference tests
cover persistence independent of loopback ports and shell-config roundtrip.

### GitHub dashboard / global model picker

`frontend/src/reference/github-ui.json` pins the user-selected GitHub main
reference at `4e97651c9b004ed5c4d8778bb35c7451b8527c40`, independently of the
local workspace reference. With that Git object fetched:

```bash
python3 tests-parity/github_ui_reference.py --check
```

The desktop browser suite also covers the actual source dashboard's empty,
populated and narrow layouts, local submission/note/conversation links, and the
top-bar model picker (selection/default/refresh, empty/offline/recovery, Escape,
focus restoration and sharing with Settings/Chat). Populated records live only
in the runner's temporary library; a tiny fixture-only SQLite seed supplies
conversation/memory data without inference. The runner needs Python 3 for that
seed, not as a production backend. New dashboard API tests assert authentication,
no storage initialization for an empty read, and visible partial-read failures.
