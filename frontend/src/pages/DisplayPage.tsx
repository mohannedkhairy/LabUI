import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { api } from "../api";

interface DisplayData {
  now: number;
  knowledge: { papers?: number; findings?: number; topics?: number; checked_chunks?: number };
  job: { running: boolean; message: string };
  sweep: { remaining: number; rate_per_hour: number; eta_seconds: number | null };
  recent: { source: string; target: string; relation: string; quote: string; title: string; year: number | null }[];
  lab: { open_tasks: number; overdue: number; planned: number; running: number; equipment_count: number; equipment_attention: number };
}
export default function DisplayPage({ onExit }: { onExit: () => void }) {
  const [clock, setClock] = useState(() => new Date());
  const [index, setIndex] = useState(0);
  const [fullscreenError, setFullscreenError] = useState("");
  const data = useQuery({ queryKey: ["display"], queryFn: () => api<DisplayData>("/display"), refetchInterval: 15000 });
  useEffect(() => {
    const clock = setInterval(() => setClock(new Date()), 1000);
    const rotate = setInterval(() => setIndex((i) => i + 1), 18000);
    return () => { clearInterval(clock); clearInterval(rotate); };
  }, []);
  const d = data.data;
  const claim = d?.recent.length ? d.recent[index % d.recent.length] : null;
  return <div className="h-screen overflow-y-auto bg-neutral-950 p-8 text-neutral-100">
    <header className="flex flex-wrap justify-between gap-4">
      <div><p className="text-sm uppercase tracking-[0.3em] text-neutral-500">LabUI · Research in motion</p>
        <h1 className="mt-2 text-5xl font-light tabular-nums">{clock.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}</h1>
        <p className="mt-1 text-neutral-400">{clock.toLocaleDateString([], { weekday: "long", month: "long", day: "numeric" })}</p></div>
      <div className="flex items-start gap-4 text-sm text-neutral-400">
        <button onClick={async () => {
          try {
            if (document.fullscreenElement) await document.exitFullscreen();
            else await document.documentElement.requestFullscreen();
          } catch { setFullscreenError("Fullscreen is unavailable in this window."); }
        }}>Fullscreen</button>
        <button onClick={onExit}>Exit display</button>
      </div>
    </header>
    {fullscreenError && <p className="mt-3 text-sm text-amber-300">{fullscreenError}</p>}
    {data.error && <p className="mt-4 text-amber-300">Connection interrupted — showing the last available data.</p>}
    {!d && !data.error && <p className="mt-8 text-neutral-500">Loading lab display…</p>}
    {d && <>
      <section className="mt-8 grid grid-cols-2 gap-4 lg:grid-cols-4">
        {[[d.knowledge.papers ?? 0, "mapped papers"], [d.knowledge.findings ?? 0, "evidence-backed findings"], [d.lab.open_tasks, "open tasks"], [d.lab.equipment_attention, "equipment needing attention"]].map(([value, label]) =>
          <div key={label} className="rounded-2xl border border-neutral-800 p-5"><p className="text-4xl font-light tabular-nums">{Number(value).toLocaleString()}</p><p className="mt-2 text-sm text-neutral-500">{label}</p></div>)}
      </section>
      <section className="mt-8 min-h-64 rounded-2xl border border-neutral-800 p-8" aria-live="polite">
        <p className="text-xs uppercase tracking-[0.25em] text-blue-400">From the evidence</p>
        {claim ? <>
          <h2 className="mt-5 text-2xl font-light lg:text-4xl">{claim.source} <span className="text-blue-400">{claim.relation}</span> {claim.target}</h2>
          <blockquote className="mt-6 max-w-4xl text-lg leading-relaxed text-neutral-300">“{claim.quote}”</blockquote>
          <p className="mt-4 text-sm text-neutral-500">{claim.title}{claim.year ? ` · ${claim.year}` : ""}</p>
        </> : <p className="mt-8 text-xl text-neutral-500">Findings will appear here as the research map grows.</p>}
      </section>
      <footer className="mt-8 grid gap-4 text-sm text-neutral-400 md:grid-cols-3">
        <p>{d.sweep.remaining.toLocaleString()} passages remaining · {d.sweep.rate_per_hour}/hour{d.sweep.eta_seconds ? ` · ~${Math.ceil(d.sweep.eta_seconds / 3600)}h at current pace` : ""}</p>
        <p>{d.lab.planned} planned / {d.lab.running} running experiments · {d.lab.overdue} overdue tasks</p>
        <p>{d.job.running ? d.job.message || "Research job running" : "No active desktop research job"} · updated {new Date(d.now * 1000).toLocaleTimeString()}</p>
      </footer>
    </>}
  </div>;
}
