// Right-hand sources panel for the chat page: numbered source cards from the
// SSE `papers` event (or a stored turn's `sources`), plus a Web tab.
import type { SourceCard, WebResult } from "../types";
import { doiHref, pagesLabel, parseAuthors } from "../lib/format";
import { Badge } from "./ui";
import type { FollowLink } from "../pages/DashboardPage";
import { paperReaderHref } from "../lib/paperLinks";

export type SourceTab = "sources" | "web";

function SourceCardView({
  source,
  highlighted,
  follow,
}: {
  source: SourceCard;
  highlighted: boolean;
  follow: FollowLink;
}) {
  const doi = doiHref(source.doi);
  const authors = parseAuthors(source.authors);
  const meta = [authors, source.year != null ? String(source.year) : "", source.journal ?? ""]
    .filter(Boolean)
    .join(" · ");
  const pages = pagesLabel(source.page_start, source.page_end);
  return (
    <div
      id={source.n != null ? `labui-source-${source.n}` : undefined}
      className={`rounded-xl border p-3 transition ${
        highlighted
          ? "border-blue-500 ring-2 ring-blue-500/40"
          : "border-neutral-200 dark:border-neutral-800"
      }`}
    >
      <div className="flex items-start gap-2">
        <span className="mt-0.5 flex h-5 w-5 shrink-0 items-center justify-center rounded bg-blue-600 text-xs font-semibold text-white">
          {source.n ?? "?"}
        </span>
        <div className="min-w-0 flex-1">
          <p className="text-sm font-medium leading-snug">
            {source.title || source.paper_id}
          </p>
          {meta && (
            <p className="mt-0.5 break-words text-xs text-neutral-500">{meta}</p>
          )}
          <div className="mt-1 flex flex-wrap items-center gap-1.5 text-xs text-neutral-500">
            {pages && <span>{pages}</span>}
            {source.pages && <span>· {source.pages}</span>}
            {source.section_name && (
              <span className="truncate">· {source.section_name}</span>
            )}
          </div>
          <div className="mt-1.5 flex flex-wrap items-center gap-1.5">
            <a className="text-xs text-blue-600 underline dark:text-blue-400"
              href={paperReaderHref(source.paper_id, source.page_start)}
              onClick={(e) => follow(e, paperReaderHref(source.paper_id, source.page_start))}>Read PDF</a>
            {source.citation_key && (
              <Badge tone="blue" title="Citation key">
                <span className="font-mono">{source.citation_key}</span>
              </Badge>
            )}
            {doi && (
              <a
                href={doi}
                target="_blank"
                rel="noreferrer"
                className="text-xs text-blue-600 underline decoration-blue-300 underline-offset-2 hover:decoration-blue-600 dark:text-blue-400"
              >
                DOI ↗
              </a>
            )}
            {!doi && source.url && (
              <a
                href={source.url}
                target="_blank"
                rel="noreferrer"
                className="text-xs text-blue-600 underline decoration-blue-300 underline-offset-2 hover:decoration-blue-600 dark:text-blue-400"
              >
                Link ↗
              </a>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}

function WebCardView({ result }: { result: WebResult }) {
  let host = "";
  try {
    host = new URL(result.url).hostname;
  } catch {
    /* keep empty */
  }
  return (
    <div className="rounded-xl border border-neutral-200 p-3 dark:border-neutral-800">
      <div className="flex items-start gap-2">
        <span className="mt-0.5 flex h-5 w-5 shrink-0 items-center justify-center rounded bg-neutral-200 text-xs font-semibold text-neutral-600 dark:bg-neutral-800 dark:text-neutral-300">
          {result.index}
        </span>
        <div className="min-w-0 flex-1">
          <a
            href={result.url}
            target="_blank"
            rel="noreferrer"
            className="text-sm font-medium leading-snug text-blue-600 underline decoration-blue-300 underline-offset-2 hover:decoration-blue-600 dark:text-blue-400"
          >
            {result.title || result.url}
          </a>
          {host && <p className="mt-0.5 text-xs text-neutral-400">{host}</p>}
          {result.snippet && (
            <p className="mt-1 text-xs leading-relaxed text-neutral-500">
              {result.snippet}
            </p>
          )}
        </div>
      </div>
    </div>
  );
}

export default function SourcePanel({
  sources,
  web,
  citationsOk,
  highlight,
  tab,
  onTab,
  follow,
}: {
  sources: SourceCard[];
  web: WebResult[];
  citationsOk: boolean | null;
  highlight: number[];
  tab: SourceTab;
  onTab: (tab: SourceTab) => void;
  follow: FollowLink;
}) {
  const tabClass = (active: boolean) =>
    `flex-1 px-3 py-2 text-xs font-medium transition ${
      active
        ? "border-b-2 border-blue-600 text-blue-600 dark:text-blue-400"
        : "text-neutral-500 hover:text-neutral-800 dark:hover:text-neutral-200"
    }`;
  return (
    <div className="flex h-full min-h-0 w-full flex-col">
      <div className="flex shrink-0 border-b border-neutral-200 dark:border-neutral-800">
        <button
          type="button"
          className={tabClass(tab === "sources")}
          onClick={() => onTab("sources")}
        >
          Sources ({sources.length})
        </button>
        <button
          type="button"
          className={tabClass(tab === "web")}
          onClick={() => onTab("web")}
        >
          Web ({web.length})
        </button>
      </div>
      {citationsOk === false && tab === "sources" && (
        <div className="m-2 shrink-0 rounded-lg border border-amber-300 bg-amber-50 p-2 text-xs text-amber-800 dark:border-amber-800 dark:bg-amber-950 dark:text-amber-300">
          ⚠ Some inline citations could not be verified against the retrieved
          sources — double-check the numbered references.
        </div>
      )}
      <div className="min-h-0 flex-1 space-y-2 overflow-y-auto p-2">
        {tab === "sources" ? (
          sources.length ? (
            sources.map((s, i) => (
              <SourceCardView
                key={s.paper_id || i}
                source={s}
                highlighted={s.n != null && highlight.includes(s.n)}
                follow={follow}
              />
            ))
          ) : (
            <p className="p-4 text-center text-xs text-neutral-400">
              Sources appear here once a question retrieves papers.
            </p>
          )
        ) : web.length ? (
          web.map((w) => <WebCardView key={`${w.index}-${w.url}`} result={w} />)
        ) : (
          <p className="p-4 text-center text-xs text-neutral-400">
            No web results for this answer.
          </p>
        )}
      </div>
    </div>
  );
}
