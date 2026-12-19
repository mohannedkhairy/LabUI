// research_paper_view.html: native-local PDF.js, selectable text / figure clips.
import { useEffect, useRef, useState, type PointerEvent } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { getDocument, GlobalWorkerOptions, TextLayer, type PDFDocumentProxy, type RenderTask } from "pdfjs-dist";
import workerUrl from "pdfjs-dist/build/pdf.worker.min.mjs?url";
import "pdfjs-dist/web/pdf_viewer.css";
import { api, authHeaders, del, fileUrl, patch, post, type ReadyResponse } from "../api";
import type { PaperClip, PaperDetail } from "../types";
import type { FollowLink } from "./DashboardPage";
import "./library.css";
import "./reader.css";
import { NAVIGATION_REQUEST } from "../lib/navigationGuard";

GlobalWorkerOptions.workerSrc = workerUrl;
interface Draft { type: "figure" | "highlight"; text?: string; image_b64?: string; rect?: number[]; page: number }
interface Rect { x: number; y: number; w: number; h: number }
const message = (e: unknown) => e instanceof Error ? e.message : String(e);
export default function PaperReaderPage({ follow }: { follow: FollowLink }) {
  const match = window.location.pathname.match(/^\/research\/paper\/([^/]+)\/view$/);
  let id = "";
  try { id = decodeURIComponent(match?.[1] ?? ""); } catch { /* invalid URL gets a useful error */ }
  const initialPage = Math.max(1, Number.parseInt(new URLSearchParams(window.location.search).get("page") ?? "1") || 1);
  const [page, setPage] = useState(initialPage);
  const [scale, setScale] = useState(1.3);
  const [mode, setMode] = useState<"text" | "clip">("text");
  const [document, setDocument] = useState<PDFDocumentProxy | null>(null);
  const [loadError, setLoadError] = useState("");
  const [renderError, setRenderError] = useState("");
  const [rendered, setRendered] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const [pendingText, setPendingText] = useState("");
  const [draft, setDraft] = useState<Draft | null>(null);
  const [note, setNote] = useState("");
  const [manuscript, setManuscript] = useState("");
  const [rectangle, setRectangle] = useState<Rect | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [status, setStatus] = useState("");
  const canvas = useRef<HTMLCanvasElement>(null);
  const text = useRef<HTMLDivElement>(null);
  const origin = useRef<{ x: number; y: number } | null>(null);
  const mounted = useRef(true);
  const client = useQueryClient();
  const ready = useQuery({ queryKey: ["ready"], queryFn: () => api<ReadyResponse>("/ready") });
  const writable = ready.data?.allow_writes === true;
  const metadata = useQuery({ queryKey: ["paper", id], queryFn: () => api<PaperDetail>(`/rag/paper?id=${encodeURIComponent(id)}`), enabled: !!id });
  const clips = useQuery({ queryKey: ["clips", id], queryFn: () => api<PaperClip[]>(`/rag/clips?paper_id=${encodeURIComponent(id)}`), enabled: !!id });
  const manuscripts = useQuery({ queryKey: ["manuscripts"], queryFn: () => api<{ id: string; title: string }[]>("/manuscripts") });
  const title = metadata.data?.title || id || "Paper reader";

  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  useEffect(() => {
    if (!id) { setLoadError("Invalid paper reader URL."); return; }
    let active = true;
    setLoadError(""); setDocument(null); setRendered(false);
    const task = getDocument({
      url: `/api/rag/pdf?id=${encodeURIComponent(id)}`,
      httpHeaders: authHeaders(),
      cMapUrl: "/pdfjs/cmaps/", cMapPacked: true,
      standardFontDataUrl: "/pdfjs/standard_fonts/", wasmUrl: "/pdfjs/wasm/",
    });
    void task.promise.then((doc) => {
      if (active) { setDocument(doc); setPage((p) => Math.min(p, doc.numPages)); }
    }, (e: unknown) => { if (active) setLoadError(message(e)); });
    return () => { active = false; void task.destroy().catch(() => {}); };
  }, [id, attempt]);
  useEffect(() => {
    if (!document || !canvas.current || !text.current) return;
    let active = true, renderTask: RenderTask | undefined, layer: TextLayer | undefined;
    const target = canvas.current, container = text.current;
    setRendered(false); setRenderError(""); setPendingText(""); setRectangle(null);
    origin.current = null;
    // Each render owns its canvas, so a canceled page cannot draw into the next.
    const offscreen = window.document.createElement("canvas");
    void (async () => {
      try {
        const pdfPage = await document.getPage(page);
        if (!active) return;
        const viewport = pdfPage.getViewport({ scale });
        const ratio = Math.min(window.devicePixelRatio || 1, 2);
        offscreen.width = Math.floor(viewport.width * ratio);
        offscreen.height = Math.floor(viewport.height * ratio);
        renderTask = pdfPage.render({ canvas: offscreen, viewport, transform: ratio === 1 ? undefined : [ratio, 0, 0, ratio, 0, 0] });
        await renderTask.promise;
        if (!active) return;
        target.width = offscreen.width; target.height = offscreen.height;
        target.style.width = `${viewport.width}px`; target.style.height = `${viewport.height}px`;
        target.getContext("2d")!.drawImage(offscreen, 0, 0);
        container.replaceChildren();
        container.style.width = `${viewport.width}px`; container.style.height = `${viewport.height}px`;
        container.style.setProperty("--scale-factor", String(scale));
        container.style.setProperty("--total-scale-factor", String(scale));
        const content = await pdfPage.getTextContent();
        if (!active) return;
        layer = new TextLayer({ textContentSource: content, container, viewport });
        await layer.render();
        if (active) setRendered(true);
      } catch (e) { if (active) setRenderError(message(e)); }
    })();
    return () => { active = false; renderTask?.cancel(); layer?.cancel(); };
  }, [document, page, scale]);
  useEffect(() => {
    const changed = () => {
      const selection = window.getSelection();
      setPendingText(mode === "text" && rendered && selection && text.current?.contains(selection.anchorNode) &&
        text.current.contains(selection.focusNode) ? selection.toString().trim() : "");
    };
    window.document.addEventListener("selectionchange", changed);
    return () => window.document.removeEventListener("selectionchange", changed);
  }, [mode, rendered]);
  useEffect(() => {
    if (!draft && !busy) return;
    const unload = (e: BeforeUnloadEvent) => { e.preventDefault(); };
    const navigate = (e: Event) => {
      if (busy || !window.confirm("Discard this unsaved saved-item draft?")) e.preventDefault();
    };
    window.addEventListener("beforeunload", unload);
    window.addEventListener(NAVIGATION_REQUEST, navigate);
    return () => {
      window.removeEventListener("beforeunload", unload);
      window.removeEventListener(NAVIGATION_REQUEST, navigate);
    };
  }, [draft, busy]);
  function go(n: number) {
    if (!document || busy) return;
    if (draft && !window.confirm("Discard this unsaved saved-item draft?")) return;
    setDraft(null); setNote("");
    const next = Math.min(document.numPages, Math.max(1, n));
    setPage(next);
    const url = new URL(window.location.href); url.searchParams.set("page", String(next));
    window.history.replaceState(null, "", url);
  }
  function position(e: PointerEvent<HTMLDivElement>) {
    const r = e.currentTarget.getBoundingClientRect();
    return { x: Math.max(0, Math.min(r.width, e.clientX - r.left)), y: Math.max(0, Math.min(r.height, e.clientY - r.top)) };
  }
  function region(a: { x: number; y: number }, b: { x: number; y: number }): Rect {
    return { x: Math.min(a.x, b.x), y: Math.min(a.y, b.y), w: Math.abs(a.x - b.x), h: Math.abs(a.y - b.y) };
  }
  async function action(work: () => Promise<unknown>, success: string) {
    if (!writable || busy) return;
    setBusy(true); setError(""); setStatus("");
    try {
      await work();
      await client.invalidateQueries({ queryKey: ["clips", id] });
      if (mounted.current) setStatus(success);
    } catch (e) { if (mounted.current) setError(message(e)); }
    finally { if (mounted.current) setBusy(false); }
  }
  return <div className="paper-reader h-full overflow-y-auto p-4 sm:p-6">
    <header className="mb-4 flex flex-wrap items-center justify-between gap-3">
      <div className="min-w-0"><p className="library-secondary">Paper reader</p><h1 className="break-words text-2xl">{title}</h1></div>
      <a className="library-action" href="/library" onClick={(e) => follow(e, "/library")}>Back to library</a>
    </header>
    {!writable && <p className="settings-muted mb-2 text-xs">Read-only library. You can read existing saved items; saving, attaching and deletion are disabled.</p>}
    {metadata.isError && <p className="library-error" role="alert">{metadata.error.message}</p>}
    {error && <p className="library-error" role="alert">{error}</p>}
    <p className="text-xs" role="status">{busy ? "Saving…" : status}</p>
    <div className="reader-layout">
      <section className="library-panel" aria-label="PDF reader">
        <div className="reader-toolbar">
          <button className="library-action" aria-label="Previous PDF page" disabled={!document || page <= 1 || busy} onClick={() => go(page - 1)}>‹</button>
          <span className="library-count">Page {document ? page : "–"} / {document?.numPages ?? "–"}</span>
          <button className="library-action" aria-label="Next PDF page" disabled={!document || page >= document.numPages || busy} onClick={() => go(page + 1)}>›</button>
          <button className="library-action" aria-label="Zoom out" disabled={!document || scale <= .6 || busy || !!draft} onClick={() => setScale((v) => Math.max(.6, v - .15))}>−</button>
          <span className="library-count">{Math.round(scale / 1.3 * 100)}%</span>
          <button className="library-action" aria-label="Zoom in" disabled={!document || scale >= 3 || busy || !!draft} onClick={() => setScale((v) => Math.min(3, v + .15))}>+</button>
          <button className="library-action" aria-pressed={mode === "text"} disabled={!!draft} onClick={() => { setMode("text"); setPendingText(""); }}>Select text</button>
          <button className="library-action" aria-pressed={mode === "clip"} disabled={!writable || !!draft} onClick={() => { setMode("clip"); setPendingText(""); }}>Clip figure</button>
          <label className="library-secondary">Manuscript:
            <select className="library-field" aria-label="Clip manuscript" value={manuscript} disabled={!writable || busy} onChange={(e) => setManuscript(e.target.value)}>
              <option value="">— none —</option>{manuscripts.data?.map((m) => <option key={m.id} value={m.id}>{m.title || m.id}</option>)}
            </select>
          </label>
          <a className="library-action" href={`/review?paper_id=${encodeURIComponent(id)}`} onClick={(e) => follow(e, e.currentTarget.getAttribute("href")!)}>Review in split view</a>
          <a className="library-action" href={fileUrl(`/rag/pdf?id=${encodeURIComponent(id)}`)} target="_blank" rel="noreferrer">Raw PDF ↗</a>
        </div>
        {manuscripts.isError && <p className="library-error" role="alert">Manuscript list: {manuscripts.error.message}</p>}
        <div className="reader-viewer">
          {loadError ? <div className="library-empty" role="alert">Failed to load PDF: {loadError} <button className="library-action" onClick={() => setAttempt((v) => v + 1)}>Retry PDF</button></div> :
            !document ? <p className="library-empty" role="status">Loading PDF…</p> : <>
              {!rendered && <p className="library-secondary" role={renderError ? "alert" : "status"}>{renderError ? <>Failed to render page: {renderError} <button className="library-action" onClick={() => setAttempt((v) => v + 1)}>Retry PDF</button></> : "Rendering page…"}</p>}
              <div className="reader-page" style={{ visibility: rendered ? "visible" : "hidden" }}>
                <canvas ref={canvas} aria-label={`PDF page ${page}`} />
                <div ref={text} className="textLayer" style={{ pointerEvents: mode === "text" ? "auto" : "none" }} />
                {mode === "clip" && <div className="reader-clip-overlay" aria-label="Drag a box over a figure"
                  onPointerDown={(e) => {
                    if (!writable || !rendered || busy || draft || e.button !== 0) return;
                    origin.current = position(e); setRectangle(null); e.currentTarget.setPointerCapture(e.pointerId);
                  }} onPointerMove={(e) => { if (origin.current) setRectangle(region(origin.current, position(e))); }}
                  onPointerCancel={() => { origin.current = null; setRectangle(null); }}
                  onPointerUp={(e) => {
                    if (!origin.current || !canvas.current) return;
                    const rect = region(origin.current, position(e)); origin.current = null; setRectangle(null);
                    if (rect.w < 8 || rect.h < 8) return;
                    const source = canvas.current, out = window.document.createElement("canvas");
                    const ratio = source.width / source.getBoundingClientRect().width;
                    out.width = Math.max(1, Math.round(rect.w * ratio)); out.height = Math.max(1, Math.round(rect.h * ratio));
                    out.getContext("2d")!.drawImage(source, rect.x * ratio, rect.y * ratio, rect.w * ratio, rect.h * ratio, 0, 0, out.width, out.height);
                    setDraft({ type: "figure", page, rect: [rect.x, rect.y, rect.w, rect.h], image_b64: out.toDataURL("image/png") }); setNote("");
                  }}>
                  {rectangle && <div className="reader-selection" style={{ left: rectangle.x, top: rectangle.y, width: rectangle.w, height: rectangle.h }} />}
                </div>}
              </div>
            </>}
        </div>
        {pendingText && !draft && <div className="reader-toolbar"><button className="library-action" disabled={!writable || busy} onClick={() => {
          setDraft({ type: "highlight", text: pendingText, page }); setNote(""); window.getSelection()?.removeAllRanges();
        }}>Save highlight</button><span className="library-secondary">{pendingText.length} characters selected</span></div>}
      </section>
      <aside className="library-panel">
        <h2 className="library-heading">Saved items <span className="library-count">{clips.data?.length ?? 0}</span></h2>
        <p className="reader-help"><b>Select text</b> → highlight a passage. <b>Clip figure</b> → drag a box over a figure. Saved items stick to this paper.</p>
        {draft && <form className="reader-draft" onSubmit={(e) => {
          e.preventDefault();
          void action(async () => {
            const saved = await post<{ indexed: boolean }>("/rag/clips", { ...draft, paper_id: id, note, manuscript_id: manuscript });
            setDraft(null); setNote("");
            if (!saved.indexed) setError("Saved to this paper, but not added to search (embedding unavailable or no indexable text).");
          }, draft.type === "figure" ? "Figure saved" : "Highlight saved");
        }}>
          <h3 className="text-sm font-semibold">Save {draft.type} · p{draft.page}</h3>
          {draft.type === "figure" ? <img src={draft.image_b64} alt="Selected figure preview" /> : <blockquote>{draft.text}</blockquote>}
          <label className="block text-xs">Optional {draft.type === "figure" ? "caption" : "note"}
            <textarea className="library-field mt-2" aria-label="Saved item note" value={note} onChange={(e) => setNote(e.target.value)} maxLength={16000} disabled={busy} autoFocus />
          </label>
          <div className="mt-2 flex gap-2"><button className="library-action" disabled={!writable || busy}>Save item</button>
            <button type="button" className="library-action" disabled={busy} onClick={() => { setDraft(null); setNote(""); }}>Cancel item</button></div>
        </form>}
        <div className="reader-items">
          {clips.isPending ? <p role="status">Loading saved items…</p> : clips.isError ? <p role="alert">{clips.error.message} <button className="library-action" onClick={() => void clips.refetch()}>Retry saved items</button></p> :
            !clips.data?.length ? <p className="library-empty">No saved items yet.</p> : clips.data.map((clip) =>
              <article className="reader-item" key={clip.clip_id}>
                <div className="flex items-start justify-between gap-2">
                  <button className="library-count" onClick={() => go(clip.page)}>{clip.type} · p{clip.page}</button>
                  <button className="library-action" aria-label={`Delete ${clip.type} from page ${clip.page}`} disabled={!writable || busy} onClick={() => {
                    if (window.confirm("Delete this saved item?")) void action(() => del(`/rag/clips/${encodeURIComponent(clip.clip_id)}`), "Saved item deleted");
                  }}>×</button>
                </div>
                {clip.type === "figure" ? <img src={fileUrl(`/rag/clips/${encodeURIComponent(clip.clip_id)}/image`)} alt={clip.note || `Figure from page ${clip.page}`} loading="lazy" /> : <blockquote>{clip.text}</blockquote>}
                {clip.note && <p className="library-secondary italic">{clip.note}</p>}
                {clip.manuscript_id && <p className="library-secondary">📎 {manuscripts.data?.find((m) => m.id === clip.manuscript_id)?.title || clip.manuscript_id}</p>}
                <div className="mt-2 flex flex-wrap gap-2">
                  <button className="library-action" disabled={!writable || busy} onClick={() => void action(() => {
                    const label = `${clip.type === "figure" ? "Figure" : "Highlight"} from ${title} (p${clip.page})`;
                    const body = clip.type === "figure" ? `![${(clip.note || "figure").replace(/[\[\]]/g, "")}](/api/rag/clips/${clip.clip_id}/image)\n\n${clip.note || ""}` : `> ${clip.text.replace(/\n/g, "\n> ")}\n\n${clip.note || ""}`;
                    return post("/rag/notes", { title: label, content: `_From paper **${title}**, page ${clip.page}._\n\n${body}`, agent: "clip" });
                  }, "Saved to notes")}>To note</button>
                  <button className="library-action" disabled={!writable || busy || !manuscript} title={manuscript ? undefined : "Pick a manuscript in the toolbar first"}
                    onClick={() => void action(() => patch(`/rag/clips/${encodeURIComponent(clip.clip_id)}`, { manuscript_id: manuscript }), "Attached to manuscript")}>{clip.manuscript_id ? "Reattach" : "Attach"}</button>
                </div>
              </article>)}
        </div>
      </aside>
    </div>
  </div>;
}
