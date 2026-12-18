import { useQuery } from "@tanstack/react-query";
import { api, type ReadyResponse } from "../api";
import { ManuscriptEvidence } from "../components/ManuscriptEvidence";
import type { Manuscript } from "../types";
import type { DashboardData, FollowLink } from "./DashboardPage";
import { Clips } from "./ManuscriptsPage";

function count(n: number, item: string, plural = item + "s") {
  return n + " " + (n === 1 ? item : plural);
}

// The original /lab route is a literature tool in Research & AI.
export default function EvidencePage({ follow, navigate }: { follow: FollowLink; navigate: (url: string) => void }) {
  const params = new URLSearchParams(location.search);
  const selected = params.get("ms") || params.get("ms_id");
  const ready = useQuery({ queryKey: ["ready"], queryFn: () => api<ReadyResponse>("/ready") });
  const writable = ready.data?.allow_writes === true;
  const list = useQuery({ queryKey: ["manuscripts"], queryFn: () => api<Manuscript[]>("/manuscripts") });
  const stats = useQuery({ queryKey: ["dashboard"], queryFn: () => api<DashboardData>("/dashboard") });
  const research = useQuery({ queryKey: ["workspace", "research"],
    queryFn: () => api<{ memory_count: number }>("/workspaces/research") });
  const ms = list.data?.find(m => m.id === selected);
  const id = encodeURIComponent(ms?.id ?? "");
  const link = (href: string, label: string, style = "underline underline-offset-4") =>
    <a href={href} onClick={e => follow(e, href)} className={style}>{label}</a>;

  return <div className="h-full overflow-y-auto p-4 sm:p-6">
    <div className="mx-auto max-w-7xl space-y-5 text-sm">
      <header className="flex flex-wrap items-center justify-between gap-3">
        <h1 className="text-3xl">Manuscript evidence</h1>
        <div className="flex flex-wrap items-center gap-4">
          {link("/manuscripts", "All manuscripts")}
          {writable && link("/manuscripts/new", "+ Add manuscript", "settings-button home-signal")}
        </div>
      </header>
      <section className="home-tile space-y-4">
        <div className="flex flex-wrap items-end justify-between gap-4">
          <label className="min-w-0 grow font-medium">Current manuscript
            <select className="settings-field mt-1 max-w-2xl" disabled={!list.data?.length} value={ms?.id ?? ""}
              onChange={e => navigate(e.target.value ? "/lab?ms=" + encodeURIComponent(e.target.value) : "/lab")}>
              <option value="">Select a manuscript</option>
              {list.data?.map(m => <option key={m.id} value={m.id}>{m.title} · {m.id}</option>)}
            </select>
          </label>
          <div className="settings-muted flex flex-wrap gap-x-4 gap-y-1 pb-2 text-xs">
            {list.data && <span>{count(list.data.length, "manuscript")}</span>}
            {stats.data && !stats.data.warnings.length && <>
              <span>{count(stats.data.rag_paper_count, "paper")}</span><span>{count(stats.data.rag_chunk_count, "chunk")}</span>
            </>}
            {research.data && <span>{count(research.data.memory_count, "memory", "memories")}</span>}
          </div>
        </div>
        {list.isPending && <p role="status">Loading manuscripts…</p>}
        {(list.error || ready.error) && <p role="alert">{list.error?.message ?? ready.error?.message}</p>}
        {ready.isSuccess && !writable && <p role="status">This library is read-only.</p>}
        {list.isSuccess && !ms && <p className="settings-muted" role="status">
          {selected ? "Manuscript not found. " : ""}{list.data.length ? "Select a manuscript to see its evidence." : "No manuscripts yet."}
        </p>}
        {ms && <div className="space-y-3 border-t border-[var(--line)] pt-4 [overflow-wrap:anywhere]">
          <h2 className="text-xl">{ms.title}</h2>
          {ms.principal_claim && <p>{ms.principal_claim}</p>}
          {ms.abstract && <details><summary className="cursor-pointer">Abstract</summary>
            <p className="settings-muted mt-2 max-w-prose whitespace-pre-wrap">{ms.abstract}</p></details>}
          <nav className="flex flex-wrap gap-4" aria-label="Manuscript actions">
            {link("/manuscripts/" + id + "/edit", writable ? "Edit manuscript" : "View manuscript")}
            {link("/research/chat?project=manuscript:" + id, "Ask about manuscript")}
            {!ms.is_published && link("/recommend?ms=" + id, "Recommend journals")}
            {link("/submissions?ms=" + id, "Submission history")}
          </nav>
        </div>}
      </section>
      <ManuscriptEvidence key={ms?.id} manuscript={ms} writable={writable} link={link} wide />
      {ms && <Clips id={ms.id} link={link} />}
    </div>
  </div>;
}
