// Original library.html + library.js: folders / selectable list / reference.
import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { api, del, fetchLibrary, post, put, type ReadyResponse } from "../api";
import type { LibraryPaper, LibraryReviewPreview, PaperDetail, ReviewSuggestion } from "../types";
import { doiHref, parseAuthors } from "../lib/format";
import type { FollowLink } from "./DashboardPage";
import "./library.css";
import PaperSummaries from "../components/PaperSummaries";
import PaperMetadataEditor from "../components/PaperMetadataEditor";
import { allowNavigation } from "../lib/navigationGuard";

const PAGE_SIZE = 30;
export default function LibraryPage({ follow }: { follow: FollowLink }) {
  const params = new URLSearchParams(window.location.search);
  const [draft, setDraft] = useState(params.get("q") ?? "");
  const [q, setQ] = useState(draft);
  const [folder, setFolder] = useState(params.get("folder") ?? "");
  const [page, setPage] = useState(1);
  const [paper, setPaper] = useState<LibraryPaper | null>(null);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [creating, setCreating] = useState(false);
  const [name, setName] = useState("");
  const [destination, setDestination] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [reviewOpen, setReviewOpen] = useState(false);
  const client = useQueryClient();
  const ready = useQuery({ queryKey: ["ready"], queryFn: () => api<ReadyResponse>("/ready") });
  const writable = ready.data?.allow_writes === true;
  useEffect(() => {
    const timer = setTimeout(() => { setQ(draft.trim()); setPage(1); }, 250);
    return () => clearTimeout(timer);
  }, [draft]);
  useEffect(() => { setSelected(new Set()); }, [q, folder, page]);
  const query = useQuery({
    queryKey: ["library", q, folder, page],
    queryFn: () => fetchLibrary({ q, folder, page, page_size: PAGE_SIZE }),
  });
  const data = query.data;
  const review = useQuery({
    queryKey: ["library", "review-preview"],
    queryFn: () => api<LibraryReviewPreview>("/rag/library/review-preview"),
    enabled: reviewOpen,
    retry: false,
  });
  const summary = useQuery({
    queryKey: ["paper", paper?.paper_id],
    queryFn: () => api<PaperDetail>(`/rag/paper?id=${encodeURIComponent(paper!.paper_id)}`),
    enabled: !!paper,
  });
  const folders = data?.folders ?? [];
  // Keep the selected reference current without discarding it on folder changes.
  const current = data?.papers.find((p) => p.paper_id === paper?.paper_id) ?? paper;
  async function mutate(work: () => Promise<unknown>) {
    if (!writable || busy) return;
    setBusy(true); setError("");
    try {
      await work();
      setSelected(new Set());
      await client.invalidateQueries({ queryKey: ["library"] });
    } catch (e) { setError(String(e instanceof Error ? e.message : e)); }
    finally { setBusy(false); }
  }
  async function move(ids: string[], value: string) {
    await put("/rag/library/membership", { paper_ids: ids, folder_id: value || null });
    setPaper((current) => current && ids.includes(current.paper_id) ? { ...current, folder_id: value || null } : current);
  }
  function pickFolder(id: string) { setFolder(id); setPage(1); setError(""); }
  return <div className="library-page h-full overflow-y-auto p-4 sm:p-6">
    <header className="mb-4 flex flex-wrap items-center justify-between gap-3">
      <div><h1 className="text-3xl">Library</h1><p className="settings-muted text-sm">Your papers, organized for reading and review</p></div>
      <div className="flex flex-wrap gap-2">
        <button className="library-action" type="button" onClick={() => setReviewOpen((open) => !open)} aria-expanded={reviewOpen}>
          {reviewOpen ? "Close review preview" : "Review folders, titles & metadata"}
        </button>
        <a className="library-action" href="/research/upload" onClick={(e) => follow(e, "/research/upload")}>+ Add papers</a>
      </div>
    </header>
    {!writable && <p className="settings-muted mb-3 text-xs" role="status">Read-only library. Folder changes and saved items require a writable library.</p>}
    {error && <p className="library-error" role="alert">{error}</p>}
    {reviewOpen && <section className="library-panel mb-4" aria-label="Metadata review preview">
      <h2 className="library-heading">Library review preview</h2>
      <div className="library-detail space-y-3 text-sm">
        {review.isPending && <p role="status">Building local preview…</p>}
        {review.isError && <p role="alert" className="library-error">{review.error.message}</p>}
        {review.data && <>
          <p className="settings-muted text-xs">{review.data.note}</p>
          <OrganizationPreview preview={review.data} />
          <div>
            <h3 className="font-medium">Duplicate candidates ({review.data.duplicates.length})</h3>
            {!review.data.duplicates.length ? <p className="library-secondary">No duplicate candidates found.</p> : <div className="mt-2 space-y-2">
              {review.data.duplicates.map((item, index) => <div key={index} className="rounded-lg border border-neutral-200 p-2 dark:border-neutral-800">
                <p className="text-xs font-medium">
                  {item.match === "doi" ? "DOI match" : "Title match"} · score {item.score}
                  {item.title_verified ? " · titles verified" : " · titles differ"}
                  {item.doi_verified ? " · DOI verified" : ""}{item.year_conflict ? " · year conflict" : ""}
                </p>
                {item.candidates.map((paper) => <p key={paper.paper_id} className="library-secondary text-xs">
                  {paper.paper_id} · {paper.title || "Untitled"} · {paper.year ?? "year unknown"} · {paper.doi || "no DOI"} · {paper.abstract_present ? "abstract present" : "no abstract"} · {paper.note_count} review note(s){paper.has_pdf ? " · PDF linked" : ""}
                </p>)}
                <p className="library-secondary text-xs">{item.recommendation}</p>
              </div>)}
            </div>}
          </div>
          <div>
            <h3 className="font-medium">Metadata enrichment suggestions ({review.data.enrichment.length})</h3>
            {!review.data.enrichment.length ? <p className="library-secondary">No local enrichment suggestions found.</p> : <div className="mt-2 space-y-2">
              {review.data.enrichment.map((item) => <div key={item.paper_id} className="rounded-lg border border-neutral-200 p-2 dark:border-neutral-800">
                <p className="text-xs font-medium">{item.paper_id} · {item.title || "Untitled"}</p>
                {item.suggestions.map((suggestion: ReviewSuggestion) => <p key={suggestion.field} className="library-secondary text-xs">
                  {suggestion.field}: {suggestion.current == null || suggestion.current === "" ? "blank" : String(suggestion.current)} → {suggestion.field === "abstract" ? `${String(suggestion.suggested).slice(0, 240)}${String(suggestion.suggested).length > 240 ? "…" : ""}` : String(suggestion.suggested)} (from {suggestion.source_paper_id}) · {suggestion.reason}
                  {suggestion.title_verified ? " · title verified" : ""}{suggestion.doi_verified ? " · DOI verified" : ""}
                </p>)}
              </div>)}
            </div>}
          </div>
          <p className="settings-muted text-xs">
            External lookups: {review.data.external_lookups ? "enabled" : "none"}. Records modified: {review.data.records_modified ? "yes" : "no"}.
            Apply any change separately after reviewing the source record and keeping distinct versions.
          </p>
        </>}
      </div>
    </section>}
    <div className="library-layout">
      <aside className="library-panel">
        <h2 className="library-heading">My library</h2>
        <div className="library-folders">
          <button className="library-action" disabled={!writable || busy} onClick={() => setCreating(true)}>+ New folder</button>
          {creating && <form className="mt-3 space-y-2" onSubmit={(e) => {
            e.preventDefault();
            void mutate(async () => {
              await post("/rag/library/folders", { name });
              setName(""); setCreating(false);
            });
          }}>
            <input className="library-field" aria-label="Folder name" placeholder="Folder name" value={name} onChange={(e) => setName(e.target.value)} maxLength={100} required autoFocus disabled={busy} />
            <button className="library-action" disabled={!writable || busy}>Create</button>{" "}
            <button type="button" className="library-action" disabled={busy} onClick={() => { setCreating(false); setName(""); }}>Cancel</button>
          </form>}
          <nav className="mt-4" aria-label="Library folders">
            {[{ id: "", name: "All papers", count: data?.total_all ?? 0 }, { id: "unfiled", name: "Unfiled", count: data?.unfiled ?? 0 }, ...folders].map((f) =>
              <button key={f.id} className="library-folder" aria-current={folder === f.id ? "true" : undefined} onClick={() => pickFolder(f.id)}>
                <span>{f.name}</span><span className="library-count">{f.count}</span>
              </button>)}
          </nav>
        </div>
      </aside>
      <section className="library-panel" aria-label="Papers">
        <h2 className="library-heading">{folder === "" ? "All papers" : folder === "unfiled" ? "Unfiled" : folders.find((f) => f.id === folder)?.name ?? "Folder"} <span className="library-count">({data?.total ?? 0})</span></h2>
        <div className="library-controls">
          <input className="library-field" type="search" aria-label="Search library" placeholder="Search title, author, DOI, or journal" value={draft} onChange={(e) => setDraft(e.target.value)} />
          <select className="library-field" aria-label="Move selected papers to folder" value={destination} onChange={(e) => setDestination(e.target.value)} disabled={!writable || busy}>
            <option value="">Move selected…</option><option value="unfiled">Unfiled</option>
            {folders.map((f) => <option key={f.id} value={f.id}>{f.name}</option>)}
          </select>
          <button className="library-action" disabled={!writable || busy || !selected.size || !destination}
            onClick={() => void mutate(() => move([...selected], destination === "unfiled" ? "" : destination))}>Move selected</button>
          {folders.some((f) => f.id === folder) && <button className="library-action" disabled={!writable || busy} onClick={() => {
            if (window.confirm("Delete this folder? Papers will remain in your library as Unfiled.")) void mutate(async () => {
              await del(`/rag/library/folders/${encodeURIComponent(folder)}`);
              setPaper((current) => current?.folder_id === folder ? { ...current, folder_id: null } : current);
              pickFolder("");
            });
          }}>Delete folder</button>}
        </div>
        {query.isPending ? <p className="library-empty" role="status">Loading library…</p> :
          query.isError ? <div className="library-error" role="alert">{query.error.message} <button className="library-action" onClick={() => void query.refetch()}>Retry</button></div> :
            !data?.papers.length ? <div className="library-empty">{q ? "No papers match your search." : data?.total_all ? "This folder is empty. Select papers in All papers and move them here." : <>Your library is empty. <a href="/research/upload" onClick={(e) => follow(e, "/research/upload")}>Add PDFs using Add papers</a>; they appear here once indexed.</>}</div> :
              <div className="min-w-0 flex-1 overflow-x-auto">
                <table className="library-table"><thead><tr>
                  <th><input type="checkbox" aria-label="Select papers on this page" disabled={!writable || busy}
                    checked={data.papers.length > 0 && data.papers.every((p) => selected.has(p.paper_id))}
                    ref={(e) => { if (e) e.indeterminate = selected.size > 0 && !data.papers.every((p) => selected.has(p.paper_id)); }}
                    onChange={(e) => setSelected(new Set(e.target.checked ? data.papers.map((p) => p.paper_id) : []))} /></th>
                  <th>Title / author</th><th>Year</th>
                </tr></thead><tbody>{data.papers.map((p) => <tr key={p.paper_id} className={paper?.paper_id === p.paper_id ? "selected" : ""}>
                  <td><input type="checkbox" aria-label={`Select ${p.title || p.paper_id}`} disabled={!writable || busy} checked={selected.has(p.paper_id)}
                    onChange={(e) => setSelected((old) => { const next = new Set(old); if (e.target.checked) next.add(p.paper_id); else next.delete(p.paper_id); return next; })} /></td>
                  <td><button className="library-title" aria-pressed={paper?.paper_id === p.paper_id} onClick={() => { if (p.paper_id === paper?.paper_id || allowNavigation()) setPaper(p); }}>{p.title || p.paper_id}</button>
                    <div className="library-secondary">{parseAuthors(p.authors) || "Author not available"}</div>
                    <div className="library-secondary">{p.journal}{p.note_count > 0 ? ` · ${p.note_count} review notes` : ""}</div></td>
                  <td>{p.year ?? "—"}</td>
                </tr>)}</tbody></table>
              </div>}
        <footer className="library-footer">
          <span>{data?.total ? `${(data.page - 1) * data.page_size + 1}–${Math.min(data.page * data.page_size, data.total)} of ${data.total}` : "0 papers"}</span>
          <div className="flex gap-2"><button className="library-action" disabled={page <= 1 || query.isFetching} onClick={() => setPage((n) => n - 1)}>Previous</button>
            <button className="library-action" disabled={!data || page * PAGE_SIZE >= data.total || query.isFetching} onClick={() => setPage((n) => n + 1)}>Next</button></div>
        </footer>
      </section>
      <aside className="library-panel">
        <h2 className="library-heading">Reference details</h2>
        {current ? <div className="library-detail">
          <h2>{current.title || current.paper_id}</h2><p>{parseAuthors(current.authors) || "Author not available"}</p>
          <div className="library-secondary">{current.journal} {current.year}</div>
          <div className="mt-4 flex flex-wrap gap-2">
            {current.has_pdf ? <a className="library-action" href={`/research/paper/${encodeURIComponent(current.paper_id)}/view`} onClick={(e) => follow(e, e.currentTarget.getAttribute("href")!)}>Read PDF</a> : <span className="library-secondary">No PDF linked</span>}
            <a className="library-action" href={`/review?paper_id=${encodeURIComponent(current.paper_id)}`} onClick={(e) => follow(e, e.currentTarget.getAttribute("href")!)}>Review paper</a>
          </div>
          {doiHref(current.doi) && <><h3>DOI</h3><a className="library-secondary" href={doiHref(current.doi)!} target="_blank" rel="noreferrer">{current.doi}</a></>}
          <label htmlFor="reference-folder">Folder</label>
          <select id="reference-folder" className="library-field" aria-label="Paper folder" value={current.folder_id ?? ""} disabled={!writable || busy}
            onChange={(e) => void mutate(() => move([current.paper_id], e.target.value))}>
            <option value="">Unfiled</option>{folders.map((f) => <option key={f.id} value={f.id}>{f.name}</option>)}
          </select>
          <h3>Summary</h3>
          {summary.isPending ? <p role="status">Loading summary…</p> : summary.isError ?
            <div role="alert"><p>{summary.error.message}</p><button className="library-action" onClick={() => void summary.refetch()}>Retry summary</button></div> :
            <p>{summary.data?.summary || "No summary generated yet."}</p>}
          {writable && summary.isSuccess && <PaperSummaries key={current.paper_id} id={current.paper_id}
            cached={!!summary.data.summary} writable={writable} />}
          <h3>Abstract</h3><p>{current.abstract || "No abstract available for this paper."}</p>
          <PaperMetadataEditor key={current.paper_id} id={current.paper_id} writable={writable} onSaved={(metadata) => setPaper((old) => old && ({
            ...old, title: metadata.title || old.title, authors: metadata.authors, year: metadata.year,
            doi: metadata.doi, journal: metadata.journal, abstract: metadata.abstract,
          }))} />
        </div> : <div className="library-empty">Select a paper to view its details.</div>}
      </aside>
    </div>
    <span className="sr-only" role="status">{busy ? "Saving library changes…" : `${selected.size} papers selected`}</span>
  </div>;
}

export function OrganizationPreview({ preview }: {
  preview: Pick<LibraryReviewPreview, "folder_suggestions" | "title_repairs">;
}) {
  const { folder_suggestions: folders, title_repairs: repairs } = preview;
  return <>
    <details>
      <summary className="cursor-pointer font-medium">Folder suggestions ({folders.length})</summary>
      <p className="library-secondary">Only unfiled papers whose titles match one existing folder are shown.</p>
      {folders.map(item => <div key={item.paper_id} className="mt-2 rounded-lg border p-2">
        <strong>{item.folder_name}</strong> · {item.title}
        <p className="library-secondary">{item.paper_id} · Title terms matched — {item.matched_terms.join(", ")}</p>
      </div>)}
    </details>
    <details>
      <summary className="cursor-pointer font-medium">Title repairs ({repairs.length})</summary>
      <p className="library-secondary">Check Braille symbols and replacement characters against the original PDF.</p>
      {repairs.map(item => <div key={item.paper_id} className="mt-2 rounded-lg border p-2">
        <p>{item.paper_id} · {item.current}</p>
        <strong>{item.suggested ? "Suggested title — " + item.suggested : "Manual review needed"}</strong>
        <p className="library-secondary">{item.reason} {item.source_paper_id && "Source paper " + item.source_paper_id}</p>
      </div>)}
    </details>
  </>;
}
