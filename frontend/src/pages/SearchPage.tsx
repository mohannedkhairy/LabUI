// M1 Search: hybrid retrieval over the library (POST /api/rag/search).
// Query input + top_k select; result cards with citation key, metadata,
// section/pages, expandable full chunk text, and DOI link.
import { useState, type FormEvent } from "react";
import { useQuery } from "@tanstack/react-query";
import { searchPapers } from "../api";
import type { SearchResult } from "../types";
import { dash, doiHref, pagesLabel, parseAuthors } from "../lib/format";
import { Badge, EmptyNote, ErrorNote, Spinner } from "../components/ui";
import type { FollowLink } from "./DashboardPage";
import { paperReaderHref } from "../lib/paperLinks";

const TOP_K_OPTIONS = [8, 20, 40];

export default function SearchPage({ follow }: { follow: FollowLink }) {
  const [draft, setDraft] = useState("");
  const [submitted, setSubmitted] = useState("");
  const [topK, setTopK] = useState(20);

  const query = useQuery({
    queryKey: ["rag-search", submitted, topK],
    queryFn: () => searchPapers({ query: submitted, top_k: topK }),
    enabled: submitted.length > 0,
  });

  const onSubmit = (e: FormEvent) => {
    e.preventDefault();
    setSubmitted(draft.trim());
  };

  return (
    <div className="h-full overflow-y-auto p-8">
      <div className="mx-auto max-w-4xl">
        <h2 className="text-2xl font-semibold">Search</h2>
        <p className="mt-1 text-sm text-neutral-500">
          Hybrid retrieval across your indexed papers — full-text, semantic,
          and reranked.
        </p>

        <form onSubmit={onSubmit} className="mt-4 flex gap-2">
          <input
            type="search"
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            placeholder="Search your library… e.g. nanobubble stability in high salinity brine"
            className="w-full rounded-xl border border-neutral-300 bg-white px-4 py-2 text-sm outline-none transition focus:border-blue-500 focus:ring-2 focus:ring-blue-500/30 dark:border-neutral-700 dark:bg-neutral-900"
          />
          <select
            value={topK}
            onChange={(e) => setTopK(Number(e.target.value))}
            aria-label="Number of results"
            className="rounded-xl border border-neutral-300 bg-white px-3 py-2 text-sm outline-none transition focus:border-blue-500 dark:border-neutral-700 dark:bg-neutral-900"
          >
            {TOP_K_OPTIONS.map((k) => (
              <option key={k} value={k}>
                top {k}
              </option>
            ))}
          </select>
          <button
            type="submit"
            disabled={!draft.trim()}
            className="shrink-0 rounded-xl bg-blue-600 px-4 py-2 text-sm font-medium text-white transition hover:bg-blue-700 disabled:cursor-not-allowed disabled:opacity-50"
          >
            Search
          </button>
        </form>

        <div className="mt-6">
          {!submitted ? (
            <EmptyNote>
              Enter a question or keywords to search the library. Results show
              the matching chunk with its paper, section, and pages.
            </EmptyNote>
          ) : query.isPending ? (
            <Spinner label="Searching…" />
          ) : query.isError ? (
            <ErrorNote
              message={
                query.error instanceof Error
                  ? query.error.message
                  : String(query.error)
              }
              onRetry={() => void query.refetch()}
            />
          ) : query.data && query.data.results.length === 0 ? (
            <EmptyNote>No results for “{submitted}”.</EmptyNote>
          ) : (
            query.data && (
              <>
                <p className="mb-3 text-sm text-neutral-500">
                  {query.data.total} result{query.data.total === 1 ? "" : "s"}
                  {query.isFetching ? " · refreshing…" : ""}
                </p>
                <div className="space-y-3">
                  {query.data.results.map((r) => (
                    <ResultCard key={r.chunk_id} result={r} follow={follow} />
                  ))}
                </div>
              </>
            )
          )}
        </div>
      </div>
    </div>
  );
}

function ResultCard({ result: r, follow }: { result: SearchResult; follow: FollowLink }) {
  const doi = doiHref(r.doi);
  const authors = parseAuthors(r.authors);
  const meta = [authors, r.year != null ? String(r.year) : "", r.journal ?? ""]
    .filter(Boolean)
    .join(" · ");
  const pages = pagesLabel(r.page_start, r.page_end);
  return (
    <div className="rounded-xl border border-neutral-200 bg-white p-4 dark:border-neutral-800 dark:bg-neutral-900">
      <div className="flex flex-wrap items-center gap-2">
        {r.citation_key && (
          <Badge tone="blue" title="Citation key">
            <span className="font-mono">{r.citation_key}</span>
          </Badge>
        )}
        <h3 className="min-w-0 flex-1 text-sm font-medium leading-snug">
          {r.title || r.paper_id}
        </h3>
      </div>
      {meta && <p className="mt-1 text-xs text-neutral-500">{meta}</p>}
      <div className="mt-1.5 flex flex-wrap items-center gap-2 text-xs text-neutral-500">
        <a className="text-blue-600 underline dark:text-blue-400" href={paperReaderHref(r.paper_id, r.page_start)}
          onClick={(e) => follow(e, paperReaderHref(r.paper_id, r.page_start))}>Read PDF</a>
        {r.section_name && <Badge>{r.section_name}</Badge>}
        {pages && <span>{pages}</span>}
        {doi && (
          <a
            href={doi}
            target="_blank"
            rel="noreferrer"
            className="text-blue-600 underline decoration-blue-300 underline-offset-2 hover:decoration-blue-600 dark:text-blue-400"
          >
            DOI ↗
          </a>
        )}
        {!doi && r.url && (
          <a
            href={r.url}
            target="_blank"
            rel="noreferrer"
            className="text-blue-600 underline decoration-blue-300 underline-offset-2 hover:decoration-blue-600 dark:text-blue-400"
          >
            Link ↗
          </a>
        )}
        <span className="text-neutral-400">{dash(r.paper_id)}</span>
      </div>
      <details className="mt-2">
        <summary className="cursor-pointer select-none text-xs font-medium text-blue-600 hover:underline dark:text-blue-400">
          Chunk text
        </summary>
        <p className="mt-2 max-h-96 overflow-y-auto whitespace-pre-wrap rounded-lg bg-neutral-50 p-3 text-xs leading-relaxed text-neutral-700 dark:bg-neutral-950 dark:text-neutral-300">
          {r.text}
        </p>
      </details>
    </div>
  );
}
