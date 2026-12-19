import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { DashboardContent, greeting, type DashboardData } from "./DashboardPage";
import reference from "../reference/github-ui.json";

const empty: DashboardData = {
  manuscript_count: 0, in_progress_count: 0, published_count: 0, active_sub_count: 0, total_subs: 0, journal_count: 0,
  rag_paper_count: 0, rag_chunk_count: 0, chat_session_count: 0,
  manuscripts: [], active_subs: [], chat_sessions: [], recent_findings: [], recent_notes: [], warnings: [],
};
const render = (data: DashboardData) => renderToStaticMarkup(createElement(DashboardContent, {
  data, follow: () => {}, openSearch: () => {}, date: new Date(2026, 11, 10, 10),
}));
describe("pinned GitHub dashboard fidelity", () => {
  it("restores source panels/counters and honest fresh-workspace empty states", () => {
    const html = render(empty);
    for (const label of [...reference.dashboard_sections, ...reference.dashboard_counters, "Nothing in flight", "A clean bench.", "Saved answers land here."])
      expect(html).toContain(label);
    expect(html).not.toContain("Mohanned");
    expect(html).toContain("0 papers indexed");
    expect(html).toContain('href="/research/upload"');
    expect(html).toContain('href="/research/style?tab=phrases"');
    expect(html).toMatch(/aria-haspopup="dialog">.*?#search".*?<\/svg>Search everything/);
  });
  it("prioritizes active submissions and renders escaped real-record links", () => {
    const html = render({
      ...empty, active_sub_count: 1, total_subs: 1, manuscript_count: 1, in_progress_count: 1,
      active_subs: [{ id: "fixture-sub", manuscript_title: "<script>unsafe</script>", journal_name: "Fixture journal", current_state: "under_review", days_elapsed: 70 }],
      chat_sessions: [{ session_id: "fixture-session", title: "Saved conversation", agent_id: "chat", created_at: 1, updated_at: 1, turn_count: 2 }],
      recent_notes: [{ id: "fixture-note", title: "Saved note", preview: "Note body." }],
    });
    expect(html).toContain("Waiting on a journal");
    expect(html).toContain('href="/submissions/fixture-sub"');
    expect(html).toContain("&lt;script&gt;unsafe&lt;/script&gt;");
    expect(html).not.toContain("<script>unsafe");
    expect(html).toContain('href="/research/chat?session=fixture-session"');
    expect(html).toContain('href="/research/notes?note=fixture-note"');
  });
  it("shows partial-data failures instead of claiming an empty healthy dashboard", () => {
    expect(render({ ...empty, warnings: ["Notes could not be loaded."] })).toContain('role="alert"');
  });
  it("preserves all source time-aware greetings without a hardcoded user name", () => {
    expect([1, 8, 15, 20, 23].map(greeting)).toEqual(["Still up", "Good morning", "Good afternoon", "Good evening", "Late one"]);
  });
});

it("counts manuscripts independently of attempts and directs recommendations to unfinished work", () => {
  const row = {
    id:"finished", title:"Published paper", abstract:"", principal_claim:"", abstract_format:null,
    techniques_json:"[]", figures_json:"[]", bibtex_key:null, created_at:"2026-12-01", updated_at:"2026-12-01",
    is_published:1 as const,
  };
  const mixed = render({ ...empty, manuscript_count:2, in_progress_count:1, published_count:1, total_subs:5,
    manuscripts:[row, { ...row, id:"draft", title:"Draft", is_published:0 }] });
  expect(mixed).toContain("1 manuscript in progress · 1 published");
  expect(mixed).toContain('href="/recommend?ms=draft"');
  expect(mixed).not.toContain("/recommend?ms=finished");
  const complete = render({ ...empty, manuscript_count:1, published_count:1, manuscripts:[row] });
  expect(complete).toContain('href="/publications"');
  expect(complete).toContain("0 manuscripts in progress · 1 published");
  expect(complete).not.toContain("/recommend");
  expect(complete).not.toContain("A clean bench.");
});

it("distinguishes an open drafting attempt from peer review", () => {
  const html = render({ ...empty, active_sub_count:1, total_subs:1, manuscript_count:1, in_progress_count:1,
    active_subs:[{ id:"s", manuscript_title:"Draft", journal_name:"Journal", current_state:"drafting", days_elapsed:1 }] });
  expect(html).toContain("Active submissions");
  expect(html).not.toContain("Waiting on a journal");
  expect(html).not.toContain("1 in review");
});
