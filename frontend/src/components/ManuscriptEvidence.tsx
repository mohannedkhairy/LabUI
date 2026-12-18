import { useEffect, useState, type ReactNode } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, del, fetchLibrary, post, searchPapers } from "../api";
import { pagesLabel, parseAuthors, truncate } from "../lib/format";
import { useDraftGuard } from "../lib/navigationGuard";
import { paperReaderHref } from "../lib/paperLinks";
import type { Manuscript, SearchResult } from "../types";

const types = ["cites", "supports", "contrasts", "background", "extends", "related"] as const;
type Relationship = typeof types[number];
type Link = {
  id: number; rag_paper_id: string; link_type: Relationship; note: string; revision: string;
  title: string; authors: string; year: number | null; available: boolean; has_pdf: boolean;
};
type Change = { kind: "link"; paper: string; relationship: Relationship }
  | { kind: "remove"; link: Link } | { kind: "note"; link: Link; text: string };
type Reference = Pick<SearchResult, "paper_id" | "title" | "authors" | "year">;
type Match = Reference & { has_pdf?: boolean; passages: SearchResult[] };
type Props = {
  manuscript?: Pick<Manuscript, "id" | "title" | "principal_claim" | "abstract">;
  writable: boolean;
  link: (url: string, label: string, style?: string) => ReactNode;
  wide?: boolean;
  onEditing?: (editing: boolean) => void;
};

export function manuscriptQuery(claim: string, abstract: string) {
  return Array.from(claim.trim() || abstract.trim()).slice(0, 500).join("");
}

// A relationship belongs to a paper. Keep passage order and provenance even
// when several of the highest-ranked matches belong to the same paper.
export function groupPassages(results: SearchResult[]) {
  const papers = new Map<string, Match>();
  for (const row of results) {
    const existing = papers.get(row.paper_id);
    if (existing) existing.passages.push(row);
    else papers.set(row.paper_id, { ...row, passages: [row] });
  }
  return [...papers.values()];
}

const pageSize = 12;
async function findPapers({ query, metadata, page = 1 }: { query: string; metadata: boolean; page?: number }) {
  if (metadata) {
    const data = await fetchLibrary({ q: query, page, page_size: pageSize });
    return { matches: data.papers.map(p => ({ ...p, passages: [] })), total: data.total };
  }
  const { results } = await searchPapers({ query, top_k: pageSize });
  const matches = groupPassages(results);
  return { matches, total: matches.length };
}

function Byline({ authors, year }: Pick<Reference, "authors" | "year">) {
  return <p className="settings-muted line-clamp-2 text-xs">{[parseAuthors(authors), year].filter(Boolean).join(" · ")}</p>;
}

function Result({ paper, saved, blocked, add, link }: {
  paper: Match; saved: Link[]; blocked: boolean; add?: (relationship: Relationship) => void; link: Props["link"];
}) {
  const [relationship, choose] = useState<Relationship>("related");
  const linked = saved.some(l => l.link_type === relationship);
  const title = paper.title || paper.paper_id;
  return <article className="space-y-2 border-t border-[var(--line)] py-3 [overflow-wrap:anywhere]">
    <div><h3 className="font-medium">{title}</h3><Byline {...paper} /></div>
    <div className="settings-muted flex flex-wrap justify-between gap-2 text-xs">
      <span className="font-mono">{paper.paper_id}</span>
      {paper.has_pdf && link(paperReaderHref(paper.paper_id), "Read PDF")}
    </div>
    {paper.passages.map(p => <div key={p.chunk_id} className="text-xs leading-relaxed">
      <p>{truncate(p.text || "", 220)}</p>
      <div className="settings-muted mt-1 flex flex-wrap justify-between gap-2">
        <span>{[p.section_name, pagesLabel(p.page_start, p.page_end)].filter(Boolean).join(" · ")}</span>
        {link(paperReaderHref(p.paper_id, p.page_start), "Read passage")}
      </div>
    </div>)}
    {add && <div className="flex flex-wrap items-center gap-2">
      <select className="settings-field !w-auto !py-1.5 text-xs" aria-label={"Relationship for " + title}
        value={relationship} onChange={e => choose(e.target.value as Relationship)}>
        {types.map(t => <option key={t} value={t}>{t}{saved.some(l => l.link_type === t) ? " ✓" : ""}</option>)}
      </select>
      <button type="button" className="home-toolbar home-signal" disabled={blocked || linked}
        onClick={() => add(relationship)}>{linked ? "Linked" : "Link paper"}</button>
    </div>}
  </article>;
}

export function ManuscriptEvidence({ manuscript, writable, link, wide, onEditing }: Props) {
  const id = manuscript?.id;
  const client = useQueryClient();
  const key = ["paper-links", id];
  const links = useQuery({
    queryKey: key, enabled: !!id, retry: false,
    queryFn: ({ signal }) => api<{ links: Link[]; total: number }>("/rag/links/" + encodeURIComponent(id!), signal),
  });
  const [draft, setDraft] = useState<{ link: Link; text: string } | null>(null);
  const change = useMutation({
    mutationFn: async (action: Change) => {
      if (!id || !writable) throw new Error("Select a writable manuscript.");
      if (action.kind === "remove") {
        const params = new URLSearchParams({ ms_id: id, base_revision: action.link.revision });
        await del("/rag/links/" + action.link.id + "?" + params);
        return "Link removed. The paper is still in your library.";
      }
      const fields = action.kind === "note"
        ? { paper_id: action.link.rag_paper_id, link_type: action.link.link_type, note: action.text, base_revision: action.link.revision }
        : { paper_id: action.paper, link_type: action.relationship };
      await post("/rag/links", { ms_id: id, ...fields });
      return action.kind === "note" ? "Note saved." : "Paper linked as " + action.relationship + ".";
    },
    onSuccess: async () => {
      setDraft(null);
      await client.invalidateQueries({ queryKey: key });
    },
  });
  const dirty = !!draft && draft.text !== draft.link.note;
  useDraftGuard(dirty, change.isPending, "Discard the unsaved paper note?");
  useEffect(() => { onEditing?.(dirty || change.isPending); }, [dirty, change.isPending, onEditing]);
  const [text, setText] = useState("");
  const [metadata, setMetadata] = useState(false);
  const search = useMutation({ mutationFn: findPapers, gcTime: 0 });
  const suggested = manuscript && manuscriptQuery(
    wide ? [manuscript.title, manuscript.principal_claim].filter(Boolean).join(" ") : manuscript.principal_claim,
    manuscript.abstract,
  );
  const page = search.variables?.page ?? 1;
  const saved = links.data?.links ?? [];
  const blocked = change.isPending || !!draft || !links.isSuccess;
  const notice = change.isError ? <p role="alert" className="text-sm text-[var(--danger)]">{change.error.message}</p>
    : <p role="status" className="settings-muted text-xs">{change.isPending ? "Saving…" : change.data}</p>;

  const finder = <section aria-label="Find papers" className="home-tile min-w-0 space-y-3 self-start text-sm">
    <div className="flex flex-wrap items-center justify-between gap-2">
      <h2 className="text-xl">Find papers</h2>
      {manuscript && <button type="button" className="home-toolbar" disabled={!suggested || search.isPending}
        onClick={() => {
          if (!suggested) return;
          setText(suggested); setMetadata(false); search.mutate({ query: suggested, metadata: false });
        }}>{wide ? "Find related papers" : manuscript.principal_claim.trim() ? "Search from claim" : "Search from abstract"}</button>}
    </div>
    <form className="space-y-2" onSubmit={event => {
      event.preventDefault();
      if (text.trim() && !search.isPending) search.mutate({ query: text.trim(), metadata });
    }}>
      <div className="flex gap-2">
        <input type="search" className="settings-field min-w-0" aria-label="Search indexed papers"
          value={text} placeholder={metadata ? "Title, author, DOI, year…" : "Search indexed papers…"}
          onChange={e => setText(e.target.value)} />
        <button className="settings-button home-signal" disabled={!text.trim() || search.isPending}>Search</button>
      </div>
      <label className="settings-muted flex items-center gap-2 text-xs">
        <input type="checkbox" checked={metadata} disabled={search.isPending}
          onChange={e => { setMetadata(e.target.checked); search.reset(); }} />
        Search metadata only (offline)
      </label>
    </form>
    {search.isPending && <p role="status">Searching…</p>}
    {search.isError && <div role="alert" className="space-y-2 [overflow-wrap:anywhere]">
      <p>{search.error.message}</p>
      {!metadata && <p>Use metadata search to find papers without a model server.</p>}
    </div>}
    {search.isSuccess && <>
      <p role="status" className="settings-muted text-xs [overflow-wrap:anywhere]">
        {search.data.total ? search.data.total + (search.data.total === 1 ? " paper" : " papers") : "No matches"} for “{truncate(search.variables.query, 80)}”
      </p>
      {metadata && (page > 1 || search.data.total > pageSize) && <div className="flex items-center justify-between gap-2 text-xs">
        <button className="home-toolbar" type="button" disabled={page <= 1}
          onClick={() => search.mutate({ ...search.variables, page: page - 1 })}>Previous</button>
        <span>Page {page} of {Math.ceil(search.data.total / pageSize)}</span>
        <button className="home-toolbar" type="button" disabled={page * pageSize >= search.data.total}
          onClick={() => search.mutate({ ...search.variables, page: page + 1 })}>Next</button>
      </div>}
      <div className="max-h-[55vh] overflow-y-auto pr-1">
        {search.data.matches.map(p => <Result key={p.paper_id} paper={p} link={link} blocked={blocked}
          saved={saved.filter(l => l.rag_paper_id === p.paper_id)}
          add={id && writable ? relationship => change.mutate({ kind: "link", paper: p.paper_id, relationship }) : undefined} />)}
      </div>
    </>}
  </section>;

  const linked = id && <section className="home-tile min-w-0 space-y-3 self-start text-sm" aria-label="Linked papers">
    <div className="flex flex-wrap items-center justify-between gap-2">
      <h2 className="text-xl">Linked papers{links.data && " · " + links.data.total}</h2>
      <button type="button" className="home-toolbar" disabled={links.isFetching || change.isPending}
        onClick={() => { change.reset(); void links.refetch(); }}>Reload links</button>
    </div>
    {links.isLoading && <p role="status">Loading links…</p>}
    {links.error && <p role="alert">{links.error.message}</p>}
    {links.isSuccess && !saved.length && <p className="settings-muted">No papers linked yet.</p>}
    {writable && <p className="settings-muted text-xs">Links and notes save separately from manuscript edits.</p>}
    {notice}
    {draft && <form className="space-y-2" onSubmit={e => {
      e.preventDefault();
      if (!change.isPending) change.mutate({ kind: "note", ...draft });
    }}>
      <label className="block [overflow-wrap:anywhere]">Note for {draft.link.title} · {draft.link.link_type}
        <textarea className="settings-field mt-2" rows={3} autoFocus value={draft.text} disabled={change.isPending}
          onChange={e => setDraft({ ...draft, text: e.target.value })} /></label>
      <div className="flex flex-wrap gap-2">
        <button className="home-toolbar home-signal" disabled={change.isPending || draft.text === draft.link.note}>Save note</button>
        <button className="home-toolbar" type="button" disabled={change.isPending}
          onClick={() => { setDraft(null); change.reset(); }}>Cancel</button>
      </div>
    </form>}
    <div className="max-h-[50vh] overflow-y-auto pr-1">
      {saved.map(l => <article key={l.id} className="space-y-1.5 border-t border-[var(--line)] py-3 [overflow-wrap:anywhere]">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <span className="home-chip" data-tone="data">{l.link_type}</span>
          {l.has_pdf && link(paperReaderHref(l.rag_paper_id), "Read PDF", "text-xs underline")}
        </div>
        <h3 className="font-medium">{l.title}</h3>
        <Byline {...l} />
        <p className="settings-muted font-mono text-xs">{l.rag_paper_id}</p>
        {!l.available && <p className="text-xs">Unavailable in the current index.</p>}
        {l.note && <p className="whitespace-pre-wrap border-l-2 border-[var(--line)] pl-2">{l.note}</p>}
        {writable && <div className="flex flex-wrap gap-3 pt-1 text-xs">
          {l.available && <button type="button" className="underline disabled:opacity-50" disabled={blocked}
            onClick={() => { change.reset(); setDraft({ link: l, text: l.note }); }}>{l.note ? "Edit note" : "Add note"}</button>}
          <button className="underline disabled:opacity-50" type="button" disabled={blocked} onClick={() => {
            if (window.confirm("Remove the “" + l.link_type + "” link to “" + l.title + "” and its note? The paper stays in your library."))
              change.mutate({ kind: "remove", link: l });
          }}>Remove link</button>
        </div>}
      </article>)}
    </div>
  </section>;

  return wide ? <div className="grid gap-5 lg:grid-cols-2">{finder}{linked}</div>
    : <>{linked}{finder}</>;
}
