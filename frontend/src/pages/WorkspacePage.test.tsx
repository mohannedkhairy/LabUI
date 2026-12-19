import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { resolveRoute } from "../navigation";
import { workspaces } from "../reference/webui.json";
import { ScoutOverview } from "./ScoutPage";
import { WorkspaceContent, type Overview } from "./WorkspacePage";

const lab = { space: "lab", open_tasks: 0, overdue: 0, planned: 0, running: 0, equipment_count: 0,
  equipment_attention: 0, tasks: [], preparation: [], results: [] } satisfies Overview;
const research = { space: "research", paper_count: 0, session_count: 0, memory_count: 0,
  agents: [], sessions: [], findings: [] } satisfies Overview;
const writing = { space: "writing", project_count: 0, manuscript_count: 0, in_progress_count: 0, active_count: 0,
  published_count: 0, projects: [], manuscripts: [], submissions: [] } satisfies Overview;

function render(data: Overview, writable = true, failed = false) {
  const { workspace } = resolveRoute("/spaces/" + data.space);
  return renderToStaticMarkup(<WorkspaceContent workspace={workspace} writable={writable} data={data}
    follow={() => {}} failed={failed} retry={() => {}} />);
}

describe("workspace overviews", () => {
  it("offers the original quick actions and honest fresh-library states", () => {
    for (const data of [lab, research, writing]) {
      const html = render(data);
      const original = workspaces.find(w => w.id === data.space)!;
      expect(html).toContain(original.description);
      for (const action of [original.primary, original.secondary])
        expect(html).toContain(`href="${action.href}"`);
      expect(html).not.toContain("Recent results");
      expect(html).not.toContain("Recent manuscripts");
    }
    expect(render(lab)).toContain("No open tasks.");
    expect(render(research)).toContain("Start a conversation");
    expect(render(writing)).toContain("No active submissions.");
  });

  it("gates creation in read-only libraries and distinguishes failure from empty", () => {
    expect(render(lab, false)).not.toContain("/plan?new=");
    expect(render(writing, false)).not.toContain("/manuscripts/new");
    expect(render(research, false)).not.toContain("/research/upload");
    expect(render(research, false)).toContain("/research/chat");
    expect(render(lab, true, true)).toContain("Try again");
    expect(render(lab, true, true)).not.toContain("No open tasks.");
  });

  it("links due tasks and completed experiments to their editors and history", () => {
    const html = render({ ...lab, open_tasks: 1, overdue: 1,
      tasks: [{ id: "t1", title: "<Task>", due_date: "2000-01-01", overdue: 1, priority: "high", manuscript_title: "Draft" }],
      results: [{ id: "x1", name: "Trial", ran_on: null, has_results: 1, manuscript_title: "<Study>" }] });
    for (const text of ["1 overdue", "&lt;Task&gt;", "Overdue · Draft", "High priority", "Results available", "Manuscript · &lt;Study&gt;",
      "/plan?open=task:t1", "/plan?open=experiment:x1", "kind=experiment&amp;state=closed"])
      expect(html).toContain(text);
  });

  it("separates agent selection from resuming a conversation", () => {
    const html = render({ ...research, session_count: 1, memory_count: 1,
      sessions: [{ session_id: "abc&x", title: "", turn_count: 1, agent_id: "chat" }],
      agents: ["gaps", "evidence", "matrix"].map(id => ({ id, name: id, description: "Help" })),
      findings: [{ memory_type: "finding", content: "<script>saved</script>" }] });
    for (const id of ["gaps", "evidence", "matrix"]) expect(html).toContain("/research/chat?agent=" + id);
    expect(html).toContain("/research/chat?session=abc%26x");
    expect(html).toContain("Untitled conversation");
    expect(html).toContain("&lt;script&gt;saved");
  });

  it("shows scout coverage and keeps scans disabled in read-only mode", () => {
    const client = new QueryClient();
    client.setQueryData(["ready"], { allow_writes: false });
    client.setQueryData(["scout-status"], { running: false, scheduled: false, total: 1, sources: ["Crossref"],
      latest: { id: 3, status: "partial", new_count: 1, sources: { Crossref: { status: "error" } } } });
    const html = renderToStaticMarkup(<QueryClientProvider client={client}><ScoutOverview follow={() => {}} /></QueryClientProvider>);
    expect(html).toContain("Incomplete coverage");
    expect(html).toContain("Crossref · error");
    expect(html).toContain('href="/research/scout?run_id=3"');
    expect(html).toContain('disabled="">Scan now');
    client.clear();
  });

  it("routes project, manuscript, submission and phrase bank independently", () => {
    const html = render({ ...writing, project_count: 1, manuscript_count: 9, in_progress_count: 7, published_count: 2, active_count: 1,
      projects: [{ id: "wp_1", title: "Draft", section_count: 1 }],
      manuscripts: [{ id: "ms.1", title: "Record", is_published: 1 }],
      submissions: [{ id: "sub_1", title: "Record", journal_name: "Fixture", state_label: "Peer review" }] });
    for (const href of ["/write/wp_1", "/manuscripts/ms.1/edit", "/submissions/sub_1", "/research/style?tab=phrases", "/library"]) {
      expect(html).toContain(`href="${href}"`);
      expect(resolveRoute(href).page).not.toBe("missing");
    }
    expect(html).toContain("7 in progress · 2 published");
    expect(html).toContain("2 published papers");
    expect(html).toContain("1 section ·");
    expect(html).toContain("Peer review");
  });
});
