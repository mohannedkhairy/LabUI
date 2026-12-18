import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import { api, post } from "../api";
import { useGenerationModel } from "../modelPreference";

type SummaryStatus = {
  running: boolean; stopping: boolean; message: string; total: number; done: number;
  pending: number; available: number; library_total: number; retryable: number;
  provider: string; model: string; scope: string; cloud: boolean;
  missing: { paper_id: string; title: string; reason: string; status: string }[];
};
type Action = "generate" | "regenerate" | "retry" | "stop";
const key = ["summary-status"];

export function summaryPath(scope: string, model: string, action: Action, id?: string) {
  if (action === "stop") return "/rag/summaries/build/stop";
  const params = new URLSearchParams({ scope, model });
  if (id) params.set("id", id);
  if (action === "regenerate") params.set("force", "true");
  if (action === "retry") params.set("retry_failed", "true");
  return (id ? "/rag/paper/summarize?" : "/rag/summaries/build?") + params;
}

export default function PaperSummaries({ id, cached, writable, indexing }: {
  id?: string; cached?: boolean; writable: boolean; indexing?: boolean;
}) {
  const client = useQueryClient();
  const status = useQuery({
    queryKey: key, queryFn: ({ signal }) => api<SummaryStatus>("/rag/summaries/build/status", signal),
    refetchInterval: q => q.state.data?.running ? 1200 : id ? false : 8000,
    retry: false,
  });
  const s = status.data;
  const model = useGenerationModel(s?.scope) || s?.model || "";
  const running = useRef(false);
  useEffect(() => {
    if (running.current && s && !s.running) void client.invalidateQueries({ queryKey: ["paper"] });
    running.current = !!s?.running;
  }, [s, client]);
  const action = useMutation({
    mutationFn: (a: Action) => post(summaryPath(s!.scope, model, a, id), {}),
    retry: false,
    onSettled: async () => {
      await client.invalidateQueries({ queryKey: key });
      await client.invalidateQueries({ queryKey: id ? ["paper", id] : ["paper"] });
    },
  });
  if (!s) return status.error ? <p role="alert">{status.error.message} <button className="underline" onClick={() => void status.refetch()}>Retry</button></p>
    : <p role="status">Checking summaries…</p>;
  const disabled = !writable || !!indexing || s.running || action.isPending || status.isError;
  const label = s.provider + (model ? " · " + model : "");
  const run = (a: Action) => {
    const count = id ? 1 : a === "retry" ? s.retryable : s.pending;
    const confirmation = [
      a === "regenerate" && "Replace the cached summary only after the new one is ready?",
      s.cloud && "Send excerpts from " + count + (count === 1 ? " paper" : " papers") + " to " + label + "? Provider fees and data retention terms apply.",
    ].filter(Boolean).join("\n");
    if (confirmation && !window.confirm(confirmation)) return;
    action.mutate(a);
  };
  const button = "home-toolbar disabled:opacity-50";
  return <div className="mt-2 space-y-2 text-xs [overflow-wrap:anywhere]" aria-label="Paper summaries">
    {!id && <p>{s.available} of {s.library_total} summaries ready · {s.pending} missing</p>}
    {writable && <p className="settings-muted">{label}{s.cloud ? " · Cloud generation" : ""}</p>}
    {writable && <div className="flex flex-wrap gap-2">
      {id ? <button className={button} disabled={disabled} onClick={() => run(cached ? "regenerate" : "generate")}>
        {action.isPending ? "Generating…" : cached ? "Regenerate summary" : "Generate summary"}</button> :
        s.running ? <button className={button} disabled={s.stopping || action.isPending} onClick={() => run("stop")}>
          {s.stopping ? "Stopping…" : "Stop after current paper"}</button> :
          <>
            <button className={button} disabled={disabled || !s.pending} onClick={() => run("generate")}>Generate missing</button>
            {!!s.retryable && <button className={button} disabled={disabled} onClick={() => run("retry")}>Retry failed summaries ({s.retryable})</button>}
          </>}
    </div>}
    {s.running && s.total > 0 && <progress aria-label="Summary progress" className="w-full" max={s.total} value={s.done} />}
    {(!id || s.running) && <p role="status" className="settings-muted">{s.message}</p>}
    {(action.error || status.error) && <p role="alert" className="text-[var(--danger)]">{(action.error || status.error)?.message}</p>}
    {!id && !!s.missing.length && <details>
      <summary className="cursor-pointer">Summaries needing attention</summary>
      <ul className="mt-2 max-h-48 space-y-2 overflow-auto">
        {s.missing.map(p => <li key={p.paper_id}>{p.title || p.paper_id} · {p.reason || p.status}</li>)}
      </ul>
    </details>}
  </div>;
}
