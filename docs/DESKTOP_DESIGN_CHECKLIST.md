# Desktop design completion checklist

Reviewed 2026-12-13 against the current React screens, native setup and web
workspace inventory. This is a current UX checklist, not a claim of complete
feature parity. Keep the independent desktop library and live web service separate.

**Fidelity rule:** follow the original web UI, not a newly invented dashboard.
`docs/DESKTOP_WEBUI_AUDIT.md` maps the verified live/source reference to the
desktop and records the specific missing/condensed workflows. Keep only the
user-directed adaptations: top category tabs with left sub-navigation, global Lab display, independent
empty data and necessary native/offline implementation details.

## Established

- [x] Main workspace categories above; active workspace tools on the left
  (2026-12-11 user correction). Small windows use a keyboard-accessible left drawer.
- [x] Lab / Research & AI / Writing & Publishing ownership separated.
- [x] Lab display is an application-level action.
- [x] Clean desktop setup with independent empty data; no automatic web import.
- [x] Route/history, responsive navigation and primary planner/notes write-flow
  browser checks.
- [x] Native PDF parsing quality gate passes on the 50-PDF sample. Exact
  end-to-end bibliographic parity remains separate.
- [x] GitHub main's dashboard composition and global generator picker, with
  real independent-library data, empty/offline/error states and Search everything.

## 1. Make a fresh app usable

- [x] Add papers screen: file picker, multi-file/folder drop, validation,
  per-file results and clear duplicate handling. Matches `research_upload.html`
  except Re-OCR of existing papers and summary generation, which are visibly
  unavailable in this build rather than faked.
- [x] Visible parse / embed / index progress and per-file failures. Dedicated
  per-file retry actions remain; re-running Index now or re-uploading is the
  current path.
- [x] Correct and test the distinct paper-import and chat-attachment APIs,
  including separate 200 MB/50 MB caps, staged writes and per-file results.
- [x] Independent LM Studio URL, generation/embedding/reranking configuration,
  persistent shared generation-model picker, discovery errors and embedding
  identity protection. Configuration is explicitly applied on restart.
- [x] Separate local/cloud generation profiles: OpenAI, Claude, Alibaba regular
  APIs and OpenAI-compatible gateways. Explicit privacy/extraction consent,
  session-only credentials by default, optional unencrypted private local
  persistence, scoped model overrides, discovery, test and streaming checks.
  Generation changes apply to new requests immediately; retrieval is unchanged.
- [x] Editable scout phrases in Settings and Publication scout, validation,
  persistence and per-scan snapshots. Original default queries preserve parity.
- [ ] Real-key cloud model/inference/structured-output verification. All current
  provider tests are isolated fakes; no production credential was supplied.
- [ ] OS-keychain credential integration, if required for release; remembered
  keys currently use explicit opt-in unencrypted local storage.
- [x] Explicit fixed-text embedding/reranker inference probes, separate from
  catalogue discovery, plus a serial-reranking compatibility option.
- [ ] Guided whole-index rebuilds and dependable real-server reranker operation.
  The real three-PDF round trip passed with reranking explicitly off; independent
  serial probes/search passed, but server concurrency/reload failures remain.
  Both latest serial runs failed in Chat after successful standalone searches:
  one interrupted generation and one HTTP 400 during Chat's own reranking.
- [x] Isolated real-paper acceptance: native import/parse/index, hybrid retrieval,
  local evidence Chat/citations, review/metadata, notes/writing export and restart.
  Earlier direct generation failed after partial output; two subsequent direct
  reranking-off runs passed. The cause of the earlier failures is unconfirmed.
  This is not real cloud-account or every-feature validation.
- [ ] Local model download/status controls and an honest offline-ready state.
- [ ] Actionable empty states linking directly to setup/import/creation.

## 2. Apply one visual language to every screen

- [ ] Carry the web app's BENCH tokens beyond the header: surfaces, type,
  signal/data/status colours, borders, spacing and density.
- [x] Preserve the original six palettes, six font sets and background choices,
  with licensed local assets. Do not approximate the palette/font system.
- [ ] Consolidate buttons, fields, cards, tables, badges, dialogs, drawers,
  progress, notices and empty/error/loading states.
- [x] Appearance settings: light/dark/system, palette and typography; persist
  choices locally with bundled assets and no CDN dependency.
  Native choices live in shell storage across ephemeral engine ports; browser
  server-mode choices remain browser-local. Font bundles currently cover Latin;
  non-Latin glyphs use platform fallback fonts.
- [ ] Verify both themes and compact/narrow layouts across every workspace,
  not only the navigation/planner smoke scenario.

## 3. Complete navigation and workspace entry points

- [x] Each workspace opens its original Overview with counts, local records,
  empty states and quick actions. The global Dashboard stays available.
- [ ] Check overview layouts, keyboard navigation, agent selection, planner
  editors and scout report links interactively on wide and narrow screens.
- [x] Global search and command palette from the header, Dashboard, Ctrl+K
  and Command+K. Includes six record types, page links and appearance controls.
- [ ] Check palette focus, shortcuts, record navigation, canceled draft
  navigation and narrow windows interactively.
- [x] Open Manuscript evidence from the command palette or a registry row.
  Preserve both original manuscript query parameters on the Research route.
- [x] Paper review: original independent continuous panes, marks/figure previews,
  page-linked notebook, undo/redo, export and durable conflict-aware saving.
- [x] Research memory list and search, local creation, Chat answer saving,
  conversation links, opt-in indexing and confirmed deletion.
- [ ] Verify the memory workflow interactively and against real embeddings.
  Automatic extraction and Chat recall remain open.
- [x] Writing style samples, local phrase analysis, published examples, phrase
  filters, hidden sentences, section patterns and Style Writer sample preview.
- [ ] Verify keyboard and narrow-screen interaction, clipboard behavior, and
  the opt-in Style Writer flow with a configured generation provider.
- [x] Published papers and Journals have original sidebar links and direct routes
  to the existing panels. `/write/{id}` opens the selected project. Unknown
  routes show a useful recovery screen.
- [x] Independent manuscript registry, creation and editing, including attached
  clip links, recommendations, submission history and stale-edit protection.
- [x] Verify the registry in Chromium and the Linux shell, including stale
  drafts, read-only file links, external opening and copying.
- [x] Search indexed passages or local metadata, link papers with the six
  tracker relationships, edit notes and remove links independently of clips.
- [ ] Finish publication and journal screen parity and equipment creation/edit URLs.

## 4. Finish daily workflows

- [x] Original library folder/list/reference-details organiser, folder CRUD,
  bulk/per-paper moves, cached summaries, pagination and read-only/error states.
- [x] Dedicated PDF reader with local PDF.js, page/zoom/text selection, saved
  highlights/figure clips, manuscript attachment and figure/highlight-to-note.
  Chromium write-flow and Linux WebKit read-only rendering checks pass.
- [x] Split-review workflow and metadata correction. Title edits refresh passage
  embeddings atomically, preserve citation identifiers and survive index upserts.
  Browser/conflict/reload and Linux WebKit read-only checks pass.
- [ ] Re-OCR and summary generation.
- [ ] Keyboard-equivalent figure-region selection and remaining reader
  accessibility/native-platform checks.
- [ ] Verify temporary PDF/text attachments interactively. Finish image support,
  source-to-paper navigation and connection/retry polish.
- [x] Guarded writing autosave, keyboard save, citation refresh, export feedback,
  offline static HTML and stale-save draft recovery. Notes protect dirty drafts
  against internal navigation and conflicting writes, including planner mirrors.
- [ ] Verify the new CodeMirror 5 editor, inline citation autocomplete, section
  tools, bibliography and tracker handoff in Chromium and WebKit. Compare
  shortcuts and keyboard focus with the original. Finish offline math and figures.
- [x] Graph topic arcs/paper rings, keyboard node activation, filtered authenticated
  exports, source-page links and graph-to-scoped-Chat handoff. Missing evidence
  blocks inference. Unchanged passages retain findings through metadata refresh.
- [ ] Graph comparison/reading-path views, dense layout, full inspector pagination,
  keyboard zoom/pan, and mobile interaction checks.
- [ ] Extend draft protection to remaining forms and exercise native close/tray
  quit interactively on supported platforms. Review, notes, writing and model
  settings have guards. Force-kill/crash recovery is a separate requirement.
- [ ] Finish edit/delete/drag/drop/validation regression coverage for lab and
  publishing workflows, beyond the primary creation/notes smoke paths.
- [ ] Display-specific configuration, fullscreen/idle behaviour and reduced
  motion/accessibility verification.
  Follow the actual original instrument-panel composition/bubble treatment,
  rather than treating matching aggregate data as visual completion.

## 5. Accessibility and interaction quality

- [ ] Dialog roles, focus trapping/restoration, Escape handling and keyboard
  operation.
- [ ] Clear form labels, inline validation, destructive-action confirmations
  and status announcements.
- [ ] Contrast, zoom, reduced motion and smaller-window checks on every page.
- [ ] Consistent long-running job, partial failure, cancellation and recovery UX.

## 6. Release-only gates (after the app workflows)

- [ ] Linux/macOS/Windows native-WebView and installer checks.
- [ ] Model/resource distribution, licences and cold-start/offline testing.
- [ ] Performance and large-library regression tests using isolated fixtures.
- [ ] Real signing/updater/notarization verification once authorized credentials
  and feeds exist.
- [ ] Remaining API/security/parity checks; no live service cutover without
  separate authorization.

## Implementation order

Library Re-OCR, summaries, retries and index rebuilds → remaining research,
writing and publishing interactions → accessibility and responsive checks
→ release gates.
Fresh-app setup/model configuration remains a necessary native extension in
parallel; it does not replace the original tools.

Treat obvious data-loss risks as immediate fixes rather than waiting for the
visual pass. Keep test records out of the user's new desktop library.

For each screen, record its original template/scripts/actions, implement with
isolated fixtures, compare empty/loading/error/populated states and relevant
themes/viewports, then run interaction tests before calling it complete.
