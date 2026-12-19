import { useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { api, put } from "../api";
import { NAVIGATION_REQUEST } from "../lib/navigationGuard";

const fields = ["title", "authors", "doi", "journal", "volume", "issue", "pages", "publisher", "url", "abstract"] as const;
type Field = typeof fields[number];
interface Metadata extends Record<Field, string | null> { paper_id: string; year: number | null; metadata_revision: number; chunk_count: number }
type Draft = Record<Field | "year", string>;
const labels: Record<Field, string> = { title: "Title", authors: "Authors (semicolon-separated)", doi: "DOI", journal: "Journal", volume: "Volume", issue: "Issue", pages: "Pages", publisher: "Publisher", url: "Paper URL", abstract: "Abstract" };
export default function PaperMetadataEditor({ id, writable, onSaved }: { id: string; writable: boolean; onSaved?: (metadata: Metadata) => void }) {
  const client = useQueryClient();
  const query = useQuery({ queryKey: ["paper-metadata", id], queryFn: () => api<Metadata>(`/rag/paper/${encodeURIComponent(id)}/metadata`) });
  const [draft, setDraft] = useState<Draft | null>(null);
  const [dirty, setDirty] = useState(false), [busy, setBusy] = useState(false), [confirmed, setConfirmed] = useState(false);
  const [error, setError] = useState(""), [notice, setNotice] = useState("");
  const revision = useRef(0);
  useEffect(() => {
    if (!query.data || dirty) return;
    const row = query.data;
    setDraft({ ...Object.fromEntries(fields.map((key) => [key, row[key] ?? ""])), year: row.year == null ? "" : String(row.year) } as Draft);
    revision.current = row.metadata_revision;
  }, [query.data, dirty]);
  useEffect(() => {
    if (!dirty && !busy) return;
    const leave = (event: Event) => { if (busy || !window.confirm("Discard unsaved paper metadata changes?")) event.preventDefault(); };
    const unload = (event: BeforeUnloadEvent) => event.preventDefault();
    window.addEventListener(NAVIGATION_REQUEST, leave); window.addEventListener("beforeunload", unload);
    return () => { window.removeEventListener(NAVIGATION_REQUEST, leave); window.removeEventListener("beforeunload", unload); };
  }, [dirty, busy]);
  const titleChanged = !!draft && !!query.data && draft.title.trim() !== query.data.title;
  const needsEmbeddingRefresh = titleChanged && (query.data?.chunk_count ?? 0) > 0;
  function change(key: keyof Draft, value: string) {
    setDraft((old) => old && { ...old, [key]: value }); setDirty(true); setNotice("");
    if (key === "title") setConfirmed(false);
  }
  return <details className="paper-metadata-editor mt-4" onToggle={(e) => { if (e.currentTarget.open) setNotice(""); }}>
    <summary className="cursor-pointer text-sm font-semibold">{writable ? "Edit paper metadata" : "Paper metadata (read-only)"}</summary>
    <p className="settings-muted my-2 text-xs">Correct the library record without modifying the original PDF or changing its stable paper/citation identifiers. Corrections survive future indexing.</p>
    {query.isPending && <p role="status">Loading editable metadata…</p>}
    {query.isError && <p role="alert">{query.error.message} <button className="library-action" onClick={() => void query.refetch()}>Retry metadata</button></p>}
    {draft && <form className="space-y-2" onSubmit={async (event) => {
      event.preventDefault(); setBusy(true); setError(""); setNotice("");
      try {
        const response = await put<{ paper: Metadata; embeddings_refreshed: number; message: string }>(`/rag/paper/${encodeURIComponent(id)}/metadata`, {
          ...draft, year: draft.year.trim() ? Number(draft.year) : null,
          base_revision: revision.current, refresh_title_embeddings: confirmed,
        });
        client.setQueryData(["paper-metadata", id], response.paper); setDirty(false); setConfirmed(false);
        await Promise.all([
          client.invalidateQueries({ queryKey: ["paper", id] }), client.invalidateQueries({ queryKey: ["library"] }),
          client.invalidateQueries({ queryKey: ["review-paper-search"] }), client.invalidateQueries({ queryKey: ["reviewed-papers"] }),
          client.invalidateQueries({ queryKey: ["knowledge-status"] }),
        ]);
        onSaved?.(response.paper);
        setNotice(`${response.message}${response.embeddings_refreshed ? ` Refreshed ${response.embeddings_refreshed} passage embeddings.` : ""}`);
      } catch (e) { setError(e instanceof Error ? e.message : String(e)); }
      finally { setBusy(false); }
    }}>
      <fieldset disabled={!writable || busy} className="space-y-2 disabled:opacity-70">
        {fields.map((key) => <label key={key} className="block text-xs">{labels[key]}
          {key === "abstract" ? <textarea className="library-field mt-1" aria-label={`Paper metadata ${key}`} rows={5} value={draft[key]} maxLength={64000} onChange={(e) => change(key, e.target.value)} />
            : <input className="library-field mt-1" aria-label={`Paper metadata ${key}`} type={key === "url" ? "url" : "text"} required={key === "title"} maxLength={key === "authors" ? 16000 : key === "url" ? 4096 : 2000} value={draft[key]} onChange={(e) => change(key, e.target.value)} />}
        </label>)}
        <label className="block text-xs">Year<input className="library-field mt-1" aria-label="Paper metadata year" type="number" min={1000} max={2100} step={1} value={draft.year} onChange={(e) => change("year", e.target.value)} /></label>
        {needsEmbeddingRefresh && <label className="flex gap-2 text-xs">
          <input type="checkbox" aria-label="Confirm title embedding refresh" checked={confirmed} onChange={(e) => setConfirmed(e.target.checked)} />
          Refresh this paper’s {query.data?.chunk_count} passage embeddings on the configured retrieval server. Title changes are saved only if the refresh succeeds; the selected cloud chat provider is not used.
        </label>}
        {busy && <p role="status" className="text-xs">{needsEmbeddingRefresh ? "Refreshing passage embeddings before saving metadata…" : "Saving metadata…"}</p>}
        <div className="flex flex-wrap gap-2">
          <button className="library-action" disabled={!dirty || (needsEmbeddingRefresh && !confirmed)}>Save paper metadata</button>
          <button className="library-action" type="button" disabled={!dirty} onClick={() => { setDirty(false); setConfirmed(false); setError(""); setNotice("Unsaved metadata changes discarded."); }}>Discard metadata changes</button>
        </div>
      </fieldset>
    </form>}
    {error && <div role="alert" className="library-error">{error} Your form has been kept; copy your edits before discarding or reloading.
      <button type="button" className="library-action" disabled={busy} onClick={async () => {
        if (!window.confirm("Reload the saved metadata and discard this form? Copy your local corrections first if needed.")) return;
        setBusy(true); setDirty(false); setConfirmed(false); setError("");
        try { await query.refetch(); } finally { setBusy(false); }
      }}>Reload saved metadata</button>
    </div>}
    {notice && <p role="status" className="library-secondary mt-2">{notice}</p>}
  </details>;
}
