// review.html / review.js: two independent continuous panes of the same PDF.
import { useCallback, useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { getDocument, GlobalWorkerOptions, type PDFDocumentProxy } from "pdfjs-dist";
import workerUrl from "pdfjs-dist/build/pdf.worker.min.mjs?url";
import "pdfjs-dist/web/pdf_viewer.css";
import { api, authHeaders, fetchLibrary, put, responseError, type ReadyResponse } from "../api";
import { ReviewFigure, ReviewPdfPane, type ReviewPaneHandle } from "../components/ReviewPdfPane";
import { downloadReview, reviewContent, type ReviewContent, type ReviewMark, type ReviewSnapshot, type ReviewTool } from "../lib/review";
import { NAVIGATION_REQUEST } from "../lib/navigationGuard";
import PaperMetadataEditor from "../components/PaperMetadataEditor";
import type { PaperDetail } from "../types";
import type { FollowLink } from "./DashboardPage";
import "./library.css";
import "./review.css";

GlobalWorkerOptions.workerSrc = workerUrl;
const empty = (): ReviewContent => ({ marks: [], notes: [] });
const message = (e: unknown) => e instanceof Error ? e.message : String(e);
interface NoteDraft { id?: string; page: number; text: string; kind: string }

export default function PaperReviewPage({ follow }: { follow: FollowLink }) {
  const id = new URLSearchParams(window.location.search).get("paper_id") ?? "";
  const root = `/rag/review/paper/${encodeURIComponent(id)}`;
  const client = useQueryClient();
  const ready = useQuery({ queryKey: ["ready"], queryFn: () => api<ReadyResponse>("/ready") });
  const writable = ready.data?.allow_writes === true;
  const metadata = useQuery({ queryKey: ["paper", id], queryFn: () => api<PaperDetail>(`/rag/paper?id=${encodeURIComponent(id)}`), enabled: !!id });
  const [doc, setDoc] = useState<PDFDocumentProxy | null>(null);
  const [pdfError, setPdfError] = useState(""), [loadError, setLoadError] = useState("");
  const [attempt, setAttempt] = useState(0), [loaded, setLoaded] = useState(false);
  const [content, setContent] = useState<ReviewContent>(empty);
  const latest = useRef(content); latest.current = content;
  const saved = useRef(""), revision = useRef(0);
  const undo = useRef<ReviewContent[]>([]), redo = useRef<ReviewContent[]>([]);
  const inFlight = useRef<Promise<boolean> | null>(null);
  const mounted = useRef(true);
  const [saving, setSaving] = useState(false), [error, setError] = useState(""), [blocked, setBlocked] = useState(false);
  const [tool, setTool] = useState<ReviewTool>("read"), [color, setColor] = useState("#f4d75e");
  const [selected, setSelected] = useState<string | null>(null);
  const [tab, setTab] = useState<"notes" | "marks" | "metadata">("notes");
  const [active, setActive] = useState<"L" | "R">("L");
  const [pages, setPages] = useState({ L: 1, R: 1 });
  const [draft, setDraft] = useState<NoteDraft | null>(null);
  const L = useRef<ReviewPaneHandle>(null), R = useRef<ReviewPaneHandle>(null);
  const digest = JSON.stringify(content), dirty = loaded && saved.current !== digest;
  const title = metadata.data?.title || id || "Paper review";

  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  useEffect(() => {
    if (!id) return;
    let active = true;
    setLoaded(false); setLoadError(""); setError(""); setBlocked(false);
    void api<ReviewSnapshot>(root).then((snapshot) => {
      if (!active) return;
      const next = reviewContent(snapshot);
      saved.current = JSON.stringify(next); revision.current = snapshot.revision;
      latest.current = next; setContent(next); undo.current = []; redo.current = []; setLoaded(true);
    }, (e: unknown) => { if (active) setLoadError(message(e)); });
    return () => { active = false; };
  }, [id, root, attempt]);
  useEffect(() => {
    if (!id) return;
    let active = true;
    setDoc(null); setPdfError("");
    const task = getDocument({ url: `/api/rag/pdf?id=${encodeURIComponent(id)}`, httpHeaders: authHeaders(),
      cMapUrl: "/pdfjs/cmaps/", cMapPacked: true, standardFontDataUrl: "/pdfjs/standard_fonts/", wasmUrl: "/pdfjs/wasm/" });
    void task.promise.then((document) => { if (active) setDoc(document); },
      (e: unknown) => { if (active) setPdfError(message(e)); });
    return () => { active = false; void task.destroy().catch(() => {}); };
  }, [id, attempt]);

  const save = useCallback((manual = false): Promise<boolean> => {
    if (inFlight.current) return inFlight.current;
    if (!writable || !id || saved.current === JSON.stringify(latest.current)) return Promise.resolve(true);
    if (manual) setBlocked(false);
    const snapshot = structuredClone(latest.current), sent = JSON.stringify(snapshot), base = revision.current;
    setSaving(true); setError("");
    const operation = (async () => {
      try {
        const response = await put<ReviewSnapshot>(`${root}/snapshot`, { ...snapshot, base_revision: base });
        if (!mounted.current) return true;
        revision.current = response.revision; saved.current = sent;
        void client.invalidateQueries({ queryKey: ["library"] });
        void client.invalidateQueries({ queryKey: ["reviewed-papers"] });
        return true;
      } catch (e) {
        if (mounted.current) { setError(message(e)); setBlocked(true); }
        return false;
      } finally {
        inFlight.current = null;
        if (mounted.current) setSaving(false);
      }
    })();
    inFlight.current = operation;
    return operation;
  }, [writable, id, root, client]);
  useEffect(() => {
    if (!dirty || saving || blocked || !writable) return;
    const timer = window.setTimeout(() => { void save(); }, 700);
    return () => window.clearTimeout(timer);
  }, [dirty, digest, saving, blocked, writable, save]);
  useEffect(() => {
    if (!dirty && !draft && !saving) return;
    const leave = (event: Event) => { if (saving || !window.confirm("Discard unsaved review changes or the open note draft?")) event.preventDefault(); };
    const unload = (event: BeforeUnloadEvent) => event.preventDefault();
    window.addEventListener(NAVIGATION_REQUEST, leave); window.addEventListener("beforeunload", unload);
    return () => { window.removeEventListener(NAVIGATION_REQUEST, leave); window.removeEventListener("beforeunload", unload); };
  }, [dirty, draft, saving]);
  function change(next: ReviewContent) {
    if (!loaded || !writable) return;
    undo.current = [...undo.current.slice(-49), structuredClone(latest.current)]; redo.current = [];
    latest.current = next; setContent(next);
  }
  function restore(from: ReviewContent[], to: ReviewContent[]) {
    if (!from.length || !writable) return;
    to.push(structuredClone(latest.current));
    const next = from.pop()!; latest.current = next; setContent(next);
  }
  useEffect(() => {
    const keys = (event: KeyboardEvent) => {
      if (!(event.ctrlKey || event.metaKey)) return;
      if (event.key.toLowerCase() === "s") { event.preventDefault(); if (loaded) void save(true); return; }
      if ((event.target as HTMLElement)?.closest("input,textarea,select,[contenteditable=true]")) return;
      if (event.key.toLowerCase() === "z") {
        event.preventDefault();
        if (event.shiftKey) restore(redo.current, undo.current); else restore(undo.current, redo.current);
      }
    };
    window.addEventListener("keydown", keys);
    return () => window.removeEventListener("keydown", keys);
  });
  function addMark(mark: ReviewMark) {
    change({ ...latest.current, marks: [...latest.current.marks, mark] });
    setSelected(mark.id); setTab("marks");
  }
  function selectMark(id: string) {
    setSelected(id); setTab("marks");
    const mark = content.marks.find((m) => m.id === id);
    if (mark) R.current?.go(mark.page);
  }
  function saveNote() {
    if (!draft || !draft.text.trim() || !doc || !Number.isInteger(draft.page) || draft.page < 1 || draft.page > doc.numPages) return;
    const note = { id: draft.id ?? crypto.randomUUID(), page: draft.page,
      text: draft.id ? draft.text.trim() : `${draft.kind}: ${draft.text.trim()}` };
    change({ ...latest.current, notes: draft.id ? latest.current.notes.map((n) => n.id === draft.id ? note : n) : [...latest.current.notes, note] });
    setDraft(null);
  }
  async function exportNotes() {
    if (writable && !(await save(true))) return;
    try {
      const response = await fetch(`/api${root}/export`, { headers: authHeaders() });
      if (!response.ok) throw await responseError(response, `${root}/export`);
      downloadReview(`review-${id}.txt`, await response.text());
    } catch (e) { setError(message(e)); }
  }
  return <div className="paper-review h-full overflow-y-auto p-4 sm:p-6">
    <header className="mb-4">
      <p className="library-secondary">Paper review</p><h1 className="text-2xl break-words">{title}</h1>
      <p className="settings-muted text-sm">Read the text, cross-check figures in an independent pane, and keep page-linked review notes.</p>
    </header>
    <ReviewChooser follow={follow} />
    {!id ? <p className="library-empty">Choose a paper above, or open Review paper from your library.</p> : <>
      {!writable && <p className="settings-muted my-2 text-sm">Read-only library. Existing annotations and exports remain available; changes are disabled.</p>}
      <div className="review-toolbar">
        <button className="library-action" disabled={!writable || !undo.current.length} onClick={() => restore(undo.current, redo.current)}>↶ Undo</button>
        <button className="library-action" disabled={!writable || !redo.current.length} onClick={() => restore(redo.current, undo.current)}>↷ Redo</button>
        <button className="library-action" disabled={!loaded || saving || !!draft} title={draft ? "Save or cancel the open note draft before exporting" : undefined} onClick={() => void exportNotes()}>Export notes</button>
        <button className="library-action" disabled={!writable || !loaded || saving || !dirty} onClick={() => void save(true)}>Save review</button>
        <a className="library-action" href={`/research/paper/${encodeURIComponent(id)}/view`} onClick={(e) => follow(e, e.currentTarget.getAttribute("href")!)}>Single-page reader</a>
        <span className="library-count" role="status" aria-live="polite">{saving ? "Saving review…" : error ? "Save needs attention" : !loaded ? "Loading review…" : draft ? "Note draft — save the note to include it" : dirty ? "Unsaved changes" : `Saved${doc ? ` · ${doc.numPages} pages` : ""}`}</span>
      </div>
      {loadError && <div className="library-error" role="alert">Could not load saved review: {loadError} <button className="library-action" onClick={() => setAttempt((v) => v + 1)}>Retry review</button></div>}
      {error && <div className="library-error" role="alert">{error}
        <p>Your local edits have not been discarded.{blocked ? " Automatic saving is paused after a save failure." : ""}</p>
        <button className="library-action" onClick={() => downloadReview(`review-${id}-local-draft.json`, JSON.stringify({ paper_id: id, base_revision: revision.current, ...latest.current, note_draft: draft }, null, 2), "application/json")}>Export local draft</button>{" "}
        <button className="library-action" disabled={saving} onClick={() => {
          if (window.confirm("Reload the saved review and discard local changes? Export your local draft first if you want to keep it.")) {
            setDraft(null); setAttempt((v) => v + 1);
          }
        }}>Reload saved review</button>
      </div>}
      {pdfError && <div className="library-error" role="alert">Could not load review PDF: {pdfError} <button className="library-action" onClick={() => {
        if (!dirty && !draft) setAttempt((v) => v + 1);
        else setError("Save or export your current edits before reloading the PDF and saved review.");
      }}>Retry review PDF</button></div>}
      {!doc && !pdfError && <p className="library-empty" role="status">Loading review PDF…</p>}
      <div className="review-grid">
        {doc && <>
          <ReviewPdfPane ref={L} document={doc} side="L" title="Main text" marks={content.marks} tool={tool} color={color} selected={selected} writable={writable && loaded}
            onMark={addMark} onSelect={selectMark} onPage={(page) => setPages((p) => ({ ...p, L: page }))} onActive={() => setActive("L")} onMatch={() => R.current?.go(pages.L)} />
          <ReviewPdfPane ref={R} document={doc} side="R" title="Figures & cross-checks" marks={content.marks} tool={tool} color={color} selected={selected} writable={writable && loaded}
            onMark={addMark} onSelect={selectMark} onPage={(page) => setPages((p) => ({ ...p, R: page }))} onActive={() => setActive("R")} onMatch={() => R.current?.go(pages.L)} />
        </>}
        <aside className="review-notebook library-panel">
          <h2 className="library-heading">Tools <span className="library-count">drag on either page</span></h2>
          <div className="review-toolbar" role="group" aria-label="Review annotation tools">
            {([["read", "Select text"], ["figure", "Capture figure"], ["rectangle", "Rectangle"], ["ellipse", "Ellipse"], ["highlight", "Highlight"]] as const).map(([value, label]) =>
              <button key={value} className="library-action" aria-pressed={tool === value} disabled={value !== "read" && (!writable || !loaded || !doc)} onClick={() => setTool(value)}>{label}</button>)}
            {["#f4d75e", "#ff6b6b", "#4dabf7", "#51cf66"].map((c, i) => <button key={c} type="button" className="review-swatch" style={{ background: c }}
              aria-label={`Annotation color ${["yellow", "red", "blue", "green"][i]}`} aria-pressed={color === c} onClick={() => setColor(c)} />)}
            <button className="library-action" disabled={!writable || !selected} onClick={() => {
              change({ ...latest.current, marks: latest.current.marks.filter((m) => m.id !== selected) }); setSelected(null);
            }}>Erase selected</button>
          </div>
          <div className="review-tabs" role="tablist" aria-label="Review notebook">
            {(["notes", "marks", "metadata"] as const).map((value) => <button key={value} role="tab" aria-selected={tab === value} aria-controls={`review-${value}`}
              id={`review-tab-${value}`} tabIndex={tab === value ? 0 : -1} onClick={() => setTab(value)}
              onKeyDown={(e) => {
                if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
                e.preventDefault();
                const values = ["notes", "marks", "metadata"] as const;
                const next = values[(values.indexOf(value) + (e.key === "ArrowRight" ? 1 : 2)) % 3];
                setTab(next); document.getElementById(`review-tab-${next}`)?.focus();
              }}>{value === "notes" ? "Notebook" : value === "marks" ? "Marks" : "Metadata"}</button>)}
          </div>
          <div className="review-records" role="tabpanel" id={`review-${tab}`} aria-labelledby={`review-tab-${tab}`}>
            {tab === "notes" && <>
              <button className="library-action mb-3" disabled={!writable || !loaded || !doc || !!draft}
                onClick={() => setDraft({ page: pages[active], text: "", kind: "Observation" })}>+ Add note to current page ({pages[active]})</button>
              {draft && <form className="review-note-draft space-y-2" onSubmit={(e) => { e.preventDefault(); saveNote(); }}>
                <label>Review note · page <input className="library-field" aria-label="Review note page" type="number" min={1} max={doc?.numPages ?? 1} value={draft.page}
                  onChange={(e) => setDraft({ ...draft, page: Number(e.target.value) })} required /></label>
                {!draft.id && <label>Note kind<select className="library-field" aria-label="Review note kind" value={draft.kind} onChange={(e) => setDraft({ ...draft, kind: e.target.value })}>
                  {["Observation", "Question", "Major concern", "Minor concern", "Figure caption"].map((k) => <option key={k}>{k}</option>)}
                </select></label>}
                <textarea className="library-field" aria-label="Review note text" rows={4} value={draft.text} maxLength={16000} autoFocus required onChange={(e) => setDraft({ ...draft, text: e.target.value })}
                  onKeyDown={(e) => { if ((e.ctrlKey || e.metaKey) && e.key === "Enter") { e.preventDefault(); saveNote(); } }} />
                <button className="library-action" disabled={!writable || !draft.text.trim()}>Save note</button>{" "}
                <button className="library-action" type="button" onClick={() => { if (!draft.text || window.confirm("Discard this note draft?")) setDraft(null); }}>Cancel note</button>
              </form>}
              {content.notes.slice().sort((a, b) => a.page - b.page).map((n) => <article key={n.id} className="review-note-card">
                <button className="library-count" onClick={() => L.current?.go(n.page)}>Page {n.page}</button>
                <p>{n.text}</p>
                <button className="library-action" disabled={!writable || !!draft} onClick={() => setDraft({ ...n, kind: "Observation" })}>Edit note</button>{" "}
                <button className="library-action" disabled={!writable} onClick={() => change({ ...latest.current, notes: latest.current.notes.filter((v) => v.id !== n.id) })}>Delete note</button>
              </article>)}
              {!content.notes.length && loaded && <p className="library-empty">Add observations, questions, or review concerns.</p>}
            </>}
            {tab === "marks" && <>
              {content.marks.map((m) => <article className="review-mark-card" key={m.id} data-selected={selected === m.id}>
                <button className="library-count" onClick={() => selectMark(m.id)}>{m.note.startsWith("Figure caption:") ? "Figure" : m.type} · page {m.page}</button>
                {doc && m.note.startsWith("Figure caption:") && <ReviewFigure document={doc} mark={m} />}
                <label className="library-secondary">Annotation note or figure caption
                  <textarea className="library-field" aria-label={`Annotation note ${m.id}`} value={m.note} disabled={!writable} maxLength={16000}
                    onChange={(e) => change({ ...latest.current, marks: latest.current.marks.map((v) => v.id === m.id ? { ...v, note: e.target.value } : v) })} />
                </label>
                <button className="library-action" disabled={!writable} onClick={() => change({ ...latest.current, marks: latest.current.marks.filter((v) => v.id !== m.id) })}>Delete annotation</button>
              </article>)}
              {!content.marks.length && <p className="library-empty">Drag over a figure to capture it and add a caption, or annotate either page.</p>}
              {doc && <CoordinateMark writable={writable && loaded} page={pages[active]} pages={doc.numPages} color={color} add={addMark} />}
            </>}
            {tab === "metadata" && <div className="library-detail">{metadata.isPending ? <p>Loading metadata…</p> : metadata.isError ? <p role="alert">{metadata.error.message}</p> : <>
              <h3>{title}</h3><p>{metadata.data?.authors}</p><p>{metadata.data?.journal} {metadata.data?.year}</p>
              <p>{metadata.data?.doi}</p><p>{metadata.data?.abstract || "No abstract available."}</p>
            </>}</div>}
            <div hidden={tab !== "metadata"}>
              <PaperMetadataEditor key={id} id={id} writable={writable} />
            </div>
          </div>
        </aside>
      </div>
    </>}
  </div>;
}

function ReviewChooser({ follow }: { follow: FollowLink }) {
  const [search, setSearch] = useState(""), [query, setQuery] = useState(""), [chosen, setChosen] = useState("");
  const [browse, setBrowse] = useState(false);
  useEffect(() => { const timer = window.setTimeout(() => setQuery(search.trim()), 200); return () => window.clearTimeout(timer); }, [search]);
  const papers = useQuery({ queryKey: ["review-paper-search", query], queryFn: () => fetchLibrary({ q: query, page_size: 20 }) });
  const reviews = useQuery({ queryKey: ["reviewed-papers"], queryFn: () => api<{ paper_id: string; title: string; marks_count: number; notes_count: number }[]>("/rag/review/papers"), enabled: browse });
  return <div className="review-chooser library-panel">
    <div className="review-toolbar">
      <label className="library-secondary">Find paper<input className="library-field" aria-label="Find review paper" value={search} onChange={(e) => { setSearch(e.target.value); setChosen(""); }} placeholder="Search title, author, DOI…" /></label>
      <label className="library-secondary">Paper<select className="library-field" aria-label="Review paper choice" value={chosen} onChange={(e) => setChosen(e.target.value)}>
        <option value="">Choose a paper…</option>{papers.data?.papers.map((p) => <option value={p.paper_id} key={p.paper_id}>{p.title || p.paper_id}{p.year ? ` (${p.year})` : ""}</option>)}
      </select></label>
      {chosen && <a className="library-action" href={`/review?paper_id=${encodeURIComponent(chosen)}`} onClick={(e) => follow(e, e.currentTarget.getAttribute("href")!)}>Open</a>}
      <button className="library-action" aria-expanded={browse} onClick={() => setBrowse(!browse)}>Browse reviewed</button>
    </div>
    {papers.isError && <p className="library-error" role="alert">{papers.error.message}</p>}
    {browse && <div className="review-browse">{reviews.isPending ? <p>Loading reviewed papers…</p> : reviews.isError ? <p role="alert">{reviews.error.message}</p> :
      !reviews.data?.length ? <p className="library-empty">No reviewed papers yet.</p> : reviews.data.map((p) =>
        <a key={p.paper_id} className="library-action" href={`/review?paper_id=${encodeURIComponent(p.paper_id)}`} onClick={(e) => follow(e, e.currentTarget.getAttribute("href")!)}>
          {p.title} · {p.marks_count} marks · {p.notes_count} notes</a>)}</div>}
  </div>;
}

function CoordinateMark({ writable, page, pages, color, add }: { writable: boolean; page: number; pages: number; color: string; add: (m: ReviewMark) => void }) {
  const [area, setArea] = useState({ x: .1, y: .1, width: .3, height: .2 });
  const [kind, setKind] = useState<ReviewMark["type"]>("rectangle");
  const [error, setError] = useState("");
  return <details className="review-coordinate-form"><summary>Keyboard annotation coordinates</summary>
    <form className="space-y-2 mt-2" onSubmit={(e) => {
      e.preventDefault();
      if (Object.values(area).some((v) => !Number.isFinite(v) || v < 0 || v > 1) || area.width <= 0 || area.height <= 0 || area.x + area.width > 1 || area.y + area.height > 1) {
        setError("Choose a positive rectangle that fits inside the page."); return;
      }
      add({ id: crypto.randomUUID(), type: kind, page: Math.min(pages, page), rects: [area], color, note: "" }); setError("");
    }}>
      <p className="library-secondary">Adds a mark to the active pane’s page ({page}). Values are fractions of the page, measured from its bottom-left corner.</p>
      <fieldset disabled={!writable}>
        <label>Type<select className="library-field" value={kind} onChange={(e) => setKind(e.target.value as ReviewMark["type"])}>
          {["rectangle", "ellipse", "highlight", "note"].map((k) => <option key={k}>{k}</option>)}
        </select></label>
        {(["x", "y", "width", "height"] as const).map((k) => <label key={k}>{k}<input className="library-field" aria-label={`Annotation ${k}`} type="number" min="0" max="1" step=".01" required value={area[k]} onChange={(e) => setArea({ ...area, [k]: Number(e.target.value) })} /></label>)}
        <button className="library-action">Add coordinate annotation</button>
      </fieldset>
      {error && <p role="alert">{error}</p>}
    </form>
  </details>;
}
