# LabUI WebUI audit follow-up

Reviewed 16 December 2026 against the local working tree and read-only records.
The source is the user's **LabUI audit — 15 December 2026** note. The remote
page timings and browser observations are from that note. This review did
not repeat the Windows browser session. The original note is unchanged.

## What changed locally

- **R1, search and readiness.** Simulated a remote scorer failure after
  startup. Both search routes previously returned 500 while status stayed
  green. The Python client now sends serial LM Studio ranking requests,
  stops on a failed score and discards incomplete scores. A busy or failed
  scorer lets the WebUI use the combined title, BM25, dense and graph order
  with the same paper scope, diversity and result limit. Search and Chat
  show a warning. Embedding and index failures still surface as errors.
- A fixed pair of passages checks relevance at startup and on health polls
  with a shared 30-second cache. A scoring failure immediately marks the
  reranker unavailable. A later poll or search can recover after the cooldown.
  Each ranking request has a two-second connection timeout and six-second read
  timeout. These are per request. Measure full batch latency on the GPU.
- During an outage expect degraded health, a false reranker flag on RAG status
  and HTTP 503 from readiness. The service startup helper accepts only the
  explicit usable hybrid fallback on a 503. The vector upgrade validator and
  real-model runner reject fallback results. Rust keeps explicit model settings.
- The journal removal control now passes its ID and name through escaped
  HTML data attributes. The old inline JSON broke the existing confirmation
  handler. A rendered-template test covers quotes and apostrophes.
- Local verification passed 321 Python tests, 81 frontend tests, nine parity
  tests and four Node test files. The additional Python model probes passed
  with simulated responses. No hosted deployment, live edit or live deletion.

## P0 status

1. **Verify the restored models — completed 2026-12-16.** Two fresh
   consecutive `~/labui-check-models` passes succeeded on Workstation with
   loopback and LM Studio access. Each pass completed all 15 stages: Python
   query embeddings, paired relevance and streaming adapter; independent empty
   startup; real embeddings; three copied PDFs; native parsing, OCR and
   indexing; metadata, sections and authenticated PDF; durable review and
   bibliographic correction; fixed-passage reranker; reranked hybrid search;
   cited local-model chat; notes/citations/Markdown/BibTeX/offline HTML;
   restart persistence; and unchanged source PDFs. Private artifacts:
   `~/.cache/labui-acceptance/labui-acceptance.niyetv80` (run 1) and
   `~/.cache/labui-acceptance/labui-acceptance.mnf11r08` (run 2).
   Earlier failures were retained: `labui-acceptance.wsczi8v9` failed at
   reranked search while the live service's background `ingest.build_index`
   loaded the embedding model and LM Studio evicted the reranker;
   `labui-acceptance.wi94yh08` failed during chat reranking; and
   `labui-acceptance.u_6pnnco` failed Python readiness during a transient
   LM Studio model-load HTTP 500. No model host settings, live service, or
   live data were changed.
2. The two-pass acceptance gate is satisfied. Reranking was explicitly serial
   (`rerank_concurrency=1`) and enabled for search and Chat in both passes.
3. **Completed locally 2026-12-17 (isolated WebUI, real LM Studio).** Started an
   isolated Python WebUI on a private copy of the acceptance library (3 papers,
   29 chunks; loopback LM Studio proxy; scout/corpus auto-start off; synthetic
   access policy; hosted `8770` untouched). `/api/ready` returned `status:"ok"`,
   `reranker_ready:true`, `hybrid_fallback:false`. GET `/api/rag/search`
   (`limit=3`) returned 3 results in 5.58 s and POST `/api/rag/search`
   (`top_k=3`) returned the same 3 paper IDs in order in 3.82 s, both HTTP 200
   with `paper_id`/`text` and no `rerank_warning`. Chat POST `/api/rag/query`
   (selected paper IDs, `library_only:true`, `web_search:false`) streamed
   `papers` (2 papers, no warning), tokens, `done` with `citations_ok:true`,
   inline citations `[1,2]`, and no error event (103.5 s). The writing lookup
   routes were exercised independently: `/api/rag/citations/autocomplete`
   (empty and key queries), `/api/rag/cite/search` (3-char query returned the
   matching key; 1-char query returned an empty list), and
   `/api/rag/citations/catalog` (full list and filtered title query), all
   HTTP 200. A 40-passage full serial reranker batch completed 40/40 HTTP 200
   requests with 40 finite scores in 6.43 s total (median 129 ms, p95 440 ms,
   max 476 ms; request timeout 2+6 s). Private artifacts:
   `~/.cache/labui-p0-checks/labui-p0-webui.8_nuhzvp/report.json` and
   `reranker-batch.json`.
   Controlled outage/recovery coverage: `tests/test_webui_audit.py` now also
   exercises Chat SSE reranker failure (warning plus `citations_ok:true`,
   no private error text), degraded `/api/health`, 503 `/api/ready`, false
   `/api/rag/status.reranker_ready`, and recovery after cooldown. The
   independent writing-route test is in `tests/test_writing_citations.py`.
4. **Completed locally 2026-12-17 (isolated WebUI with disposable fixtures;
   live read-only access probes).** Access was exercised against a synthetic
   owner policy in an isolated Python WebUI: direct loopback reads returned
   200; forwarded owner requests returned 200; forwarded non-owner and
   anonymous requests returned 403; and a direct local request carrying a
   non-owner `Tailscale-User-Login` returned 403. `/journals` and
   `/api/rag/notes` behaved identically. The 7 middleware tests in
   `tests/test_private_access.py` pass. Live read-only probes showed the same
   loopback policy behavior (direct 200, forwarded owner 200, forwarded
   non-owner/anonymous/wrong-login 403), and the deployed Tailscale Serve
   endpoint is `tailnet only` proxying to loopback `8770`. Harmless GET reads of
   `/journals` and `/api/journals` through Serve returned 200, including with a
   spoofed `Tailscale-User-Login` request header (Serve replaces client-supplied
   identity headers; this host is the owner). A true non-owner tailnet client
   was not available from this machine; the middleware tests and isolated
   forwarded requests cover that path. No live writes occurred.
   With disposable records in the isolated installation, non-owner/forwarded
   writes returned 403 and left records/files unchanged for journal
   create/delete, notes, clips, review marks/notes, tasks, experiments,
   writing projects/files/assets, manuscript-paper links, sessions/memory,
   equipment file removal, and papers. Owner deletions removed only the
   intended data: unused journal (its `corpus_article` row cascaded); a journal
   referenced by a submission was refused with 409 and retained; note-folder
   deletion unfiled but kept its note; library-folder deletion kept the paper
   and cleared membership; clip/style/review mark/note/clear, task, experiment,
   writing file/asset/project (recursive directory removal), link, session
   turns/row, memory/FTS row, and equipment file (record retained) all behaved
   as expected. Experiment deletion kept its mirrored note and unlinked it with
   a `(experiment deleted)` title. Paper deletion hard-removed its chunks,
   vectors/graph entries, clips, parsed JSON and PDF. Headless Chromium on the
   real templates verified the journal and paper `confirm()` controls: cancel
   left each record present; accept deleted it (paper then returned 404). Other
   delete controls retain their confirmation prompts.
   **Recoverable deletion evaluation:** there are no trash/restore routes; paper
   and journal deletion hard-deletes database rows and files immediately with
   no deleted-content backup (the only backup observed is the citation-key
   migration snapshot under `data/rag/citation-key-backups`). Confirmation is
   client-side only and there is no undo. Recommend adding recoverable deletion
   (trash/restore or backup) for papers and journals as a follow-up before
   relying on routine hard deletion; not implemented in this check.
   **Additional finding:** a malformed PNG sent to
   `/api/equipment/{id}/files` raised an uncaught PIL `SyntaxError` in
   `jfr/equipment.py:validate_file`, causing an ASGI 500/connection reset
   instead of a validation error (valid PNG upload works). Fixed in the P2
   quick fix below. Private artifacts:
   `~/.cache/labui-p0-checks/labui-p0-item4.qyeflsbv/report.json`,
   `~/.cache/labui-p0-checks/labui-p0-item4-proxy.json` and runner
   `~/.cache/labui-p0-checks/run_p0_item4.py`.

## P1 completed locally (2026-12-16)

- **Journal recommendations (Python + Rust):** same-manuscript prior
  rejections are flagged with `previously_rejected`/same-manuscript history,
  excluded from ranking (`rank: null`), and appended after ranked results. The
  WebUI and desktop UIs hide them by default behind an explicit toggle and show
  score-spread and evidence-quality labels. Added regression tests in both
  implementations; `labui-journals` passes 7 tests.
- **W1–W2 workflow identifiers and audited correction (Python + Rust):**
  `manuscript_number` and `revision_suffix` are stored per attempt with
  validation and additive schema migrations. Correcting the last transition
  requires an audit note, checks history consistency and allowed transitions,
  preserves transition history, and records a `submission_correction` audit
  row. Python submission workflow suite and Rust `labui-lab` (17 tests) pass.
- **R2–R3 review preview (Python + Rust):** read-only
  `/library/review-preview` returns duplicate candidates verified by normalized
  DOI or normalized/fuzzy title with year/DOI conflict checks, plus DOI, year
  and abstract enrichment suggestions verified by DOI or exact title and
  compatible years. Both responses report `external_lookups:false` and
  `records_modified:false`; no records are merged or written. Python library
  tests, Rust API tests (29 passed, 1 ignored), frontend tests/typecheck/build
  and 27/27 organiser/reader parity snapshots pass.

Full local verification on 16 December: Python suite 329 tests OK; Rust
workspace 169 passed, 1 ignored; frontend 81 tests passed, typecheck and
production build passed; `tests-parity/library_reader_parity.py` 27/27 exact;
`git diff --check` clean. No commit, push, deployment, hosted-service restart,
model-setting change, record merge, or external lookup of private titles was
performed. The running desktop preview was not restarted.

## P2 completed locally (2026-12-17)

- **Equipment upload validation:** `jfr/equipment.py:validate_file` now converts
  PIL `SyntaxError` from corrupt image data into `EquipmentError`, so a
  malformed PNG upload returns HTTP 422 instead of an unhandled ASGI 500 and
  connection reset. Added the corrupt-PNG fixture to
  `tests/test_equipment.py::test_upload_rejects_invalid_files_oversize_photos_and_wrong_parent`.
  All 21 equipment tests and the full Python suite (331 tests) pass. No live
  service restart or hosted change.

## P2 follow-up · 17 December 2026

- **Trash and Restore** are available from Journals in both local versions
  and Paper Search in the WebUI. Desktop has no paper delete action. The two
  libraries stay independent. The existing DELETE endpoints move records to
  Trash. The new controls POST to the dedicated Trash routes so an older
  server without these routes cannot silently hard-delete. No expiry or purge.
- Journal moves retain the complete journal and article rows (including IDs,
  DOI and vector references) inside the same tracker transaction. References
  from submissions prevent deletion. Conflicting DOI or ID restores roll back
  and retain the backup. Trashed journal IDs are reserved during new adds.
- Python paper moves capture the indexed paper, chunks, vectors and embedding
  profile, parsed JSON, managed PDF, clips and images, graph relationships
  and research map evidence. Keep the private `rag/paper-trash/` directory
  with `rag.db` when backing up. The app preserves external originals, stable
  citation keys, reviews and manuscript links. It refuses replacement of
  conflicting files or records and mixed embedding profiles. SHA-256 checks
  cover the record and files. Startup reconciles pending moves before indexing.
  Restore uses same-volume hard links for exclusive file placement. Test other
  filesystems before rollout. Abrupt process exit before database commit was
  tested in both directions. Power loss during a multi-database WAL commit and
  recovery after a whole-index replacement remain unverified.
- **W3–W7** now include estimated and month-only event dates, stage-specific
  rejection reasons, a next-journal link, a separate Revision submitted stage
  and distinct first-event and submission dates. Unrecorded reasons remain
  valid for earlier clients and incomplete historical records. Final publication
  requires a full date. Closed and approximate stages omit exact day counters.
  Existing publication dates survive migration. A failed desktop publication
  transition rolls back the accompanying metadata change.
- **Journal registry** excludes inactive targets on new attempts in the picker
  and backend, keeps historical records, offers per-journal article refresh,
  preserves publisher capitalization and shows full manuscript titles in
  recommendations. The scope-only limited evidence label already existed.
- **Verification** used independent fixtures. All 340 Python tests passed
  with a private home TMPDIR and an in-process selector polling cap for the
  sandbox's blocked asyncio wakeups. Rust lab 18, journals 7 and API 53 passed.
  Five socket tests failed with EPERM and were filtered from the offline rerun.
  One private replay was ignored. All 57 normalized lab snapshots matched,
  including a new estimated-date/rejection case. Frontend 83 tests, typecheck,
  production build, engine and Linux debug shell builds passed. The staged
  engine and all 382 current SPA files match. Vite still warns about chunk size.
  Browser and native interactive runs require sockets. No hosted restart, live
  record or model change, external lookup, commit, push or deployment.

## Journal editing and Lab follow-up · 17 December 2026

- The WebUI and desktop share the editor in
  `submission_strategy/jfr/web/static/journal-editor.js`. Both backends
  support GET and PATCH on `/api/journals/{id}/edit`. The form sends only
  changed details and a base revision. An immediate SQLite transaction
  checks the revision before updating the row in place. A competing edit
  returns 409 and keeps the draft available until the user chooses to
  discard it. A background change to `last_corpus_refresh` alone is safe.
- The journal ID, linked submission history, article IDs, vectors and
  metadata including inactive status stay intact. A publisher name edit
  leaves the recommendation family unchanged unless explicitly edited.
  The editor checks ISSN format and normalizes case and punctuation.
  Electronic-only Crossref results leave the print field empty. Lookup
  tests used recorded shapes with synthetic values. WebUI saves and corpus
  updates refresh the table in place to keep other drafts open.
- The Lab overview and Planner now label linked manuscripts, including for
  completed experiments. No user links or instruments were added. Both
  inventory views show calibration and maintenance separately, flag overdue
  dates individually and retain an earlier next action. The desktop due
  filter now includes today. Both Planners reject malformed open links.
- All 344 Python, 87 frontend and 27 Node tests passed. The Python run used
  a private TMPDIR and the same process-local selector polling cap as above.
  Rust lab 18, journals 7 and API 55 passed offline, with five socket tests
  filtered and one private replay ignored. All 62 lab parity snapshots
  matched. Tests used independent temporary libraries, including read-only,
  inactive, stale and deleted targets. The Node fixtures exercised draft
  protection, conflict and retry, restore, per-journal refresh and Planner
  task and experiment links. Chromium still fails at socket setup with EPERM.
  Browser layout, keyboard focus and native interaction remain unverified.
- The frontend typecheck, production bundle, engine and Linux debug shell
  builds passed. The engine and all 382 current SPA files match the staged
  copies. The debug folder retains 26 older hashed assets. Vite still warns
  about bundle size. No running app or service was restarted.

## W11 manuscript details · 18 December 2026

Both registries and their new and edit forms support ordered authors, a
corresponding author, a planned target journal and multiple file links.
The desktop submission dialog uses the same fields for new manuscripts.
The target is free text. It never starts or redirects an attempt. Names
and links use one line per entry, so commas in names stay intact. If a
byline is present, the corresponding name must match it. These fields
are optional. Only HTTP and HTTPS file links without embedded credentials
are accepted. LabUI does not upload or fetch the files on save. The native
shell opens links through the system browser and offers a copy fallback.

Both databases gain `authors_json`, `corresponding_author`, `target_journal`
and `file_links_json` through additive migrations. The APIs accept `authors`
and `file_links` as arrays and the other fields as strings. Omission preserves
the saved details during edits and Writing pushes. Empty arrays or strings
clear them. GET on a single manuscript supplies the revision for PUT.
A stale edit returns 409. The WebUI keeps the submitted draft visible.

Independent disposable fixtures passed 349 Python tests, 91 frontend tests,
28 Node tests, 82 selected Rust engine tests and 2 shell tests. All 65
normalized lab snapshots matched. The Python test process used a private
temporary directory and capped selector waits for blocked asyncio wakeups.
Five socket tests were filtered. The private replay and the shell lifecycle
test were ignored. The frontend typecheck, production bundle, engine and
Linux debug shell builds passed. Both engine copies and all 382 current
frontend files matched. The debug directory retains 63 older assets. Vite
still warns about bundle size.

The expanded `tests-parity/desktop-smoke.mjs` passed syntax checking. The
sandbox denied the loopback listener with EPERM before Chromium launched.
Verify both creation paths, read-only links, stale saves, copy and system
browser opening in an isolated interactive session. Windows and macOS
launchers were not tested. No live data or hosted services changed.

## W8–W10 manuscript counts and publication path · 18 December 2026

- Both Writing overviews and the desktop dashboard keep `manuscript_count`
  as the registry total. `published_count` counts manuscripts with at least
  one published attempt. `in_progress_count` counts the rest, including
  manuscripts with no attempts, only rejections or withdrawals, acceptance
  or proofs. Active submissions count open attempts independently.
- Both registries show status and filters for All, In progress and Published.
  The desktop dashboard skips published work when suggesting a journal.
  Publishing refreshes the dashboard, registry, Writing and submissions.
- The publication path now includes Revision submitted between Revisions
  and Accepted, explains repeat review rounds and marks proofs as optional.
  The WebUI caption opens the date editor and moves focus to its summary.
  Desktop links to the timeline. Both paths center the current stage when
  the stages overflow the viewport.
- Independent nine-manuscript fixtures with repeat attempts, duplicate
  legacy publication rows and unsubmitted drafts yielded seven in progress,
  two published and three active attempts. All 351 Python, 95 frontend,
  30 Node and 83 selected Rust engine tests passed. All 66 normalized lab
  snapshots matched. Five socket tests were filtered and one private replay
  was ignored. The last UI edits also passed the targeted Python reruns.
- The Linux debug shell, engine and frontend built. Both engine copies and
  all 382 current frontend files matched. The debug folder retains 75 older
  assets. Vite still warns about chunk size. Node simulated the narrow path
  and timeline link. The updated desktop browser test stopped before launch
  with EPERM on the loopback listener. Real browser and native keyboard,
  scrolling, link focus and filter checks remain open.

## R4–R7 · 18 December 2026

- **R4** In Library, open **Review folders, titles & metadata**. An
  unfiled paper gets a suggestion when its title contains every significant
  term of exactly one existing folder. The preview shows the matched terms.
  Ambiguous and numeric-only folder names are skipped.
- **R5** The preview flags Braille and Unicode replacement characters. It
  prefers an unambiguous clean local title with the same normalized DOI and
  compatible year, showing the source paper. Without that evidence it can
  suggest omitting isolated Braille tokens. Embedded damage or conflicting
  sources require manual review. These sections offer no apply action.
  The preview uses read-only connections and performs no external lookups.
  Normalizing each record once took about 0.36 seconds for a synthetic
  818-paper Python preview with no duplicate matches.
- **R6** Scout tests each title and abstract separately, including desktop
  custom phrases. The default filter also recognizes hyphenated gas bubble
  variants. New reports count off-topic records separately after date checks.
  No source queries, week boundaries or historical results changed.
- **R7** Only the scheduler and explicit scan actions initiate background
  runs. Dashboard refreshes read status. The lease blocked overlapping
  workers but allowed a second manual request immediately after a quick
  success. A fixture reproduced this gap. Identical manual requests within
  30 seconds of successful completion now leave the schedule and reports
  unchanged. Errors and partial results can be retried immediately. Reports
  record the trigger going forward. This does not establish what started
  any historical pair of scans. See [Publication Scout](PUBLICATION_SCOUT.md).
- Passed 355 Python, 96 frontend, 32 Node and 96 selected Rust tests.
  Five socket tests were filtered and one private replay was ignored. All
  23 Scout snapshots and 27 organizer/reader snapshots matched, the latter
  via a temporary in-process Axum runner. The Linux debug shell and engine
  built. Both engine copies and all 382 current frontend files matched.
  The staging directory retains 87 earlier assets. Vite reports large
  bundles. The updated desktop smoke script passed syntax checks but the
  loopback listener returned EPERM before Chromium started. Check both
  previews, manual scan feedback and report history in the interactive
  clients using isolated libraries and simulated sources.

## Generator and manuscript labels · 18 December 2026

- Both apps identify the generation provider in Chat and the model picker.
  The WebUI now uses the selected provider name in connection errors and
  project reviews. It keeps model IDs separate from labels and placeholders.
  Each WebUI model or status request reads the catalogue once.
- In `/api/rag/status`, use `generator_provider_id` for the provider ID,
  `generator_provider` for display and `generator_configured` for the
  default model status. `generator_connection_verified` stays false because
  these requests do not test inference. For older clients, `gen_model` and
  `ollama` remain available. The latter retains its existing meaning for
  each backend. On the WebUI it indicates catalogue access, which can
  succeed even with no models. On desktop it mirrors configuration.
- In the writing editor, **Create manuscript** becomes **Update manuscript**
  after linking. The draft hint, project assistant, success messages and
  missing-abstract errors use the same terminology. The `push-jfr` route
  and `jfr_manuscript_id` field remain compatible.
- Passed 357 Python, 98 frontend, 35 Node and 98 selected Rust tests.
  Five Rust socket tests were filtered and one private replay was ignored.
  The Linux debug shell and engine built. Both engine copies and all 382
  current frontend files matched. The debug folder retains 99 earlier assets.
  Vite still warns about bundle size. The browser script passed syntax checks.
  The sandbox denied its loopback listener and Chromium's socket setup in a
  separate local-file check. Interactive tests remain open.

## P2 interactive verification · 18 December 2026

The Linux interactive checks passed on separate disposable WebUI and
desktop libraries. The earlier socket restriction is resolved. Two failures
reproduced in the actual clients and were fixed locally.

- **Native shell.** Tauri denied application commands on the engine origin.
  The earlier capability exposed only core commands. Manuscript links fell
  back to manual copying and the preference getter failed. The main window
  now receives the shell commands for the port announced by its own engine.
  Library creation and adoption remain exclusive to the bundled wizard.
  A regression test checks both window labels, another port and the local
  setup origin against the compiled permissions. A fresh setup reached the
  dashboard. The Linux shell passed preference read/write, external opening
  via xdg-open to an isolated Chromium handler and Copy link with a private
  X display, including read-only mode. No personal clipboard was used.
- **WebUI timeline.** Chromium cleared focus after following the fragment
  link. The shortcut now updates the hash, scrolls the timeline into view
  and focuses the open editor. Enter twice kept focus on its summary, with
  one history entry. Modified clicks retain their normal browser behavior.
  At 390 pixels the current Revision submitted stage was visible in the
  WebUI, desktop Chromium and native WebKitGTK.

### Coverage and limits

- Checked the registry and quick creation paths, author order, corresponding
  author, target, external links, stale draft retention, status filters,
  estimated month dates, rejection reasons and next-journal navigation.
  Writing created and updated a linked manuscript. Chat and the picker
  identified the provider. The tests exercised empty and offline lists.
- Exercised journal edit conflicts, reload, retry, per-journal refresh
  requests, Trash and Restore. WebUI paper restore recovered the disposable
  PDF and index entry. Checked non-owner rejection, separate equipment
  dates, Planner task and experiment links, folder and title previews,
  Scout history, off-topic counts and repeat-scan feedback.
- The Python app ran without its production lifespan. Writing used locally
  cached copies of its declared CDN assets. The tests used local model
  fixtures, simulated publication sources and intercepted article refresh
  requests. The desktop Scout UI used simulated reports. Existing service
  tests cover its filtering and suppression logic. No live scan, real
  inference or hosted restart was needed for these checks.
- Passed 357 Python, 98 frontend, 35 Node, 180 Rust workspace tests, one
  additional offline evidence replay and four shell tests, including the
  authenticated sidecar lifecycle. The extended desktop Chromium run and
  read-only WebKitGTK reader and split review passed on the same fixture.
  Both staged engine copies and all 382 current frontend files matched.
  The debug folder still contains 99 older assets. Windows, macOS and
  signed installers were outside this Linux check.
- Local evidence is in `~/.cache/labui-p2-checks/` and
  `/tmp/opencode/desktop-smoke.4SVGsN/`. The native automation used a
  temporary SPA copy and loopback test proxy. The separate first-run
  check used the rebuilt shell and engine directly.

## Desktop Library maintenance · 18 December 2026

- **Re-OCR** scans indexed passages for broken-glyph text and repairs affected
  papers with the local layout and OCR models. Repairs hold the import
  reservation, keep the original PDF, metadata and saved clips, and write
  replacement passages only after readable OCR text and embeddings are ready.
  Failed or sparse repairs retain the previous passages. Stopping finishes the
  current paper; changing the index cancels the run without partial writes.
  Read-only libraries and installations without OCR models are refused.
- **Index rebuild** recomputes every passage embedding and the full-text index
  from a temporary staged table. The replacement commits only when the
  database version is unchanged; concurrent edits or failures keep the old
  search index. Stopping discards staged vectors, and the legacy index remains
  searchable while embeddings are generated.
- **Paper summaries** are generated only on explicit request. Cached summaries
  and legacy `summaries/*.md` files are read without generating. Requests use
  saved passages (never saved clips), fall back to PDF text when indexed text
  is sparse, skip sparse or garbled papers, and retain the last good summary.
  Failures are recorded separately in `paper_summary_attempts`; users can
  generate missing summaries, selectively retry failures, regenerate one
  paper, or stop after the current paper. Cloud providers require both the
  request scope and background-extraction consent, and the UI identifies the
  provider/model before confirmation. Uploads, status reads and unrelated
  index operations never start generation.
- The desktop Upload page exposes Re-OCR, Retry failed indexing, confirmed
  index rebuild and live stop/progress controls alongside the summary panel.
  Library details offer Generate summary / Regenerate summary for the selected
  paper. Read-only and indexing states disable mutations, and pending/failed
  papers show their recorded reasons.
- **Verification:** 357 Python tests, 107 frontend tests across 31 files,
  35 Node tests and all 189 Rust workspace tests passed (1 ignored),
  including 7 maintenance API tests. `tests-parity/library-maintenance.py`
  passed against disposable fixtures with real local parser/OCR models and
  fake inference: failed indexing retry, sample-paper OCR repair with clips
  retained, rebuild failure leaving old vectors, summary caching/failure and
  selective retry. The extended desktop Chromium smoke run passed summary
  regeneration confirmation/cancel and rebuild confirmation with clips kept.
  Frontend typecheck/build and `git diff --check` passed; Vite reports only its
  existing chunk-size warning. Both staged engine copies match the rebuilt
  engine and all 382 current frontend files match `desktop/target/debug/spa`.
  The running preview process and hosted Python service were not restarted;
  no live records or model settings changed.

## Real record confirmations · 18 December 2026

After the user's explicit confirmation, two real records in the live Python
library were updated. A private SQLite backup was made under
`~/.cache/labui-p0-checks/` first; integrity checks passed afterward.

- A live experiment record is now linked to its manuscript. Its task and equipment assignments were not
  changed.
- A live manuscript's ACS Nano attempt now has both its drafted and withdrawn
  dates set to 2026-11-03, taken from the record's existing transition
  timestamps. No state, journal or note was changed; the user may adjust the
  date later through the timeline editor.
- Equipment inventory changes (including the missing ZetaSizer Nano) were left
  for the user. No access policy, model setting, running service or independent
  desktop-library record was changed, and the live service was not restarted.

## Desktop private-access parity · 18 December 2026

The Rust headless engine now implements the same owner-policy request check as
Python's `PrivateAccessMiddleware`. When `LABUI_ACCESS_POLICY` points to a
policy JSON file, a request with `Tailscale-User-Login` must match
`owner_login` case-insensitively; an unforwarded direct loopback connection is
allowed for local probes; forwarded anonymous/non-owner requests, missing or
invalid policy files, and non-loopback requests without the owner header return
403 with the same `{"detail": "Open LabUI through Tailscale using the account
that owns this PC."}` body. Standalone desktop mode continues to use its
per-launch bearer token and ignores the headless policy. The Rust engine now
serves with connection info so loopback checks work.

Coverage: `labui-api` test `private_access_policy_matches_python_owner_rules`
exercises loopback IPv4/IPv6, forwarded owner/non-owner/anonymous, wrong-login,
missing connection info, SPA fallback, missing/invalid policy files and the
denial body. Full Rust workspace: **190 passed, 1 ignored** (75 in `labui-api`);
Python suite: **357 passed**. The debug engine was rebuilt and both staged
engine copies match it; the running preview was not restarted.
`git diff --check` passed. No live service was restarted and no model setting,
live record or independent desktop library was changed.

## Live WebUI recovery · 18 December 2026

The hosted Python WebUI was partially down despite `/api/health` and
`/api/ready` returning 200: `/equipment`, `/manuscripts`, `/manuscripts/new`
and `/submissions/{id}` returned 500. The running uvicorn process (PID 422872,
started 6 December) still had older Python modules in memory, while updated
Jinja templates from 17–18 December were auto-reloaded from disk. Tracebacks
showed missing context from the mixed versions (`timeline_estimates`, `total`,
`inventory.today`, `ms`).

With explicit user authorization, all live SQLite databases were first backed
up via SQLite's backup API to a private directory under
`~/.cache/labui-p0-checks/` and passed `PRAGMA integrity_check`. Only
`labui.service` was restarted; `labui-model.service` (PID 994, port 11435) and
the desktop preview engine (PID 3386622) were not restarted. Startup loaded the
current working-tree code and applied the additive JFR schema additions
(`manuscript` author/corresponding/planned-journal/file-links columns,
`submission_transition.date_estimated` and `rejection_reason`,
`submission_correction`, `journal_trash`, `corpus_article_trash`).

Post-restart verification: 56 page/API GET routes checked with no 500s,
including all previously failing pages and dynamic equipment/manuscript/
submission/writing/experiment/task routes; `/api/ready` returned
`status:"ok"`, `reranker_ready:true`, `hybrid_fallback:false`; the confirmed
experiment link and manuscript 2026-11-03 history remained intact; no
post-restart application errors appeared in the journal. No record values,
model settings or equipment inventory were changed. The new uvicorn PID is
3830923.

## Desktop release candidate and cross-platform CI · 18–19 December 2026

The Rust desktop implementation received a final local QC pass and was built
for all four targets on native GitHub Actions runners (branch
`release/desktop-0.1.0`, commit `a2bef4a`, CI run `50422432939`). All five
test jobs (frontend and engine on Ubuntu 22.04, macOS 15 arm64, macOS 15
Intel and Windows) and all four bundle jobs (Linux x86_64, macOS arm64, macOS
x86_64, Windows x86_64) succeeded. No Python WebUI functional changes or
deployments were made in this increment; the confirmed records and live
services remain untouched.

ONNX Runtime switched from compile-time linking to `ort` dynamic loading
(`load-dynamic`). Official ONNX Runtime 1.23.0 shared libraries are downloaded
with SHA256 verification and bundled per platform; the runtime finds them via
`ORT_DYLIB_PATH`, executable-relative paths or bundled resource locations.
This fixed missing macOS x86_64 prebuilt and Ubuntu/Windows library
incompatibilities. Two CI-only fixes accompanied it: a Windows test connection
cleanup in `engine/crates/api/src/dashboard.rs` and executable/logged sidecar
staging in `desktop/scripts/stage-sidecar.sh`.

Final local checks after the ONNX switch: Rust workspace 190 passed / 1
ignored, desktop 3 passed / 1 ignored, frontend 107 tests (31 files), Node 35
tests, parity lab 66/66, scout 23/23, library reader 27/27, review 26/26,
quick desktop smoke, Specter2 parity (`dim: 768`, max abs ~1.19e-7) and a
Linux AppImage build. Downloaded unsigned artifacts in
`~/.cache/labui-p0-checks/desktop-ci-50422432939/` contain the sidecar,
SPA, writing standards and platform ONNX Runtime library; macOS DMGs/app
archives, Windows MSI/NSIS installers and Linux packages were inspected and
hashed. Exact sizes and SHA256 sums are recorded in
[the release runbook](DESKTOP_RELEASE.md). The macOS/Windows installers are
unsigned/unnotarized and have not been installed or launched natively; no
signing keys, updater feed, GitHub release, deployment or model-setting change
was made. Live PIDs remain Python WebUI `3830923` (8770), LM Studio adapter
`994` (11435) and read-only Rust preview `3836919` (8771).

## Prioritized remaining audit work

| Priority | Area | Status |
|---|---|---|
| P2 | Lab records | Completed 2026-12-18: a live experiment record was linked to its manuscript. Equipment updates remain for the user. |
| P3 | W12 | Completed 2026-12-18: a live manuscript's ACS Nano history dated 2026-11-03 from recorded transition timestamps; user may edit later. |

Carry applicable workflow changes into both implementations with independent
fixture tests. The two libraries remain separate. Preserve the recorded
changes above, access policy and hosted processes.
