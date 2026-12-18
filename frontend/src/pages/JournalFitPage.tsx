import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, post, type ReadyResponse } from "../api";
import { ErrorNote, Select } from "../components/labForm";
import { JournalsPanel, activeJournal } from "./SubmissionsPage";
import type { Journal, Manuscript } from "../types";

interface Entry {
  rank: number | null; journal_id: string; journal_name: string; score: number;
  decomposition: { dense_abstract: number; lexical_techniques: number; principal_claim: number; topk_dispersion_penalty: number; scope: number };
  policy_passed: boolean; policy_reason: string; evidence_basis: string; corpus_articles: number;
  previously_rejected?: boolean;
  nearest_articles: { doi: string | null; title?: string; similarity: number }[];
  user_history: {
    prior_submissions?: number; prior_acceptances?: number; prior_rejections?: number;
    manuscript_submissions?: number; manuscript_acceptances?: number; manuscript_rejections?: number;
    manuscript_withdrawn?: number; manuscript_last_state?: string | null;
  };
  median_turnaround_days: number | null; rationale: string;
}
interface Refresh {
  running: boolean; phase: string; message: string; journal: string | null;
  journals_done: number; journals_total: number; articles_added: number; vectors_added: number;
  scheduled: boolean; next_run: string | null; error: string | null;
  errors: { journal: string; phase: string; message: string }[];
  warnings: { journal: string; message: string }[];
}
export function evidenceLabel(e: Pick<Entry, "evidence_basis" | "corpus_articles">) {
  if (e.evidence_basis === "semantic_articles") return `Semantic + article text evidence · ${e.corpus_articles} recent articles`;
  if (e.evidence_basis === "article_text") return `Article text evidence · ${e.corpus_articles} recent articles`;
  if (e.evidence_basis === "scope") return "Journal scope only — limited evidence";
  return "Insufficient evidence to rank";
}
function EntryCard({ e, maxScore }: { e: Entry; maxScore: number }) {
  const pct = maxScore > 0 ? Math.max(0, Math.min(100, (e.score / maxScore) * 100)) : 0;
  const h = e.user_history;
  return <article key={e.journal_id} className={`rounded-xl border p-4 ${e.policy_passed
    ? e.previously_rejected ? "border-amber-300 bg-amber-50/30 dark:border-amber-800 dark:bg-amber-950/20" : "border-neutral-200 dark:border-neutral-800"
    : "border-amber-200 bg-amber-50/30 dark:border-amber-900 dark:bg-amber-950/20"}`}>
    <header className="flex flex-wrap justify-between gap-2"><h2 className="font-semibold">{e.rank ? `${e.rank}. ` : ""}{e.journal_name}
      {e.previously_rejected && <span className="ml-2 rounded bg-amber-100 px-2 py-0.5 text-xs text-amber-800 dark:bg-amber-950 dark:text-amber-200">Previously rejected for this manuscript</span>}
    </h2>
      <span className="text-sm text-neutral-500">{e.policy_passed ? `Fit score ${e.score.toFixed(4)}` : "Policy blocked"}</span></header>
    {!e.policy_passed ? <p className="mt-2 text-sm text-amber-700 dark:text-amber-300">{e.policy_reason}</p> : <>
      <p className="mt-2 text-sm text-neutral-600 dark:text-neutral-400">{e.rationale}</p>
      <p className="mt-1 text-xs text-neutral-400">{evidenceLabel(e)}</p>
      <div className="mt-2 h-1.5 overflow-hidden rounded-full bg-neutral-100 dark:bg-neutral-800"><div className={`h-full rounded-full ${e.previously_rejected ? "bg-amber-500" : "bg-blue-500"}`} style={{ width: `${pct}%` }} /></div>
      <details className="mt-3 text-sm"><summary className="cursor-pointer">Score decomposition and tracker history</summary>
        <dl className="mt-2 grid grid-cols-2 gap-2 sm:grid-cols-3">{Object.entries(e.decomposition).map(([key, value]) =>
          <div key={key}><dt className="text-xs text-neutral-500">{key.replaceAll("_", " ")}</dt><dd>{value.toFixed(4)}</dd></div>)}</dl>
        <p className="mt-2 text-xs text-neutral-500">This manuscript here: {h.manuscript_submissions ?? 0} attempts · {h.manuscript_rejections ?? 0} rejections · {h.manuscript_acceptances ?? 0} acceptances{h.manuscript_withdrawn ? ` · ${h.manuscript_withdrawn} withdrawn` : ""}{h.manuscript_last_state ? ` · last state ${h.manuscript_last_state}` : ""}</p>
        <p className="mt-1 text-xs text-neutral-500">Other manuscripts: {h.prior_submissions ?? 0} previous attempts · {h.prior_acceptances ?? 0} acceptances · {h.prior_rejections ?? 0} rejections
          {e.median_turnaround_days != null ? ` · median first decision ${e.median_turnaround_days} days` : ""}</p>
      </details>
      {e.nearest_articles.length > 0 && <ul className="mt-3 space-y-1 text-sm">{e.nearest_articles.map((a, i) => <li key={`${a.doi}:${i}`}>
        <span className="mr-2 text-xs text-neutral-400">{a.similarity.toFixed(4)}</span>{a.doi
          ? <a href={`https://doi.org/${encodeURIComponent(a.doi).replaceAll("%2F", "/")}`} target="_blank" rel="noreferrer" className="text-blue-600 hover:underline">{a.title || a.doi} ↗</a>
          : a.title || "DOI-less article"}
      </li>)}</ul>}
    </>}
  </article>;
}
export default function JournalFitPage() {
  const qc = useQueryClient();
  const [tab, setTab] = useState("fit");
  const [manuscript, setManuscript] = useState(() => new URLSearchParams(location.search).get("ms") ?? "");
  const [requested, setRequested] = useState(false);
  const [showRejected, setShowRejected] = useState(false);
  const [refreshJournal, setRefreshJournal] = useState("");
  const [top, setTop] = useState("10");
  const ready = useQuery({ queryKey: ["ready"], queryFn: () => api<ReadyResponse>("/ready") });
  const readOnly = ready.data?.allow_writes !== true;
  const manuscripts = useQuery({ queryKey: ["manuscripts"], queryFn: () => api<Manuscript[]>("/manuscripts") });
  const journals = useQuery({ queryKey: ["journals"], queryFn: () => api<Journal[]>("/journals") });
  const model = useQuery({ queryKey: ["journal-model"], queryFn: () => api<{ available: boolean; model: string; dim: number }>("/corpus/models/status") });
  const refresh = useQuery({ queryKey: ["corpus-refresh"], queryFn: () => api<Refresh>("/corpus/refresh/status"), refetchInterval: 3000 });
  const fit = useQuery({
    queryKey: ["journal-fit", manuscript, top],
    queryFn: () => api<Entry[]>(`/recommend/${encodeURIComponent(manuscript)}?top=${top}`),
    enabled: requested && !!manuscript, retry: false,
  });
  const run = useMutation({
    mutationFn: () => post(`/corpus/refresh/run${refreshJournal ? `?journal_id=${encodeURIComponent(refreshJournal)}` : ""}`, {}),
    onSuccess: () => { qc.invalidateQueries({ queryKey: ["corpus-refresh"] }); qc.invalidateQueries({ queryKey: ["journal-fit"] }); },
  });
  const data = fit.data ?? [];
  const active = data.filter((e) => e.policy_passed && !e.previously_rejected);
  const rejected = data.filter((e) => e.policy_passed && e.previously_rejected);
  const failed = data.filter((e) => !e.policy_passed);
  const scored = active.filter((e) => e.score > 0);
  const maxScore = scored.length ? Math.max(...scored.map((e) => e.score)) : 1;
  const minScore = scored.length ? Math.min(...scored.map((e) => e.score)) : 0;
  return <div className="h-full overflow-y-auto p-6"><div className="mx-auto max-w-5xl space-y-4">
    <header><h1 className="text-2xl font-semibold">Journal fit</h1><p className="mt-1 text-sm text-neutral-500">Inspectable journal recommendations, corpus evidence, and publishing policy</p></header>
    <nav className="flex gap-2 text-sm">{[["fit", "Recommendations"], ["corpus", "Corpus refresh"], ["journals", "Journal registry"]].map(([id, label]) =>
      <button key={id} onClick={() => setTab(id)} className={`rounded-lg px-3 py-2 ${tab === id ? "bg-blue-600 text-white" : "bg-neutral-100 dark:bg-neutral-900"}`}>{label}</button>)}</nav>
    <ErrorNote>{manuscripts.error?.message || journals.error?.message || model.error?.message}</ErrorNote>
    {tab === "fit" && <>
      <section className="rounded-xl border border-neutral-200 p-4 dark:border-neutral-800">
        <p className="mb-3 text-sm text-neutral-500">Scores indicate relative fit, not acceptance probability. Policy-blocked venues are shown separately.</p>
        <div className="flex flex-wrap items-end gap-3">
          <label className="min-w-56 flex-1 text-sm">Manuscript<Select value={manuscript} onChange={(v) => { setManuscript(v); setRequested(false); setShowRejected(false); }}
            options={{ "": "Choose a manuscript", ...Object.fromEntries((manuscripts.data ?? []).map((m) => [m.id, m.title])) }} /></label>
          <label className="text-sm">Top venues<Select value={top} onChange={setTop} options={{ "5": "5", "10": "10", "20": "20", "30": "30" }} /></label>
          <button disabled={!manuscript || fit.isFetching} onClick={() => {
            setRequested(true); if (requested) fit.refetch();
          }} className="rounded-lg bg-blue-600 px-4 py-2 text-sm text-white disabled:opacity-50">{fit.isFetching ? "Comparing…" : "Compare journals"}</button>
        </div>
        <p className="mt-3 text-xs text-neutral-400">{model.data?.available
          ? `${model.data.model} · ${model.data.dim} dimensions · local inference. Semantic scores activate together once eligible corpora are indexed.`
          : "Specter2 is not installed. Recommendations use the same article-text/scope fallback as the Python app; no substitute embedding model is used."}</p>
      </section>
      <ErrorNote>{fit.error?.message}</ErrorNote>
      {fit.data && <section className="rounded-xl border border-neutral-200 p-4 text-sm dark:border-neutral-800">
        <p>{active.length} venues ranked{rejected.length > 0 ? ` · ${rejected.length} previously rejected for this manuscript hidden` : ""} · {failed.length} filtered out</p>
        {scored.length > 0 && <p className="mt-1 text-xs text-neutral-500">Fit score spread: {minScore.toFixed(4)}–{maxScore.toFixed(4)} across {scored.length} ranked venue{scored.length === 1 ? "" : "s"}. Evidence quality differs by venue; scope-only comparisons are limited evidence.</p>}
      </section>}
      {active.map((e) => <EntryCard key={e.journal_id} e={e} maxScore={maxScore} />)}
      {rejected.length > 0 && <section className="space-y-3">
        <button type="button" onClick={() => setShowRejected(!showRejected)} className="w-full rounded-lg border border-amber-200 bg-amber-50 px-3 py-2 text-left text-xs text-amber-800 dark:border-amber-900 dark:bg-amber-950/40 dark:text-amber-300">
          {showRejected ? "Hide" : "Show"} {rejected.length} journal{rejected.length === 1 ? "" : "s"} previously rejected for this manuscript
        </button>
        {showRejected && rejected.map((e) => <EntryCard key={e.journal_id} e={e} maxScore={maxScore} />)}
      </section>}
      {failed.map((e) => <EntryCard key={e.journal_id} e={e} maxScore={maxScore} />)}
    </>}
    {tab === "corpus" && <section className="rounded-xl border border-neutral-200 p-4 dark:border-neutral-800">
      <h2 className="font-medium">Incremental corpus refresh</h2>
      <p className="mt-1 text-sm text-neutral-500">Fetch recent articles from OpenAlex/Crossref, enrich title-only records, and embed missing vectors locally with Specter2.</p>
      {readOnly && <p className="mt-3 text-sm text-amber-600">Read-only mode — refresh and scheduling are disabled.</p>}
      <ErrorNote>{refresh.error?.message || run.error?.message || refresh.data?.error}</ErrorNote>
      <div className="mt-3 flex flex-wrap items-end gap-3">
        <label className="min-w-56 flex-1 text-sm">Journal<Select value={refreshJournal} onChange={setRefreshJournal}
          options={{ "": "All active journals", ...Object.fromEntries((journals.data ?? []).filter(activeJournal).map((j) => [j.id, j.name])) }} /></label>
        <button disabled={readOnly || refresh.data?.running || run.isPending} onClick={() => run.mutate()} className="rounded-lg bg-blue-600 px-4 py-2 text-sm text-white disabled:opacity-50">Refresh corpus</button>
      </div>
      {refresh.data && <div className="mt-4 text-sm">
        <p role="status" className="font-medium">{refresh.data.message}</p>
        <p className="mt-1 text-neutral-500">{refresh.data.journals_done}/{refresh.data.journals_total} journals · {refresh.data.articles_added} new articles · {refresh.data.vectors_added} vectors · {refresh.data.phase}</p>
        <p className="mt-1 text-xs text-neutral-400">{refresh.data.scheduled ? `Scheduled · next ${refresh.data.next_run ? new Date(refresh.data.next_run).toLocaleString() : "pending"}` : "Automatic refresh is off"}</p>
        {refresh.data.warnings.map((w, i) => <p key={i} className="mt-2 text-xs text-amber-600">{w.journal}: {w.message}</p>)}
        {refresh.data.errors.map((e, i) => <p key={i} className="mt-2 text-xs text-red-600">{e.journal} · {e.phase}: {e.message}</p>)}
      </div>}
    </section>}
    {tab === "journals" && <JournalsPanel readOnly={readOnly} />}
  </div></div>;
}
