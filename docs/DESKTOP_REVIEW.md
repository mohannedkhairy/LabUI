# LabUI desktop engineering review — 2026-12-13

**Decision: keep the desktop implementation and the approved design. It is
not ready to replace the live application.** The main risks were incorrect
success reporting, loss of edits, and changes to the set of papers or the
provider receiving them. The current fixes address concrete failures in those
paths. The real-model reliability and release gates remain open.

## Follow-up on 2026-12-17

The later [P2 increment](WEBUI_AUDIT_2026-12-15.md) adds local Trash and
Restore on the existing delete paths, interrupted paper transfer tests and
submission date, outcome and migration fixes. The hard-delete assessment
below describes the installation before those changes. The hosted service
was left unchanged.

Isolated WebUI recovery/search verification closed P0 item 3 locally: on a
private copy of the acceptance library with real LM Studio, GET and POST
`/api/rag/search` returned identical ranked results without warnings, Chat
streamed cited output with `citations_ok:true`, independent writing lookup
routes behaved distinctly, and 40 serial reranker requests all succeeded in
6.43 s total (median 129 ms, max 476 ms). Chat SSE outage/recovery is now in
`tests/test_webui_audit.py`; writing-route coverage is in
`tests/test_writing_citations.py`.

P0 item 4 closed locally the same day: access checks confirmed loopback/owner
reads return 200 and forwarded non-owner/anonymous/wrong-login requests return
403 (including write denials that left records/files unchanged); isolated
disposable CRUD/deletion checks passed for all reviewed delete controls,
including 409 retention for a journal referenced by a submission and note
preservation on folder/experiment deletion. Headless Chromium verified cancel
and accept on the real journal and paper confirmation dialogs. Recoverable
deletion was evaluated: papers/journals are hard-deleted immediately with no
trash/restore or deleted-content backup, so recoverable deletion is recorded as
a P2 decision; the malformed-PNG equipment upload 500 found during this check
was then fixed (`validate_file` catches PIL `SyntaxError`; corrupt-PNG test
returns 422; 21 equipment tests pass). Live probes were read-only; no hosted
restart, model-setting change, live-data edit or deployment. The remaining
P2/P3 backlog stays open.

## Desktop Library maintenance follow-up · 2026-12-18

The desktop Library now supports Re-OCR repair, retry of failed indexing,
atomic search-index rebuilds, and explicitly requested paper summaries with
caching, selective retry and stop. Index replacement is staged and commits
only when concurrent library changes are absent; failed OCR or rebuild keeps
the previous index, and status reads never trigger paid generation. The
native disposable maintenance fixture passed real local OCR/PDF processing
with simulated model inference, and the extended desktop Chromium smoke run
passed summary regeneration and rebuild confirmation. Python 357, frontend
107, Node 35 and Rust workspace 189 tests passed (1 ignored); both staged
engine copies and all 382 frontend files match the current build. The
running preview was not restarted and no live record or model setting was
changed at that point. On 2026-12-18, with explicit user confirmation, two
live Python records were updated after a private backup: a live experiment
record was linked to its manuscript, and an undated live manuscript's ACS Nano
history received 2026-11-03 dates from its recorded transition timestamps.
Equipment updates were left for the user, and the independent desktop library
and running services were not changed. With those confirmations, no automated
P2/P3 audit items remain; provider, cross-platform and cutover release gates
remain open.

## Follow-up on 2026-12-16

The serial-reranking real-model gate closed: `~/labui-check-models` completed
two fresh consecutive passes (all 15 stages each, including reranked search
and cited Chat, export, restart and unchanged sources). Private artifacts:
`labui-acceptance.niyetv80` and `labui-acceptance.mnf11r08`. Earlier failures
are retained and attributed in [the current audit](WEBUI_AUDIT_2026-12-15.md);
one coincided with the live service's background `ingest.build_index`
embedding request evicting the reranker. P1 journal history/ranking, W1–W2
identifiers/audited correction and R2–R3 review preview are implemented and
verified locally. Isolated WebUI recovery, access/deletion checks and P2/P3
backlog remain open. No hosted restart, model-setting change or deployment.

## Follow-up on 2026-12-14

Manuscript recovery now covers process exits before and after commit. Citation
sync, bibliography deduplication, tracker rollback, CodeMirror 5 completion and
temporary document attachments are implemented. [The handoff](DESKTOP_HANDOFF.md)
records offline coverage, test exceptions and pending interactive checks.
Model configuration and verified readiness are separate. The acceptance runner
checks effective settings, probes the reranker, records request timings and
compares saved source cards and paper IDs after restart.

## Headless private-access follow-up · 2026-12-18

Rust headless mode now has Python's owner-identity middleware: when
`LABUI_ACCESS_POLICY` is configured, `Tailscale-User-Login` must match the
policy's `owner_login` case-insensitively, unforwarded direct loopback requests
remain allowed for local health/owner probes, and all other requests receive
403 with Python's detail message. Missing/invalid policies deny access.
Standalone desktop mode stays on its per-launch bearer token and ignores this
headless policy. The new `private_access_policy_matches_python_owner_rules`
test covers owner/non-owner, forwarded, IPv4/IPv6 loopback, malformed policy and
SPA routes. Rust workspace 190 passed (1 ignored), Python 357 passed; the debug
engine was rebuilt and both staged engine copies match it. Hosted
service/restart, records, model settings and independent desktop data were
untouched; provider, cross-platform packaging and cutover gates remain open.

## Live WebUI recovery follow-up · 2026-12-18

The hosted Python WebUI was partially down: Equipment, Manuscripts,
Manuscripts/New and Submission detail returned 500s because the old uvicorn
process had stale Python modules in memory while Jinja templates had
auto-reloaded from the updated working tree. With explicit user authorization,
live SQLite databases were privately backed up and integrity-checked, then only
`labui.service` was restarted (model adapter PID 994 and desktop preview PID
3386622 untouched). Startup applied the additive JFR schema additions; 56 GET
routes passed with no 500s, `/api/ready` reported ok with reranker ready, and
the confirmed experiment link and manuscript 2026-11-03 history remained
intact. No model settings or record values changed.

## Release-candidate QC and cross-platform CI follow-up · 18–19 December 2026

The Rust desktop release candidate was committed to branch
`release/desktop-0.1.0` and built on native GitHub Actions runners. Final CI
run `50422432939` (`a2bef4a`) passed all five test jobs (frontend and engine on
Ubuntu 22.04, macOS 15 arm64, macOS 15 Intel and Windows) and all four Tauri
bundle jobs. Commits: `778d6fe` (dynamic ONNX Runtime import/bundling),
`708a71d` (Windows test fixture cleanup) and `a2bef4a` (executable/logged
sidecar staging hook). Earlier failed runs `50417297216` and `50419984076`
were superseded.

ONNX Runtime now uses `ort` dynamic loading (`load-dynamic`) with official
1.23.0 shared libraries staged after SHA256 verification and bundled under
`Resources/onnxruntime` on macOS, `usr/lib/LabUI/onnxruntime` on Linux and the
Windows resource directory. `engine/crates/core/src/ort_env.rs` resolves the
library from `ORT_DYLIB_PATH`, executable-relative locations or bundled
resource paths; `desktop/src/main.rs` sets `ORT_DYLIB_PATH` for the sidecar.
This removes compile-time prebuilt/glibc/CRT incompatibilities on the native
runners. The engine binary has no direct ONNX Runtime link dependency.

Local post-switch QC passed: Rust workspace 190 passed / 1 ignored, desktop 3
passed / 1 ignored, frontend 107 tests across 31 files, Node 35 tests, parity
snapshots (lab 66/66, scout 23/23, library reader 27/27, review 26/26), quick
desktop smoke, Specter2 parity (`dim: 768`, max abs `1.19e-7`) and a Linux
AppImage build. Downloaded unsigned artifacts under
`~/.cache/labui-p0-checks/desktop-ci-50422432939/` were verified for sidecar,
SPA, writing standards and platform ONNX Runtime library: macOS arm64/x86_64
DMGs and `.app.tar.gz` (Mach-O, 417 archive entries), Windows MSI and NSIS
installers (MSI table includes both executables, `onnxruntime.dll`, SPA and
writing standards), and Linux AppImage/deb/rpm/pacman packages. Exact sizes
and SHA256 sums are in [the release runbook](DESKTOP_RELEASE.md).

Limitations: the macOS and Windows installers were only inspected as
archives/PE/MSI tables on the Linux host, not installed or launched natively.
They are unsigned/unnotarized, have no updater keys or feed, and were not
published. The live Python service (`3830923` on 8770), LM Studio adapter
(`994` on 11435), read-only Rust preview (`3836919` on 8771) and confirmed
records were left untouched; the demo question remains unsent. No release,
deployment, signing key, credential or model-setting change occurred. Native
installer tests, code signing/notarization, real-provider validation and
cutover approval remain open release gates.

## What was right

- The independent desktop library, separate engine, and copied-paper fixtures
  let us verify writes and restarts without migrating or modifying the live
  Python library. The historical comparison servers and open preview were not
  used as write targets.
- The user-selected `latest@6021832` is the baseline; `main@4e97651` supplies
  the dashboard and global generator picker only. Keep the category tabs on
  top and contextual navigation on the left. The inventory covers 39 templates,
  28 page templates, 23 workspace links, six palettes and six font sets.
- Preserving paper IDs and citation aliases, separating embeddings/reranking
  from text generation, and requiring embedding refresh for title changes are
  sound compatibility decisions. Changing a generator must not rebuild an index.
- The library, PDF reader, split review, metadata correction, editable scout
  phrases and separate cloud consent controls have actual workflows and tests.
  The most useful checks compare with the original, exercise failures, and
  reopen stored work. Counting routes or green builds cannot establish parity.

## What went wrong and what changed

| Problem | Correction and evidence |
|---|---|
| Earlier reporting overstated completion and missed a failed repeat after a passing diagnostic. | Recorded failures alongside passes below. The acceptance runner distinguishes resumed runs, skipped stages, reranking mode, trace mode, actual inline citations and restarted content. Reports are saved per run. |
| Chat could signal completion before storage succeeded. Truncated streams, empty answers or missing citations could look successful. | Turn insertion and count changes share a transaction. Persist before `done`; surface errors, retain failed questions and distinguish stopped output. Require inline numbers for retrieved evidence when the agent requires citations; bound range parsing. |
| A slow acknowledgement could erase newer typing. Another writer could overwrite a draft or review. | Writing follows the original 2.5 s autosave interval, keeps newer edits, checks revisions and refreshes citations. Notes and review reject stale saves. Navigation guards, reload and recovery copies protect pending drafts. Browser tests exercise competing writers and delayed acknowledgements. |
| A project delete recursively removed personal files in the project directory. File writes and database changes could disagree on commit failure. | Delete only registered files, stage removals and restore on failed transactions. Roll back section/asset writes on failed commits when the file still matches the attempted write. Reorder in one transaction. Deferred foreign-key failures exercise this path. A power loss between filesystem and database operations still needs separate recovery testing. |
| HTML export depended on remote scripts and could interpret raw document content as executable markup. | Render static HTML locally, escape raw HTML, restrict links and avoid external image loads. Figures are described rather than embedded; full typeset math and figure fidelity are outstanding. |
| Refreshing the map deleted the parent paper, cascading into findings even for metadata edits. A failed claim replacement could also leave partial records. | Use a consistent source snapshot, update papers in place, retain text-hash-matched findings and update page locations. Replace mentions per paper and claims/checkpoints per passage in transactions. SQLite failure triggers test both rollbacks. Unicode topic offsets now use characters. |
| Map exports lacked desktop authentication, year filters were lost, and the Chat scope control was a placeholder. | Authenticated JSON/CSV downloads use a consistent filtered snapshot. Topic rings, keyboard selection, focus, page links and evidence-agent handoff are wired. Scope resolution blocks sending when empty; scoped retrieval excludes web/document context and rechecks paper ownership before reranking. A prefilled question requires Send. |
| Provider changes could leave queued cloud extraction requests using prior consent. Model discovery and single probes were treated too optimistically. | Check the current endpoint/model and permission before starting. Saving generation settings stops a running findings batch after the current passage; a failed cloud response stops the batch. Session-only keys remain the default. Discovery, probes, real generation and structured output are separate checks. |
| Malformed embedding batches could assign a vector to the wrong passage. The serial limit was local to a request. | Validate response indices, dimensions, numbers and norms. Share reranker slots across requests and probes; observe failures in completion order, return scores in input order. Keep serial mode explicit. |
| Launch secrets were visible in process arguments, startup trusted any listener at a probed port, and generated sidecars could become stale. | Use stdin for the launch token and a bound-port announcement from the child. Limit query credentials to file reads and navigation to the application origin. Build/stage matching binaries, ignore generated executables and use portable test directories. Request graceful child shutdown before a bounded fallback. |
| Direct publishing URLs were missing; unknown URLs silently opened Calendar. | Published papers and Journals now have direct routes; project deep links open the project. Unsupported paths have a recovery screen. Shared panels still need comparison with the original standalone screens. |

## Verification and limits

- Linux: 138 Rust workspace tests, 52 frontend tests, 2 native tests including
  an isolated child process (unauthorized/authorized requests and shutdown).
  Engine, production frontend and debug desktop builds passed. Vite still
  reports large JavaScript chunks.
- During this review: 26/26 review snapshots and 26/26 library/reader snapshots
  matched. Chromium exercised the workflows above with a fixture model server,
  including authenticated filtered exports, scoped Chat and a missing selection.
  WebKitGTK 2.54 rendered the authenticated reader, saved image and both review
  panes in read-only mode. These are not signed installer or interactive tray tests.
- Three copied PDFs covered multicolumn text, a publisher cover and a scanned
  or sparse document. Fresh upload, parsing, OCR and indexing were earlier
  stages. Later runs **resumed** those indexed copies. Source hashes matched.
  No production API keys were used.

| Real LM Studio evidence | Outcome |
|---|---|
| Earlier local generation attempts | Two interruptions after 546 and 254 token events. A successful diagnostic did not establish reliability. |
| Reranking off, direct runs `1797219854916567864`, `1797220270581079497` | Both passed. The latter checked inline numbers **1 and 2** against returned papers, saved assistant text and notes after restart, and Markdown and offline HTML export. Citation numbers establish linkage, not correctness of claims. |
| Reranker probes | Concurrent requests previously returned 500/200. Serial probes and searches have succeeded; a prior model load also aborted with HTTP 400. |
| Serial, direct `1797220478147586415` | Standalone search passed. Chat generation stopped before the first answer token. |
| Serial, traced `1797221000898702552` | Standalone search passed. Chat's own reranker request returned HTTP 400 (`terminated`) before generation. Root cause remains unconfirmed. |
| Serial, fresh `1797224957992063885` (Dec 13 archive) | Embedding, three imports and reranked search passed. Generation stopped with zero answer tokens. No matching model-host logs were available. |
| Serial, fresh `1797261328349820274` and `1797262546009068419` (Dec 14) | Socket creation denied at startup before model requests. No new inference result. |
| Serial, fresh `1797436022176134833` and `1797436280145862726` (Dec 16) | Both passed all 15 stages with reranking enabled in search and Chat (`rerank_concurrency=1`), citations, exports, restart persistence and unchanged source PDFs. Earlier Dec 16 failures retained: auto-index contention (`wsczi8v9`), chat rerank (`wi94yh08`), transient model-load 500 (`u_6pnnco`). |

Evidence is local: `/tmp/opencode/labui-audit-*.log`, Chromium fixture
`/tmp/opencode/desktop-smoke.AnWSL1/`, WebKit fixture
`/tmp/opencode/desktop-smoke.thN7aL/`, previous private reports under
`/tmp/opencode/labui-acceptance.yog6qv0g/`, and the 16 December private
reports under `~/.cache/labui-acceptance/`. Do not distribute paper content,
credentials, model responses or private configuration with the code.

## Remaining work in priority order

1. **Reliability and integrity:** the two consecutive full serial-reranking
   runs now pass; retain the earlier failure evidence and avoid live indexing
   contention during acceptance. Still exercise process interruption, recovery
   of staged files, multi-window edits, remaining form guards and large
   libraries. No automatic paid retry or silent provider/reranker change.
2. **Daily writing and research** — verify CodeMirror completion, autosave,
   bibliography, tracker handoff and the new manuscript registry interactively.
   The editor and evidence page now support paper search and links. Finish offline figure and
   math rendering, Re-OCR, summaries, image attachments and map comparison
   and reading paths. Research memory now supports local saving and explicit
   semantic indexing. Verify with real embeddings and review consent before
   implementing automatic extraction or using saved memories in Chat prompts.
   Check sample management, phrase insertion and opt-in Style Writer use
   interactively. The local matcher agrees with the original on 165 examples.
3. **Screen coverage** — All 23 original destinations are reachable. Check
   the Lab, Research and Writing overviews interactively, including read-only
   and narrow windows. The global command palette now searches six record
   types. Check keyboard interaction, draft protection and performance on
   large libraries. See [the screen matrix](DESKTOP_WEBUI_AUDIT.md) for
   remaining workflow gaps and the new manuscript evidence checks.
4. **Provider and release gates:** verify actual OpenAI, Claude, regular DashScope
   and compatible gateway behavior with authorized accounts. Review remembered-key
   storage and private file URLs. Test native setup, close/tray cancellation,
   platform-specific paths, accessibility, offline resources, installers and
   signed updates. See [release runbook](DESKTOP_RELEASE.md).

The rewrite is local work on `desktop`, largely untracked. No commit, push,
service change, live-library adoption or cutover was performed.
