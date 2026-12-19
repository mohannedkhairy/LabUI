import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, post, type ReadyResponse } from "../api";
import { ErrorNote } from "../components/labForm";
import type { FollowLink } from "./DashboardPage";
import ScoutSearchSettings from "../components/ScoutSearchSettings";

interface Outcome { status: string; checked: number; added: number; rejected_dates: number; rejected_topic?: number; error: string }
interface Report {
  id: number; trigger_source?: string | null; status: string; started_at: string; finished_at: string | null;
  window_start: string | null; window_end: string | null; new_count: number;
  sources: Record<string, Outcome>; error: string;
}
interface ScoutStatus {
  running: boolean; scheduled: boolean; next_run: string | null;
  latest: Report | null; total: number; sources: string[];
  window_start: string; window_end: string;
}
interface Paper {
  id: number; title: string; authors: string[]; abstract: string; journal: string;
  published: string; doi: string; url: string; kind: string;
  sources: Record<string, { id: string; url: string }>;
}

function useScout(runId: number | null, offset: number, limit: number) {
  const qc = useQueryClient();
  const [error, setError] = useState("");
  const ready = useQuery({ queryKey: ["ready"], queryFn: () => api<ReadyResponse>("/ready") });
  const status = useQuery({ queryKey: ["scout-status"], queryFn: () => api<ScoutStatus>("/scout/status"), refetchInterval: 5000 });
  const papers = useQuery({
    queryKey: ["scout-papers", runId, offset, limit, status.data?.latest?.id, status.data?.latest?.new_count],
    queryFn: () => api<{ items: Paper[]; total: number }>(`/scout/papers?limit=${limit}&offset=${offset}${runId ? `&run_id=${runId}` : ""}`),
    refetchInterval: status.data?.running ? 5000 : 30000,
  });
  const run = useMutation({
    mutationFn: () => post<{ started: boolean; running: boolean; run_id: number | null }>("/scout/run", {}),
    onSuccess: () => {
      setError("");
      qc.invalidateQueries({ queryKey: ["scout-reports"] });
      return qc.invalidateQueries({ queryKey: ["scout-status"] });
    },
    onError: (e: Error) => setError(e.message),
  });
  return { ready, status, papers, run, error };
}

export default function ScoutPage() {
  const [runId, setRunId] = useState<number | null>(() => {
    const id = Number(new URLSearchParams(window.location.search).get("run_id"));
    return Number.isSafeInteger(id) && id > 0 ? id : null;
  });
  const [offset, setOffset] = useState(0);
  const { ready, status, papers, run, error } = useScout(runId, offset, 25);
  const reports = useQuery({ queryKey: ["scout-reports"], queryFn: () => api<{ items: Report[] }>("/scout/reports"), refetchInterval: status.data?.running ? 5000 : 30000 });
  const selected = reports.data?.items.find((r) => r.id === runId);
  const current = selected ?? status.data?.latest;
  return (
    <div className="h-full overflow-y-auto p-6">
      <div className="mx-auto max-w-5xl space-y-4">
        <header className="flex flex-wrap items-start justify-between gap-3">
          <div><h1 className="text-2xl font-semibold">Publication scout</h1>
            <p className="mt-1 text-sm text-neutral-500">Weekly literature from Crossref, Europe PMC, and arXiv, using your saved search phrases</p></div>
          <button disabled={ready.data?.allow_writes !== true || status.data?.running || run.isPending}
            onClick={() => run.mutate()} className="rounded-lg bg-blue-600 px-4 py-2 text-sm text-white disabled:opacity-50">
            {status.data?.running || run.isPending ? "Scanning…" : "Scan now"}
          </button>
        </header>
        <details className="rounded-xl border p-4" style={{ borderColor: "var(--line)" }}>
          <summary className="cursor-pointer text-sm font-semibold">Configure scout search terms</summary>
          <div className="mt-3"><ScoutSearchSettings /></div>
        </details>
        <ScanNotice result={run.data} running={status.data?.running} />
        <ErrorNote>{error || status.error?.message || reports.error?.message || papers.error?.message}</ErrorNote>
        {ready.data?.allow_writes === false && <p className="text-sm text-amber-600 dark:text-amber-400">Read-only mode — existing reports remain available; scans and scheduling are disabled.</p>}
        {status.data && <section className="rounded-xl border border-neutral-200 p-4 text-sm dark:border-neutral-800">
          <p><strong>{status.data.total}</strong> papers published {status.data.window_start} – {status.data.window_end} (UTC)</p>
          <p className="mt-1 text-neutral-500">Only exact publication days qualify. Preprints and published versions stay separate.</p>
          <p className="mt-1 text-xs text-neutral-400">{status.data.scheduled ? `Next scan: ${status.data.next_run ? new Date(status.data.next_run).toLocaleString() : "pending"}` : "Automatic scheduling is off"}</p>
        </section>}
        <label className="block text-sm">Report
          <select className="ml-2 rounded-lg border border-neutral-300 bg-transparent p-2 dark:border-neutral-700"
            value={runId ?? ""} onChange={(e) => { setRunId(e.target.value ? Number(e.target.value) : null); setOffset(0); }}>
            <option value="">Current publication week</option>
            {reports.data?.items.map((r) => <option value={r.id} key={r.id}>#{r.id} · {r.started_at.slice(0, 16).replace("T", " ")} UTC · {r.status} · {r.new_count} new</option>)}
          </select>
        </label>
        {current && <section className="rounded-xl border border-neutral-200 p-4 text-sm dark:border-neutral-800">
          <h2 className="font-medium">Scan #{current.id} · {current.status}{current.trigger_source && " · " + current.trigger_source}</h2>
          <ErrorNote>{current.error}</ErrorNote>
          <div className="mt-2 grid gap-2 sm:grid-cols-3">{Object.entries(current.sources).map(([name, o]) =>
            <div key={name} className="rounded-lg bg-neutral-50 p-3 dark:bg-neutral-900">
              <strong>{name}</strong><p className="text-xs text-neutral-500">{o.status} · {o.checked} checked · {o.added} new · {o.rejected_dates} outside window{o.rejected_topic != null && " · " + o.rejected_topic + " off topic"}</p>
              {o.error && <p className="mt-1 text-xs text-red-600 dark:text-red-400">{o.error}</p>}
            </div>)}</div>
        </section>}
        <div className="space-y-3">
          {papers.isLoading && <p className="text-sm text-neutral-500">Loading papers…</p>}
          {papers.data?.items.map((p) => <article key={p.id} className="rounded-xl border border-neutral-200 p-4 dark:border-neutral-800">
            <h2 className="font-medium">{p.url ? <a className="text-blue-600 hover:underline dark:text-blue-400" href={p.url} target="_blank" rel="noreferrer">{p.title} ↗</a> : p.title}</h2>
            <p className="mt-1 text-xs text-neutral-500">{p.authors.join(", ")}</p>
            <p className="mt-1 text-xs text-neutral-400">{[p.journal, p.published, p.kind === "preprint" ? "Preprint" : "", Object.keys(p.sources).join(" + ")].filter(Boolean).join(" · ")}</p>
            {p.abstract && <details className="mt-2 text-sm"><summary className="cursor-pointer text-neutral-500">Abstract</summary><p className="mt-1 whitespace-pre-wrap">{p.abstract}</p></details>}
          </article>)}
          {papers.data?.total === 0 && <p className="rounded-xl border border-dashed border-neutral-300 p-8 text-center text-sm text-neutral-500 dark:border-neutral-700">No papers in this window or report.</p>}
        </div>
        <footer className="flex items-center justify-between text-sm">
          <span className="text-neutral-500">{papers.data?.total ?? 0} papers</span>
          <div className="flex gap-3">
            <button disabled={offset === 0} onClick={() => setOffset(Math.max(0, offset - 25))} className="disabled:opacity-40">← Previous</button>
            <button disabled={!papers.data || offset + 25 >= papers.data.total} onClick={() => setOffset(offset + 25)} className="disabled:opacity-40">Next →</button>
          </div>
        </footer>
      </div>
    </div>
  );
}

export function ScoutOverview({ follow }: { follow: FollowLink }) {
  const { ready, status, papers, run, error } = useScout(null, 0, 5);
  const data = status.data;
  const latest = data?.latest;
  const report = latest ? `/research/scout?run_id=${latest.id}` : "/research/scout";
  return <section className="home-tile home-flush" aria-label="Nanobubble publication scout">
    <div className="home-panel-heading">
      <div className="mr-auto"><p className="home-eyebrow">Weekly literature watch</p><h2>Nanobubble scout</h2></div>
      <button className="home-toolbar" disabled={ready.data?.allow_writes !== true || !data || data.running || run.isPending}
        onClick={() => run.mutate()}>{data?.running || run.isPending ? "Scanning…" : "Scan now"}</button>
      <a href="/research/scout" onClick={e => follow(e, "/research/scout")}>All reports →</a>
    </div>
    <div className="home-row space-y-2 text-sm">
      <ScanNotice result={run.data} running={data?.running} />
      <ErrorNote>{error || status.error?.message || papers.error?.message || latest?.error}</ErrorNote>
      {status.isPending && <p role="status">Loading weekly publication discoveries…</p>}
      {data && <>
        <p aria-live="polite">{data.running ? "Scanning for new publications…" : latest ? <>
          <span className="home-chip mr-2" data-tone={latest.status === "done" ? "data" : "warn"}>
            {latest.status === "done" ? "Complete" : latest.status === "partial" ? "Incomplete coverage" : "Scan needs retry"}
          </span>
          <a href={report} onClick={e => follow(e, report)}>{latest.new_count} new in the last scan</a>
        </> : "No scans yet."} · {data.total} papers published {data.window_start} through {data.window_end} (UTC)</p>
        <p className="space-meta">{data.scheduled && data.next_run ? `Next scan due ${new Date(data.next_run).toLocaleString()}` : "Automatic scans are paused."}</p>
        <div className="flex flex-wrap gap-2">{data.sources.map(name => {
          const outcome = latest?.sources[name];
          return <span key={name} className="home-chip" data-tone={outcome?.status === "error" ? "warn" : undefined}>
            {name} · {outcome?.status ?? "waiting"}</span>;
        })}</div>
        {latest && Object.entries(latest.sources).map(([name, source]) =>
          source.error && <ErrorNote key={name}>{name} · {source.error}</ErrorNote>)}
      </>}
    </div>
    {papers.data?.items.map(p => <article className="home-row text-sm" key={p.id}>
      {/^https?:\/\//i.test(p.url) ? <a href={p.url} target="_blank" rel="noopener noreferrer">{p.title} ↗</a> : p.title}
      <p className="space-meta">{[p.journal || Object.keys(p.sources).join(", "), p.published, p.kind === "preprint" && "Preprint"].filter(Boolean).join(" · ")}</p>
    </article>)}
  </section>;
}

function ScanNotice({ result, running }: { result?: { started: boolean; running: boolean }; running?: boolean }) {
  if (!result || result.started || result.running || running) return null;
  return <p role="status" className="text-sm">A matching scan had just completed. No additional scan started. You can scan again 30 seconds after completion.</p>;
}
