export interface ReviewRect { x: number; y: number; width: number; height: number }
export interface ReviewMark {
  id: string; type: "highlight" | "note" | "rectangle" | "ellipse";
  page: number; rects: ReviewRect[]; color: string; note: string;
  created_at?: string; updated_at?: string;
}
export interface ReviewNote { id: string; page: number; text: string; created_at?: string; updated_at?: string }
export interface ReviewContent { marks: ReviewMark[]; notes: ReviewNote[] }
export interface ReviewSnapshot extends ReviewContent {
  paper_id: string; title: string; revision: number; opened_at: string | null; updated_at: string | null;
}
export type ReviewTool = "read" | "figure" | ReviewMark["type"];
export function reviewContent(value: ReviewContent): ReviewContent {
  return {
    marks: value.marks.map(({ id, type, page, rects, color, note }) => ({ id, type, page, rects, color, note })),
    notes: value.notes.map(({ id, page, text }) => ({ id, page, text })),
  };
}
export function reviewRect(a: { x: number; y: number }, b: { x: number; y: number }): ReviewRect {
  const clamp = (x: number) => Math.min(1, Math.max(0, x));
  const x = Math.min(clamp(a.x), clamp(b.x)), top = Math.min(clamp(a.y), clamp(b.y));
  const width = Math.abs(clamp(b.x) - clamp(a.x)), height = Math.abs(clamp(b.y) - clamp(a.y));
  return { x, y: 1 - top - height, width, height };
}
export function localReviewExport(title: string, paper: string, value: ReviewContent) {
  return [`# Review: ${title}`, `Paper ID: ${paper}`, "",
    "── Notes ──", ...value.notes.map((n) => `[p${n.page}] ${n.text}\n`),
    "── Marks ──", ...value.marks.map((m) => `[${m.type}] p${m.page} ${m.note}\n`)].join("\n");
}
export function downloadReview(name: string, text: string, type = "text/plain;charset=utf-8") {
  const url = URL.createObjectURL(new Blob([text], { type }));
  const link = document.createElement("a");
  link.href = url; link.download = name; link.click();
  window.setTimeout(() => URL.revokeObjectURL(url), 1000);
}
