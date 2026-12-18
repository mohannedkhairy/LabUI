import { useEffect, useMemo, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { api, download, fetchModels, post, type ReadyResponse } from "../api";
import type { FollowLink } from "./DashboardPage";

interface Node {
  id: string;
  name: string;
  type: "Topic" | "Paper";
  category: string;
  color: string;
  weight: number;
  paper_count?: number;
  title?: string;
  year?: number | null;
  paper_id?: string;
}
interface Edge { id: string; source: string; target: string; weight: number }
interface MapResponse {
  nodes: Node[];
  edges: Edge[];
  topics: (Node & { aliases?: string[] })[];
  bridges: (Node & { topics: string[]; category_count: number })[];
  gaps: { left: string; right: string; name: string; left_count: number; right_count: number }[];
  comparisons: { source: string; target: string; label: string; claims: Record<string, unknown>[] }[];
  scope_papers: number;
  shown_papers: number;
  stats: Record<string, number>;
}
interface Job { running: boolean; kind: string | null; done: number; total: number; message: string; error: string | null }

const initialView = { x: 0, y: 0, w: 1000, h: 840 };

// The original knowledge.js assigns each paper to its strongest topic's arc.
function layoutGraph(data?: MapResponse) {
  const positions = new Map<string, { x: number; y: number }>();
  if (!data) return positions;
  const topics = data.nodes.filter(n => n.type === "Topic");
  const groups = new Map(topics.map(topic => [topic.id, [] as Node[]]));
  for (const paper of data.nodes.filter(n => n.type === "Paper")) {
    const main = data.edges.filter(e => e.target === paper.id && groups.has(e.source))
      .sort((a, b) => b.weight - a.weight || a.source.localeCompare(b.source))[0];
    if (main) groups.get(main.source)!.push(paper);
  }
  const arc = 2 * Math.PI / Math.max(1, topics.length);
  topics.forEach((topic, index) => {
    const angle = -Math.PI / 2 + index * arc;
    positions.set(topic.id, { x: 500 + 230 * Math.cos(angle), y: 420 + 200 * Math.sin(angle) });
    const papers = groups.get(topic.id)!;
    papers.forEach((paper, i) => {
      const a = angle + ((i + 1) / (papers.length + 1) - 0.5) * arc * 0.85;
      const radius = 335 + (i % 2) * 48;
      positions.set(paper.id, { x: 500 + radius * Math.cos(a), y: 420 + radius * Math.sin(a) });
    });
  });
  return positions;
}

export default function GraphPage({ follow }: { follow: FollowLink }) {
  const qc = useQueryClient();
  const [q, setQ] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [minimum, setMinimum] = useState("2");
  const ready = useQuery({ queryKey: ["ready"], queryFn: () => api<ReadyResponse>("/ready") });
  const models = useQuery({ queryKey: ["rag-models"], queryFn: fetchModels });
  const [yearFrom, setYearFrom] = useState("");
  const [yearTo, setYearTo] = useState("");
  const [inspected, setInspected] = useState<string | null>(null);
  const [focus, setFocus] = useState("");
  const [view, setView] = useState(initialView);
  const drag = useRef<{ x: number; y: number; vx: number; vy: number } | null>(null);

  const params = new URLSearchParams({ q, focus });
  if (yearFrom) params.set("year_from", yearFrom);
  if (yearTo) params.set("year_to", yearTo);
  const map = useQuery({
    queryKey: ["graph", params.toString(), minimum],
    queryFn: () => api<MapResponse>(`/rag/knowledge?${params}&limit=36&min_papers=${minimum}`),
  });
  const status = useQuery({
    queryKey: ["graph-status"],
    queryFn: () => api<Record<string, unknown> & { job: Job }>("/rag/knowledge/status"),
    refetchInterval: (s) => (s.state.data?.job?.running ? 2000 : 15000),
  });
  const node = useQuery({
    queryKey: ["graph-node", inspected, q, yearFrom, yearTo],
    queryFn: () => api<Record<string, any>>(`/rag/knowledge/node?id=${encodeURIComponent(inspected!)}&${params}`),
    enabled: !!inspected,
  });

  const layout = useMemo(() => layoutGraph(map.data), [map.data]);
  const selected = node.data?.node;
  const chatParams = new URLSearchParams({
    agent: "evidence", graph_node: inspected ?? "", graph_q: q,
    q: selected?.type === "Paper"
      ? `Summarize the methods, findings and limitations of ${selected.title}. Cite the supplied sources and preserve experimental conditions.`
      : `What do the selected papers report about ${selected?.name}? Compare findings, methods and conditions, citing sources.`,
  });
  if (yearFrom) chatParams.set("graph_year_from", yearFrom);
  if (yearTo) chatParams.set("graph_year_to", yearTo);
  const chatLink = `/research/chat?${chatParams}`;

  const job = status.data?.job;
  const canStart = ready.data?.allow_writes && !busy && !job?.running;
  const refreshMap = () => {
    void qc.invalidateQueries({ queryKey: ["graph"] });
    void qc.invalidateQueries({ queryKey: ["graph-node"] });
  };
  const running = useRef(false);
  useEffect(() => {
    if (running.current && job && !job.running) refreshMap();
    running.current = !!job?.running;
  }, [job?.running]);
  const action = async (kind: "build" | "extract" | "cancel" | "json" | "csv") => {
    setError("");
    setBusy(true);
    try {
      if (kind === "json" || kind === "csv") {
        await download(`/rag/knowledge/export?format=${kind}&${params}`, `research-evidence.${kind}`);
        return;
      }
      const generation = models.data;
      const selection = inspected || focus;
      if (kind === "extract" && generation?.cloud &&
          !window.confirm(`Send up to 12 passages from ${selection ? "this selection" : "the filtered library"} to ${generation.provider_label} (${generation.default})? API charges may apply.`)) return;
      await post(`/rag/knowledge/${kind}`, kind === "extract" ? {
        max_chunks: 12, gen_scope: generation?.selection_scope, gen_model: generation?.default,
        q, year_from: yearFrom ? Number(yearFrom) : undefined, year_to: yearTo ? Number(yearTo) : undefined,
        topic_id: selection.startsWith("topic:") ? selection.slice(6) : undefined,
        paper_ids: selection.startsWith("paper:") ? [selection.slice(6)] : undefined,
      } : {});
      const current = await status.refetch();
      if (!current.data?.job.running) refreshMap();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
      if (kind === "extract") void models.refetch();
    } finally { setBusy(false); }
  };

  return (
    <div className="flex h-full flex-col gap-3 overflow-y-auto p-4">
      <div className="flex flex-wrap items-center gap-2">
        <h2 className="mr-2 text-lg font-semibold">Research map</h2>
        <input
          className="w-56 rounded-lg border border-neutral-300 bg-transparent px-3 py-1.5 text-sm dark:border-neutral-700"
          placeholder="Search topics, @key, titles…"
          value={q} maxLength={200} aria-label="Search map"
          onChange={(e) => setQ(e.target.value)}
        />
        <input className="w-20 rounded-lg border border-neutral-300 bg-transparent px-2 py-1.5 text-sm dark:border-neutral-700" aria-label="From year" inputMode="numeric" maxLength={4} placeholder="from" value={yearFrom} onChange={(e) => setYearFrom(e.target.value.replace(/\D/g, ""))} />
        <input className="w-20 rounded-lg border border-neutral-300 bg-transparent px-2 py-1.5 text-sm dark:border-neutral-700" aria-label="To year" inputMode="numeric" maxLength={4} placeholder="to" value={yearTo} onChange={(e) => setYearTo(e.target.value.replace(/\D/g, ""))} />
        <select className="rounded-lg border bg-transparent p-1.5 text-sm" aria-label="Minimum papers per topic" value={minimum} onChange={(e) => setMinimum(e.target.value)}>
          {["1","2","3","5","10"].map(n => <option key={n} value={n}>{n}+ papers</option>)}
        </select>
        <button className="settings-button" disabled={!canStart} onClick={() => action("build")}>Refresh map</button>
        <button className="settings-button" disabled={!canStart || !models.data?.selection_scope || !map.data?.scope_papers || map.isError || node.isError} onClick={() => action("extract")}>Extract findings</button>
        {job?.running && job.kind === "findings" && (
          <button className="settings-button" disabled={busy} onClick={() => action("cancel")}>Stop</button>
        )}
        <button className="ml-auto text-sm underline" disabled={busy || map.isError} onClick={() => action("json")}>Export JSON</button>
        <button className="text-sm underline" disabled={busy || map.isError} onClick={() => action("csv")}>CSV</button>
        {focus && <button className="text-sm underline" onClick={() => setFocus("")}>Clear focus</button>}
        {view !== initialView && <button className="text-sm underline" onClick={() => setView(initialView)}>Reset view</button>}
      </div>

      {job?.message && (
        <p role="status" className="rounded-lg border px-3 py-2 text-sm">
          {job.message} {job.total > 0 && `(${job.done}/${job.total})`}
        </p>
      )}
      {(error || job?.error || map.error || node.error || status.error) && <p role="alert" className="text-sm text-red-600">{error || job?.error || map.error?.message || node.error?.message || status.error?.message}</p>}
      {status.data && (
        <p className="text-xs text-neutral-500">
          {String(status.data.library_papers ?? 0)} library papers · {String(status.data.mapped_papers ?? 0)} mapped · {String(status.data.findings ?? 0)} findings
          {Boolean(status.data.needs_refresh) && " · map needs refresh"}
        </p>
      )}

      <div className="flex min-h-96 flex-1 flex-col gap-3 lg:flex-row">
        <div className="min-w-0 flex-1 rounded-xl border border-neutral-200 dark:border-neutral-800">
          {map.isLoading && <p className="p-4 text-sm text-neutral-500">Loading map…</p>}
          {map.data && !map.data.nodes.length && <p className="p-4 text-sm">{map.data.scope_papers ? "No topics meet the minimum paper count. Try a lower minimum." : "No papers in this view. Check the filters or refresh the map after indexing papers."}</p>}
          {!!map.data?.nodes.length && (
            <svg
              className="h-full w-full touch-none select-none"
              viewBox={`${view.x} ${view.y} ${view.w} ${view.h}`}
              onWheel={(e) => {
                const f = e.deltaY > 0 ? 1.1 : 0.9;
                setView(v => v.w * f < 180 || v.w * f > 2000 ? v : ({
                  x: v.x + v.w * (1 - f) / 2, y: v.y + v.h * (1 - f) / 2, w: v.w * f, h: v.h * f,
                }));
              }}
              onPointerDown={(e) => { drag.current = { x: e.clientX, y: e.clientY, vx: view.x, vy: view.y }; }}
              onPointerMove={(e) => {
                if (!drag.current) return;
                const d = drag.current;
                const scale = e.currentTarget.getScreenCTM()?.a || 1;
                setView((v) => ({ ...v, x: d.vx - (e.clientX - d.x) / scale, y: d.vy - (e.clientY - d.y) / scale }));
              }}
              onPointerUp={() => { drag.current = null; }}
              onPointerLeave={() => { drag.current = null; }}
              onPointerCancel={() => { drag.current = null; }}
            >
              {map.data.edges.map((e) => {
                const a = layout.get(e.source);
                const b = layout.get(e.target);
                if (!a || !b) return null;
                return <line key={e.id} x1={a.x} y1={a.y} x2={b.x} y2={b.y} stroke="currentColor" strokeOpacity={0.25} strokeWidth={Math.min(3, e.weight / 3)} />;
              })}
              {map.data.nodes.map((n) => {
                const p = layout.get(n.id);
                if (!p) return null;
                const isTopic = n.type === "Topic";
                return (
                  <g key={n.id} role="button" tabIndex={0} aria-label={n.title || n.name} className="cursor-pointer" onClick={() => setInspected(n.id)}
                    onKeyDown={e => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); setInspected(n.id); } }}>
                    <title>{n.title || n.name}</title>
                    <circle cx={p.x} cy={p.y} r={isTopic ? 10 + Math.min(10, n.weight) : 6} fill={n.color} fillOpacity={0.85} stroke={inspected === n.id ? "currentColor" : "none"} strokeWidth={3} />
                    <text x={p.x} y={p.y + (isTopic ? 36 : 22)} textAnchor="middle" fontSize={isTopic ? 16 : 13} fill="currentColor">
                      {n.name.length > 34 ? n.name.slice(0, 33) + "…" : n.name}
                    </text>
                  </g>
                );
              })}
            </svg>
          )}
        </div>

        <div className="max-h-64 w-full shrink-0 overflow-y-auto rounded-xl border border-neutral-200 p-3 text-sm dark:border-neutral-800 lg:max-h-none lg:w-96">
          {!inspected && (
            <>
              <h3 className="font-medium">Topics in scope</h3>
              <ul className="mt-2 space-y-1">
                {map.data?.topics.map((t) => (
                  <li key={t.id}>
                    <button className="text-left hover:underline" onClick={() => setInspected(t.id)}>
                      <span className="mr-1 inline-block h-2 w-2 rounded-full" style={{ background: t.color }} />
                      {t.name} <span className="text-neutral-500">({t.paper_count})</span>
                    </button>
                  </li>
                ))}
              </ul>
              {map.data && map.data.gaps.length > 0 && (
                <>
                  <h3 className="mt-4 font-medium">Library coverage gaps</h3>
                  <ul className="mt-1 space-y-1 text-neutral-600 dark:text-neutral-400">
                    {map.data.gaps.map((g) => <li key={g.name}>{g.name} — no shared papers</li>)}
                  </ul>
                </>
              )}
              {map.data && map.data.comparisons.length > 0 && (
                <>
                  <h3 className="mt-4 font-medium">Compare conditions</h3>
                  {map.data.comparisons.map((c, i) => (
                    <p key={i} className="mt-1 text-neutral-600 dark:text-neutral-400">{c.source} → {c.target}: {c.label}</p>
                  ))}
                </>
              )}
            </>
          )}
          {inspected && <button className="mb-2 text-xs underline" onClick={() => setInspected(null)}>← back to map</button>}
          {inspected && node.isLoading && <p role="status">Loading evidence…</p>}
          {inspected && node.data && (
            <>
              <h3 className="font-medium">{node.data.node?.name}</h3>
              <div className="my-2 flex flex-wrap gap-3 text-xs">
                <button className="underline" onClick={() => setFocus(inspected)}>Focus this neighborhood</button>
                {!!node.data.paper_ids?.length && <a className="underline" href={chatLink} onClick={e => follow(e, chatLink)}>Ask evidence agent →</a>}
              </div>
              <p className="text-xs text-neutral-500">{node.data.node?.type === "Paper" ? node.data.node.title : `${node.data.node?.paper_count} papers`}</p>
              {node.data.node?.abstract && <p className="mt-2 text-xs text-neutral-600 dark:text-neutral-400">{String(node.data.node.abstract).slice(0, 400)}…</p>}
              <h4 className="mt-3 font-medium">Source passages</h4>
              <ul className="mt-1 space-y-2">
                {(node.data.passages ?? []).map((p: any, i: number) => (
                  <li key={i} className="rounded-lg border border-neutral-200 p-2 dark:border-neutral-800">
                    <a className="text-xs font-medium underline" href={`/research/paper/${encodeURIComponent(p.paper_id)}/view?page=${p.page_start || 1}`} onClick={e => follow(e, e.currentTarget.getAttribute("href")!)}>
                      @{p.citation_key} · {p.section_name}{p.page_start ? ` · p. ${p.page_start}` : ""}
                    </a>
                    <p className="mt-1 text-xs text-neutral-600 dark:text-neutral-400">“{p.quote}”</p>
                  </li>
                ))}
              </ul>
              {(node.data.claims ?? []).length > 0 && (
                <>
                  <h4 className="mt-3 font-medium">Findings (model interpretations)</h4>
                  <ul className="mt-1 space-y-2">
                    {(node.data.claims ?? []).map((c: any, i: number) => (
                      <li key={i} className="rounded-lg border border-neutral-200 p-2 dark:border-neutral-800">
                        <p className="text-xs font-medium">{c.source} <span className="text-blue-600">{c.relation}</span> {c.target}</p>
                        <p className="mt-1 text-xs text-neutral-600 dark:text-neutral-400">“{c.quote}”</p>
                        {c.conditions && <p className="mt-1 text-xs italic text-neutral-500">conditions: {c.conditions}</p>}
                        <p className="mt-1 text-xs text-neutral-500">@{c.citation_key} · {c.model}</p>
                      </li>
                    ))}
                  </ul>
                </>
              )}
              {(node.data.related ?? []).length > 0 && (
                <>
                  <h4 className="mt-3 font-medium">Related reading</h4>
                  <ul className="mt-1 space-y-1">
                    {node.data.related.map((r: any) => (
                      <li key={r.id}>
                        <button className="text-left text-xs hover:underline" onClick={() => setInspected(r.id)}>{r.name} — {r.shared_topics?.join(", ")}</button>
                      </li>
                    ))}
                  </ul>
                </>
              )}
            </>
          )}
        </div>
      </div>
    </div>
  );
}
