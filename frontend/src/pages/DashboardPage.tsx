import { useQuery } from "@tanstack/react-query";
import { searchShortcut } from "../components/CommandPalette";
import ModuleIcon from "../components/ModuleIcon";
import { api } from "../api";
import type { MouseEvent, ReactNode } from "react";
import type { Manuscript, SessionSummary } from "../types";

export interface DashboardData {
  manuscript_count: number;
  in_progress_count: number;
  published_count: number;
  active_sub_count: number;
  total_subs: number;
  journal_count: number;
  rag_paper_count: number;
  rag_chunk_count: number;
  chat_session_count: number;
  manuscripts: Manuscript[];
  active_subs: { id: string; manuscript_title: string; journal_name: string; current_state: string; days_elapsed: number }[];
  chat_sessions: SessionSummary[];
  recent_findings: { memory_id: string; content: string; memory_type: string }[];
  recent_notes: { id: string; title: string; preview: string }[];
  warnings: string[];
}
export type FollowLink = (event: MouseEvent<HTMLAnchorElement>, href: string) => void;
export function greeting(hour: number) {
  return hour < 5 ? "Still up" : hour < 12 ? "Good morning" : hour < 18 ? "Good afternoon" : hour < 22 ? "Good evening" : "Late one";
}
const stateTone = (state: string) => state.includes("reject") ? "danger" : state.includes("revision") || state === "revising" ? "warn" : ["accepted", "published", "proofs"].includes(state) ? "data" : "signal";

// Screen composition and labels from GitHub main@4e97651 dashboard.html.
// Greeting is intentionally not hardcoded to the original author's name.
export function DashboardContent({ data: d, follow, openSearch, date = new Date() }: { data: DashboardData; follow: FollowLink; openSearch: () => void; date?: Date }) {
  const link = (href: string, content: ReactNode, className = "") => <a href={href} onClick={(e) => follow(e, href)} className={className}>{content}</a>;
  const shortcut = (href: string, label: string, primary = false) =>
    link(href, <><ModuleIcon name={href} size={14} />{label}</>, primary ? "home-toolbar home-signal" : "home-toolbar");
  const chip = (state: string) => <span className="home-chip" data-tone={stateTone(state)}>{state.replaceAll("_", " ")}</span>;
  const first = d.active_subs[0], manuscript = d.manuscripts.find(m => !m.is_published);
  const atJournal = (state: string) => ["submitted","under_review","resubmitted"].includes(state);
  const panel = (heading: string, action: ReactNode, content: ReactNode) => <section className="home-tile home-flush">
    <div className="home-panel-heading"><h2>{heading}</h2>{action}</div>{content}</section>;
  return <div className="dashboard-page h-full overflow-y-auto px-4 pb-10 pt-6 sm:px-6 lg:px-8">
    <div className="mx-auto max-w-[1480px]">
      <header className="mb-5 flex flex-wrap items-end justify-between gap-4">
        <div><p className="settings-eyebrow !mt-0">Dashboard</p><h1 className="text-3xl leading-tight sm:text-4xl">{greeting(date.getHours())}</h1>
          <p className="settings-muted mt-2 text-sm">{date.toLocaleDateString(undefined, { weekday: "long", month: "long", day: "numeric" })} · {d.rag_paper_count} papers indexed · {d.in_progress_count} manuscript{d.in_progress_count === 1 ? "" : "s"} in progress · {d.published_count} published</p></div>
        <div className="flex flex-wrap gap-2">{shortcut("/research/upload", "Add papers")}{shortcut("/write", "Open the bench", true)}</div>
      </header>
      {!!d.warnings.length && <div role="alert" className="home-tile mb-5 text-sm" style={{ borderColor: "var(--warn)" }}>Some dashboard sections are unavailable. {d.warnings.join(" ")}</div>}
      <div className="space-y-5">
        <div className="grid grid-cols-12 gap-5">
          <section className="home-focus col-span-12 flex flex-col xl:col-span-5">
            {first ? <>
              <div className="home-eyebrow">{atJournal(first.current_state) ? "Waiting on a journal" : "Active submission"}</div>
              {link(`/submissions/${encodeURIComponent(first.id)}`, first.manuscript_title, "home-focus-title")}
              <p className="mt-3 text-sm opacity-70">{first.journal_name}</p>
              <div className="mt-auto flex gap-2 pt-5">{chip(first.current_state)}<span className="home-chip" data-tone={first.days_elapsed > 60 ? "warn" : undefined}>day {first.days_elapsed}</span></div>
            </> : manuscript ? <>
              <div className="home-eyebrow">Most recent manuscript</div>
              {link(`/manuscripts/${encodeURIComponent(manuscript.id)}/edit`, manuscript.title, "home-focus-title")}
              <p className="mt-3 text-sm opacity-70">Started {manuscript.created_at?.slice(0, 10)}</p>
              <div className="mt-auto pt-5">{link(`/recommend?ms=${encodeURIComponent(manuscript.id)}`, "find a journal →", "home-chip")}</div>
            </> : d.published_count ? <>
              <div className="home-eyebrow">Published manuscripts</div>
              {link("/publications", "View published papers", "home-focus-title")}
              <div className="mt-auto pt-5">{link("/manuscripts/new", "new manuscript →", "home-chip")}</div>
            </> : <>
              <div className="home-eyebrow">Nothing in flight</div>
              <h2 className="home-focus-title">A clean bench.<br />Start something.</h2>
              <div className="mt-auto flex flex-wrap gap-2 pt-5">{link("/write", "new draft →", "home-chip")}{link("/research/upload", "add papers →", "home-chip")}</div>
            </>}
          </section>
          <div className="col-span-12 grid grid-cols-2 content-start gap-5 sm:grid-cols-4 xl:col-span-7">
            {([
              ["Papers", d.rag_paper_count, `${d.rag_chunk_count.toLocaleString()} chunks`, "/research/search"],
              ["Manuscripts", d.manuscript_count, `${d.in_progress_count} in progress · ${d.published_count} published`, "/manuscripts"],
              ["Submissions", d.total_subs, `${d.active_sub_count} active`, "/submissions?tab=all"],
              ["Journals", d.journal_count, "in the shortlist", "/journals"],
            ] as const).map(([label, value, note, href]) => <a key={label} className="home-tile home-hover" href={href} onClick={(e) => follow(e, href)}>
              <div className="home-eyebrow">{label}</div><div className="home-stat">{value.toLocaleString()}</div><div className="settings-muted mt-2 font-mono text-[11px]">{note}</div>
            </a>)}
            <div className="home-tile col-span-2 flex flex-wrap items-center gap-2 !p-3 sm:col-span-4">
              <span className="home-eyebrow mr-1">Jump to</span>
              {shortcut("/research/chat", "Chat with papers")}{shortcut("/write", "Write")}
              {shortcut("/research/style?tab=phrases", "Phrase bank")}{shortcut("/research/graph", "Graph")}
              <button className="home-toolbar ml-auto" aria-haspopup="dialog" onClick={openSearch}><ModuleIcon name="Search" size={14} />Search everything <kbd>{searchShortcut}</kbd></button>
            </div>
          </div>
        </div>
        <div className="grid grid-cols-12 gap-5">
          <div className="col-span-12 lg:col-span-7">{panel(d.active_subs.some(s => s.current_state !== "under_review") ? "Active submissions" : "Out for review", link("/submissions", "all submissions →"), d.active_subs.length
            ? d.active_subs.map((s) => <a key={s.id} className="home-row flex items-center gap-4" href={`/submissions/${encodeURIComponent(s.id)}`} onClick={(e) => follow(e, `/submissions/${encodeURIComponent(s.id)}`)}>
              <div className="min-w-0 flex-1"><div className="truncate text-sm">{s.manuscript_title}</div><p className="settings-muted mt-1 truncate text-xs">{s.journal_name}</p></div>
              {chip(s.current_state)}<div className="w-12 shrink-0 text-right font-mono"><div style={{ color: s.days_elapsed > 60 ? "var(--warn)" : undefined }}>{s.days_elapsed}</div><div className="settings-muted text-[9px]">DAYS</div></div>
            </a>) : <p className="home-empty">No active submissions. {manuscript && link("/recommend", "Find a journal →")}</p>)}</div>
          <div className="col-span-12 lg:col-span-5">{panel("Research memory", link("/research/memory", "all →"), d.recent_findings.length
            ? <div className="space-y-4 p-5">{d.recent_findings.map((f) => <div key={f.memory_id} className="flex gap-3"><span className="home-chip h-fit shrink-0" data-tone={f.memory_type === "finding" ? "data" : "signal"}>{(f.memory_type || "note").slice(0, 4)}</span><p className="settings-muted line-clamp-3 text-[13px] leading-relaxed">{f.content}</p></div>)}</div>
            : <p className="home-empty">Nothing retained yet. It fills as you {link("/research/chat", "chat with your papers")}.</p>)}</div>
        </div>
        <div className="grid gap-5 lg:grid-cols-3">
          {panel("Manuscripts", link("/manuscripts/new", "new +"), d.manuscripts.length ? d.manuscripts.slice(0, 5).map((m) =>
            <a key={m.id} className="home-row block" href={`/manuscripts/${encodeURIComponent(m.id)}/edit`} onClick={(e) => follow(e, `/manuscripts/${encodeURIComponent(m.id)}/edit`)}>
              <p className="line-clamp-2 text-sm">{m.title}</p><p className="settings-muted mt-1 font-mono text-[11px]">{m.created_at?.slice(0, 10)} · {m.is_published ? "Published" : "In progress"}</p>
            </a>) : <p className="home-empty">{link("/manuscripts/new", "Create your first →")}</p>)}
          {panel("Conversations", <span className="font-mono">{d.chat_session_count}</span>, d.chat_sessions.length ? d.chat_sessions.map((s) =>
            <a key={s.session_id} className="home-row block" href={`/research/chat?session=${encodeURIComponent(s.session_id)}`} onClick={(e) => follow(e, `/research/chat?session=${encodeURIComponent(s.session_id)}`)}>
              <p className="truncate text-sm">{s.title || "Untitled"}</p><p className="settings-muted mt-1 font-mono text-[11px]">{s.agent_id || "chat"} · {s.turn_count || 0} turns</p>
            </a>) : <p className="home-empty">{link("/research/chat", "Ask your library something →")}</p>)}
          {panel("Notes", link("/research/notes", "all →"), d.recent_notes.length ? d.recent_notes.map((n) =>
            <a key={n.id} className="home-row block" href={`/research/notes?note=${encodeURIComponent(n.id)}`} onClick={(e) => follow(e, `/research/notes?note=${encodeURIComponent(n.id)}`)}>
              <p className="text-sm">{n.title}</p><p className="settings-muted mt-1 line-clamp-2 text-xs leading-relaxed">{n.preview}</p>
            </a>) : <p className="home-empty">Saved answers land here.</p>)}
        </div>
      </div>
    </div>
  </div>;
}

export default function DashboardPage({ follow, openSearch }: { follow: FollowLink; openSearch: () => void }) {
  const query = useQuery({ queryKey: ["dashboard"], queryFn: () => api<DashboardData>("/dashboard") });
  if (query.isPending) return <p role="status" className="p-6">Loading your dashboard…</p>;
  if (query.isError) return <div role="alert" className="p-6"><h1 className="text-2xl">Dashboard unavailable</h1><p className="my-3">{String(query.error)}</p><button className="settings-button" onClick={() => void query.refetch()}>Retry</button></div>;
  return <DashboardContent data={query.data} follow={follow} openSearch={openSearch} />;
}
