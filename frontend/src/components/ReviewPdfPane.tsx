import { forwardRef, useEffect, useImperativeHandle, useRef, useState } from "react";
import { TextLayer, type PDFDocumentProxy, type RenderTask } from "pdfjs-dist";
import type { ReviewMark, ReviewRect, ReviewTool } from "../lib/review";
import { reviewRect } from "../lib/review";

export interface ReviewPaneHandle { go: (page: number) => void }
interface PaneProps {
  document: PDFDocumentProxy; side: "L" | "R"; title: string; marks: ReviewMark[];
  tool: ReviewTool; color: string; selected: string | null; writable: boolean;
  onMark: (mark: ReviewMark) => void; onSelect: (id: string) => void;
  onPage: (page: number) => void; onActive: () => void; onMatch: () => void;
}
export const ReviewPdfPane = forwardRef<ReviewPaneHandle, PaneProps>(function ReviewPdfPane(props, ref) {
  const { document: doc, side } = props;
  const viewer = useRef<HTMLDivElement>(null);
  const [sizes, setSizes] = useState<{ width: number; height: number }[]>([]);
  const [scale, setScale] = useState(1);
  const [page, setPage] = useState(1);
  const currentPage = useRef(1);
  const [visible, setVisible] = useState<Set<number>>(new Set([1]));
  const [error, setError] = useState("");
  const pendingJump = useRef<number | null>(null);
  function go(n: number) {
    if (!Number.isFinite(n)) return;
    const next = Math.max(1, Math.min(doc.numPages, Math.round(n)));
    currentPage.current = next; setPage(next); props.onPage(next);
    setVisible((old) => new Set([...old, next]));
    const target = viewer.current?.querySelector<HTMLElement>(`[data-review-page="${next}"]`);
    if (target && viewer.current) viewer.current.scrollTop = target.offsetTop - 12;
  }
  useImperativeHandle(ref, () => ({ go }));
  useEffect(() => {
    let active = true;
    setSizes([]); setError("");
    void (async () => {
      const result = [];
      for (let n = 1; n <= doc.numPages; n++) {
        const p = await doc.getPage(n);
        if (!active) return;
        const v = p.getViewport({ scale: 1 });
        result.push({ width: v.width, height: v.height });
      }
      if (!active) return;
      setSizes(result);
      setScale(Math.max(.35, Math.min(1.3, ((viewer.current?.clientWidth ?? 500) - 28) / result[0].width)));
    })().catch((e: unknown) => { if (active) setError(e instanceof Error ? e.message : String(e)); });
    return () => { active = false; };
  }, [doc]);
  useEffect(() => {
    const root = viewer.current;
    if (!root || !sizes.length) return;
    const observer = new IntersectionObserver((entries) => {
      setVisible((old) => {
        const next = new Set(old);
        for (const entry of entries) {
          const n = Number((entry.target as HTMLElement).dataset.reviewPage);
          if (entry.isIntersecting) next.add(n); else next.delete(n);
        }
        return next;
      });
    }, { root, rootMargin: "500px 0px" });
    root.querySelectorAll("[data-review-page]").forEach((e) => observer.observe(e));
    return () => observer.disconnect();
  }, [sizes, scale]);
  useEffect(() => {
    if (pendingJump.current != null) { go(pendingJump.current); pendingJump.current = null; }
  }, [scale]);
  return <section className="review-pane library-panel" aria-label={props.title} onPointerDown={props.onActive} onFocus={props.onActive}>
    <div className="review-pane-head">
      <h2>{props.title}</h2>
      <button className="library-action" aria-label={`${side} previous page`} disabled={page <= 1} onClick={() => go(page - 1)}>‹</button>
      <label className="library-secondary">Go to <input className="library-field" aria-label={`${side} pane page`} type="number" min={1} max={doc.numPages}
        value={page} onChange={(e) => { if (e.target.value) go(Number(e.target.value)); }} /></label>
      <span className="library-count">/ {doc.numPages}</span>
      <button className="library-action" aria-label={`${side} next page`} disabled={page >= doc.numPages} onClick={() => go(page + 1)}>›</button>
      <button className="library-action" aria-label={`${side} zoom out`} disabled={scale <= .35} onClick={() => { pendingJump.current = page; setScale((s) => Math.max(.35, s - .15)); }}>−</button>
      <span className="library-count">{Math.round(scale * 100)}%</span>
      <button className="library-action" aria-label={`${side} zoom in`} disabled={scale >= 3} onClick={() => { pendingJump.current = page; setScale((s) => Math.min(3, s + .15)); }}>+</button>
      <button className="library-action" onClick={props.onMatch}>{side === "L" ? "Copy page to right" : "Match L"}</button>
    </div>
    <div ref={viewer} className="review-pane-viewer" data-side={side} tabIndex={0} aria-label={`${props.title} pages`}
      onScroll={() => {
        const root = viewer.current;
        if (!root) return;
        const line = root.scrollTop + root.clientHeight * .25;
        let nearest = 1;
        for (const child of root.querySelectorAll<HTMLElement>("[data-review-page]")) {
          if (child.offsetTop <= line) nearest = Number(child.dataset.reviewPage); else break;
        }
        if (nearest !== currentPage.current) { currentPage.current = nearest; setPage(nearest); props.onPage(nearest); }
      }}>
      {error && <p className="library-error" role="alert">Could not prepare PDF pages: {error}</p>}
      {!sizes.length && !error && <p role="status">Preparing pages…</p>}
      {sizes.map((size, index) => <div key={index} data-review-page={index + 1} className="review-pdf-page"
        style={{ width: size.width * scale, height: size.height * scale }} aria-label={`${side} PDF page ${index + 1}`}>
        {visible.has(index + 1) && <ReviewPage {...props} page={index + 1} scale={scale} />}
      </div>)}
    </div>
  </section>;
});

function ReviewPage(props: PaneProps & { page: number; scale: number }) {
  const { document: doc, page, scale, tool } = props;
  const canvas = useRef<HTMLCanvasElement>(null), text = useRef<HTMLDivElement>(null);
  const drag = useRef<{ x: number; y: number } | null>(null);
  const [box, setBox] = useState<ReviewRect | null>(null);
  const [ready, setReady] = useState(false), [error, setError] = useState("");
  useEffect(() => {
    let active = true, task: RenderTask | undefined, layer: TextLayer | undefined;
    setReady(false); setError("");
    void (async () => {
      const pdfPage = await doc.getPage(page);
      if (!active) return;
      const viewport = pdfPage.getViewport({ scale }), ratio = Math.min(window.devicePixelRatio || 1, 2);
      const offscreen = document.createElement("canvas");
      offscreen.width = Math.max(1, Math.floor(viewport.width * ratio)); offscreen.height = Math.max(1, Math.floor(viewport.height * ratio));
      task = pdfPage.render({ canvas: offscreen, viewport, transform: ratio === 1 ? undefined : [ratio, 0, 0, ratio, 0, 0] });
      await task.promise;
      if (!active || !canvas.current || !text.current) return;
      const target = canvas.current;
      target.width = offscreen.width; target.height = offscreen.height;
      target.style.width = `${viewport.width}px`; target.style.height = `${viewport.height}px`;
      target.getContext("2d")!.drawImage(offscreen, 0, 0);
      const content = await pdfPage.getTextContent();
      if (!active || !text.current) return;
      text.current.replaceChildren();
      text.current.style.setProperty("--scale-factor", String(scale));
      text.current.style.setProperty("--total-scale-factor", String(scale));
      layer = new TextLayer({ textContentSource: content, viewport, container: text.current });
      await layer.render();
      if (active) setReady(true);
    })().catch((e: unknown) => { if (active) setError(e instanceof Error ? e.message : String(e)); });
    return () => { active = false; task?.cancel(); layer?.cancel(); };
  }, [doc, page, scale]);
  const rect = (r: ReviewRect) => ({ x: r.x * 100, y: (1 - r.y - r.height) * 100, width: r.width * 100, height: r.height * 100 });
  return <>
    {!ready && <p className="review-render-status" role={error ? "alert" : "status"}>{error ? `Page rendering failed: ${error}` : `Rendering page ${page}…`}</p>}
    <div className="review-rendered-page" style={{ visibility: ready ? "visible" : "hidden" }}>
      <canvas ref={canvas} aria-label={`${props.side} rendered page ${page}`} />
      <div ref={text} className="textLayer" style={{ pointerEvents: tool === "read" ? "auto" : "none" }} />
      <svg className="review-mark-layer" viewBox="0 0 100 100" preserveAspectRatio="none">
        {props.marks.filter((m) => m.page === page).flatMap((m) => m.rects.map((r, i) => {
          const coords = rect(r), selected = props.selected === m.id;
          const attributes = { fill: m.type === "highlight" ? `${m.color}66` : "transparent", stroke: m.color,
            strokeWidth: selected ? 3 : 1.5, vectorEffect: "non-scaling-stroke",
            role: "button", tabIndex: tool === "read" ? 0 : -1, "aria-label": `${m.type} page ${m.page}: ${m.note || "annotation"}`,
            onClick: () => props.onSelect(m.id), onKeyDown: (e: React.KeyboardEvent<SVGElement>) => {
              if (e.key === "Enter" || e.key === " ") { e.preventDefault(); props.onSelect(m.id); }
            }, style: { pointerEvents: tool === "read" ? "auto" as const : "none" as const } };
          return m.type === "ellipse" ? <ellipse key={`${m.id}-${i}`} {...attributes} cx={coords.x + coords.width / 2} cy={coords.y + coords.height / 2} rx={coords.width / 2} ry={coords.height / 2} />
            : <rect key={`${m.id}-${i}`} {...attributes} {...coords} />;
        }))}
        {box && <rect {...rect(box)} fill="transparent" stroke={props.color} strokeWidth=".5" strokeDasharray="1 1" />}
      </svg>
      {tool !== "read" && props.writable && <div className="review-draw-layer" aria-label={`${props.side} draw annotation page ${page}`}
        onPointerDown={(event) => {
          if (!ready || event.button !== 0) return;
          const r = event.currentTarget.getBoundingClientRect();
          drag.current = { x: (event.clientX - r.left) / r.width, y: (event.clientY - r.top) / r.height };
          event.currentTarget.setPointerCapture(event.pointerId); setBox(null);
        }}
        onPointerMove={(event) => {
          if (!drag.current) return;
          const r = event.currentTarget.getBoundingClientRect();
          setBox(reviewRect(drag.current, { x: (event.clientX - r.left) / r.width, y: (event.clientY - r.top) / r.height }));
        }}
        onPointerCancel={() => { drag.current = null; setBox(null); }}
        onPointerUp={(event) => {
          if (!drag.current) return;
          const r = event.currentTarget.getBoundingClientRect();
          const area = reviewRect(drag.current, { x: (event.clientX - r.left) / r.width, y: (event.clientY - r.top) / r.height });
          drag.current = null; setBox(null);
          if (area.width < .01 || area.height < .01) return;
          props.onMark({ id: crypto.randomUUID(), type: tool === "figure" ? "rectangle" : tool, page, rects: [area],
            color: props.color, note: tool === "figure" ? "Figure caption: " : "" });
        }} />}
    </div>
  </>;
}

export function ReviewFigure({ document: doc, mark }: { document: PDFDocumentProxy; mark: ReviewMark }) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [error, setError] = useState(false);
  const rect = mark.rects[0], key = JSON.stringify(rect);
  useEffect(() => {
    let active = true, task: RenderTask | undefined;
    setError(false);
    void (async () => {
      if (!rect) return;
      const page = await doc.getPage(mark.page);
      if (!active) return;
      const viewport = page.getViewport({ scale: 1 }), source = document.createElement("canvas");
      source.width = Math.ceil(viewport.width); source.height = Math.ceil(viewport.height);
      task = page.render({ canvas: source, viewport }); await task.promise;
      const target = canvas.current;
      if (!active || !target) return;
      target.width = Math.max(1, Math.round(rect.width * viewport.width)); target.height = Math.max(1, Math.round(rect.height * viewport.height));
      target.getContext("2d")!.drawImage(source, rect.x * viewport.width, (1 - rect.y - rect.height) * viewport.height,
        rect.width * viewport.width, rect.height * viewport.height, 0, 0, target.width, target.height);
    })().catch(() => { if (active) setError(true); });
    return () => { active = false; task?.cancel(); };
  }, [doc, mark.page, key]);
  return error ? <p className="library-secondary">Preview unavailable; open the marked page.</p> : <canvas className="review-figure-preview" ref={canvas} aria-label="Captured figure preview" />;
}
