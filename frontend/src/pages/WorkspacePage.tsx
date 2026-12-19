import type { ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import { api, type ReadyResponse } from "../api";
import type { Workspace } from "../navigation";
import ModuleIcon from "../components/ModuleIcon";
import { workspaces } from "../reference/webui.json";
import type { FollowLink } from "./DashboardPage";
import { ScoutOverview } from "./ScoutPage";

type RecordTitle = { id: string; title: string };
interface Lab {
  space: "lab";
  open_tasks: number; overdue: number; planned: number; running: number;
  equipment_count: number; equipment_attention: number;
  tasks: (RecordTitle & { due_date: string | null; overdue: number; priority: string; manuscript_title: string | null })[];
  preparation: { id: string; name: string; scheduled_for: string | null; equipment: string | null; status: string; manuscript_title: string | null }[];
  results: { id: string; name: string; ran_on: string | null; has_results: number; manuscript_title: string | null }[];
}
interface Research {
  space: "research";
  paper_count: number; session_count: number; memory_count: number;
  agents: { id: string; name: string; description: string }[];
  sessions: { session_id: string; title: string; agent_id: string; turn_count: number }[];
  findings: { memory_type: string; content: string }[];
}
interface Writing {
  space: "writing";
  project_count: number; manuscript_count: number; in_progress_count: number; active_count: number; published_count: number;
  projects: (RecordTitle & { section_count: number })[];
  manuscripts: (RecordTitle & { is_published: 0 | 1 })[];
  submissions: (RecordTitle & { journal_name: string; state_label: string })[];
}
export type Overview = Lab | Research | Writing;
type PageProps = { workspace: Workspace; follow: FollowLink };
const tasks = "/plan?view=board&kind=task";
const experiments = "/plan?view=list&kind=experiment";
const encode = encodeURIComponent;
const plural = (count: number, noun: string) => `${count} ${noun}${count === 1 ? "" : "s"}`;

export default function WorkspacePage({ workspace, follow }: PageProps) {
  const space = workspaces.find(w => w.name === workspace)!;
  const ready = useQuery({ queryKey: ["ready"], queryFn: () => api<ReadyResponse>("/ready") });
  const overview = useQuery({
    queryKey: ["workspace", space.id], queryFn: () => api<Overview>(`/workspaces/${space.id}`),
    gcTime: 0, retry: false,
  });
  return <WorkspaceContent workspace={workspace} follow={follow} writable={ready.data?.allow_writes === true}
    data={overview.data} failed={overview.isError} retry={() => void overview.refetch()}
    scout={<ScoutOverview follow={follow} />} />;
}

export function WorkspaceContent({ workspace, follow, writable, data, failed, retry, scout }: PageProps & {
  writable: boolean; data?: Overview; failed?: boolean; retry: () => void; scout?: ReactNode;
}) {
  const space = workspaces.find(w => w.name === workspace)!;
  const link = (href: string, text: ReactNode, className = "") =>
    <a key={href} href={href} className={className} onClick={e => follow(e, href)}>{text}</a>;
  const action = ({ href, label }: typeof space.primary, primary = false) => {
    const classes = primary ? "home-toolbar home-signal" : "home-toolbar";
    const content = <><ModuleIcon name={href} size={14} />{label}</>;
    return !writable && (space.id === "lab" || !primary)
      ? <button className={classes} disabled title="Requires write access">{content}</button>
      : link(href, content, classes);
  };
  const stat = (href: string, label: string, count: number, note: string, warning = false) =>
    <a href={href} className="home-tile home-hover" onClick={e => follow(e, href)}>
      <div className="home-eyebrow">{label}</div><div className="space-stat-value">{count}</div>
      <div className="space-meta" data-warning={warning}>{note}</div>
    </a>;
  const panel = (title: string, href: string, label: string, children: ReactNode) =>
    <section className="home-tile home-flush">
      <div className="home-panel-heading"><h2>{title}</h2>{link(href, label + " →")}</div>{children}
    </section>;
  const empty = (text: string, href?: string, label?: string) =>
    <div className="home-empty">{text} {href && link(href, label + " →")}</div>;
  const row = (href: string, title: string, meta?: ReactNode, extra?: ReactNode) =>
    link(href, <><div className="text-sm font-medium">{title}</div>{meta}{extra}</>, "home-row block");
  const chip = (text: string, warn = false) =>
    <span className="home-chip mt-1" data-tone={warn ? "warn" : "signal"}>{text}</span>;

  function lab(d: Lab) {
    return <>
      <div className="space-stats grid grid-cols-2 gap-4 xl:grid-cols-4">
        {stat(tasks, "Open tasks", d.open_tasks, `${d.overdue} overdue`, d.overdue > 0)}
        {stat(experiments, "Planned experiments", d.planned, "Preparation and scheduling")}
        {stat(experiments, "Running experiments", d.running, "Work in progress")}
        {stat("/equipment", "Equipment", d.equipment_count, `${d.equipment_attention} due for action`, d.equipment_attention > 0)}
      </div>
      <div className="grid gap-5 lg:grid-cols-2">
        {panel("Tasks to focus on", tasks, "All tasks", d.tasks.length ? d.tasks.map(t =>
          row("/plan?open=task:" + encode(t.id), t.title,
            <p className="space-meta" data-warning={!!t.overdue}>
              {[t.due_date || "No date set", !!t.overdue && "Overdue", t.manuscript_title].filter(Boolean).join(" · ")}
            </p>, t.priority === "high" && chip("High priority", true)))
          : empty("No open tasks.", writable ? "/plan?new=task" : undefined, "Add a task"))}
        {panel("Experiment preparation", experiments, "All experiments", d.preparation.length ? d.preparation.map(e =>
          row("/plan?open=experiment:" + encode(e.id), e.name,
            <p className="space-meta">{[e.scheduled_for || "Not scheduled", e.equipment].filter(Boolean).join(" · ")}</p>,
            <>{chip(e.status.replaceAll("_", " "), e.status === "in_progress")}
              <p className="space-meta">{e.manuscript_title ? "Manuscript · " + e.manuscript_title : "No manuscript linked"}</p></>))
          : empty("Prepare an experiment with its objective, methods, and equipment.", writable ? "/plan?new=experiment" : undefined, "Start preparation"))}
      </div>
      {!!d.results.length && panel("Recent results", experiments + "&state=closed", "Experiment history", d.results.map(e =>
        row("/plan?open=experiment:" + encode(e.id), e.name,
          <p className="space-meta">{e.ran_on || "Date not recorded"} · {e.has_results ? "Results available" : "Open experiment"}</p>,
          <p className="space-meta">{e.manuscript_title ? "Manuscript · " + e.manuscript_title : "No manuscript linked"}</p>)))}
    </>;
  }

  function research(d: Research) {
    return <>
      <div className="space-stats grid grid-cols-3 gap-4">
        {stat("/library", "Library papers", d.paper_count, "Shared with your writing projects")}
        {stat("/research/chat", "Conversations", d.session_count, "Chat and agent sessions")}
        {stat("/research/memory", "Research memories", d.memory_count, "Findings to build on")}
      </div>
      <section className="home-tile">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div><h2>Work with your research agents</h2><p className="space-meta">Choose a mode, then ask a question across your papers.</p></div>
          {link("/research/chat#agent-select", "All agents →", "home-toolbar")}
        </div>
        <div className="mt-4 grid gap-3 lg:grid-cols-3">{d.agents.map(a => link("/research/chat?agent=" + encode(a.id),
          <><strong>{a.name}</strong><p className="space-meta mt-1">{a.description}</p></>, "space-agent text-sm"))}</div>
      </section>
      {scout}
      <div className="grid gap-5 lg:grid-cols-2">
        {panel("Recent conversations", "/research/chat", "All conversations", d.sessions.length ? d.sessions.map(s =>
          row("/research/chat?session=" + encode(s.session_id), s.title || "Untitled conversation",
            <p className="space-meta">{s.agent_id} · {plural(s.turn_count, "turn")}</p>))
          : empty("", "/research/chat", "Start a conversation with your library"))}
        {panel("Research memory", "/research/memory", "All memories", d.findings.length ? d.findings.map((f, i) =>
          <div key={i} className="home-row"><span className="home-chip">{f.memory_type}</span>
            <p className="mt-2 line-clamp-3 text-sm">{f.content}</p></div>)
          : empty("Findings saved from your research conversations will appear here."))}
      </div>
    </>;
  }

  function writing(d: Writing) {
    return <>
      <div className="space-stats grid grid-cols-3 gap-4">
        {stat("/write", "Writing projects", d.project_count, "Sections, drafts, and citations")}
        {stat("/manuscripts", "Manuscripts", d.manuscript_count, `${d.in_progress_count} in progress · ${d.published_count} published`)}
        {stat("/submissions", "Active submissions", d.active_count, "Across the publication workflow")}
      </div>
      <div className="grid gap-5 lg:grid-cols-2">
        {panel("Your writing projects", "/write", "All projects", d.projects.length ? d.projects.map(p =>
          row("/write/" + encode(p.id), p.title, <p className="space-meta">{plural(p.section_count, "section")} · Type @ to cite your library</p>))
          : empty("Start a project to bring your sections and references together.", writable ? "/write" : undefined, "Create a writing project"))}
        {panel("Publication progress", "/submissions", "All submissions", d.submissions.length ? d.submissions.map(s =>
          row("/submissions/" + encode(s.id), s.title, <p className="space-meta">{s.journal_name}</p>, chip(s.state_label)))
          : d.in_progress_count ? empty("No active submissions.", "/recommend", "Find a journal for a manuscript")
          : d.published_count ? empty("No active submissions.", "/publications", "View published papers")
          : empty("No active submissions."))}
      </div>
      {!!d.manuscripts.length && panel("Recent manuscripts", "/manuscripts", "All manuscripts", d.manuscripts.map(m =>
        row("/manuscripts/" + encode(m.id) + "/edit", m.title, null, chip(m.is_published ? "Published" : "In progress"))))}
      <div className="flex flex-wrap gap-x-6 gap-y-2 text-sm text-[var(--signal-ink)]">
        {link("/publications", plural(d.published_count, "published paper") + " →")}
        {link("/research/style?tab=phrases", "Phrase bank →")}
        {link("/library", "Find a reference in the shared library →")}
      </div>
    </>;
  }

  return <div className="dashboard-page h-full overflow-y-auto px-4 pb-10 pt-6 sm:px-6 lg:px-8">
    <div data-space-overview={space.id} className="mx-auto max-w-[1480px] space-y-5">
      <header className="flex flex-wrap items-end justify-between gap-4">
        <div><h1 className="text-3xl leading-tight sm:text-4xl">{space.name}</h1>
          <p className="settings-muted mt-2 text-sm">{space.description}</p></div>
        <div className="flex flex-wrap gap-2">{action(space.secondary)}{action(space.primary, true)}</div>
      </header>
      {failed ? <div className="home-tile text-sm" role="alert">Workspace overview could not be loaded.{" "}
        <button className="home-toolbar" onClick={retry}>Try again</button></div>
        : !data ? <p role="status">Loading overview…</p>
        : data.space === "lab" ? lab(data) : data.space === "research" ? research(data) : writing(data)}
    </div>
  </div>;
}
