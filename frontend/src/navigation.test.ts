import { describe, expect, it } from "vitest";
import { NAV, resolveRoute } from "./navigation";
import reference from "./reference/webui.json";

describe("workspace navigation", () => {
  it("keeps library and publishing out of Lab", () => {
    expect(NAV.Lab.map((i) => i.id)).toEqual(["overview", "plan", "plan", "plan", "equipment"]);
    expect(NAV["Research & AI"].some((i) => i.id === "library")).toBe(true);
    expect(NAV["Writing & Publishing"].some((i) => i.id === "submissions")).toBe(true);
    expect(Object.values(NAV).flat().some((i) => i.id === "display")).toBe(false);
  });
  it("resolves every link to its owner and active label", () => {
    for (const [workspace, items] of Object.entries(NAV)) for (const item of items)
      expect(resolveRoute(item.href)).toEqual({ page: item.id, workspace, label: item.label });
  });
  it("preserves direct planner and note links", () => {
    expect(resolveRoute("/plan?open=experiment:exp_123").workspace).toBe("Lab");
    expect(resolveRoute("/research/notes?note=abc").page).toBe("notes");
    expect(resolveRoute("/library").workspace).toBe("Research & AI");
    expect(resolveRoute("/submissions").workspace).toBe("Writing & Publishing");
  });
  it("opens the paper reader and original split-review tool", () => {
    expect(resolveRoute("/research/paper/paper_a/view?page=3")).toEqual({ page: "reader", workspace: "Research & AI", label: "Library" });
    expect(resolveRoute("/review?paper_id=paper_a")).toEqual({ page: "review", workspace: "Research & AI", label: "Paper review" });
  });
  it("provides the GitHub dashboard and global display/settings", () => {
    expect(resolveRoute("/").page).toBe("dashboard");
    expect(resolveRoute("/dashboard").page).toBe("dashboard");
    expect(resolveRoute("/display").page).toBe("display");
    expect(resolveRoute("/settings").page).toBe("settings");
  });
  it("preserves dashboard detail destinations and does not misroute unknown links to Calendar", () => {
    expect(resolveRoute("/submissions/fixture").page).toBe("submissions");
    expect(resolveRoute("/journals").page).toBe("submissions");
    expect(resolveRoute("/publications").label).toBe("Published papers");
    expect(resolveRoute("/write/wp_123").page).toBe("writing");
    expect(resolveRoute("/broken-link").page).toBe("missing");
    expect(resolveRoute("/spaces/lab").page).toBe("overview");
    expect(resolveRoute("/research/upload")).toEqual({ page: "upload", workspace: "Research & AI", label: "Add papers" });
    for (const href of ["/manuscripts", "/manuscripts/new", "/manuscripts/wp.fixture/edit"])
      expect(resolveRoute(href)).toEqual({ page: "manuscripts", workspace: "Writing & Publishing", label: "Manuscripts" });
    expect(resolveRoute("/research/memory").page).toBe("memory");
    expect(resolveRoute("/research/style?tab=phrases")).toEqual({ page:"style", workspace:"Writing & Publishing", label:"Writing style" });
  });
  it("matches the original web UI labels, destinations and ownership for implemented tools", () => {
    for (const [workspace, items] of Object.entries(NAV)) {
      const original = reference.workspaces.find((w) => w.name === workspace);
      expect(original, workspace).toBeDefined();
      for (const item of items)
        expect(original!.nav.some((entry) => entry.label === item.label && entry.href === item.href),
          `${workspace}: ${item.label} → ${item.href}`).toBe(true);
    }
  });
  it("opens each workspace at its Overview and covers all original destinations", () => {
    const items = Object.values(NAV).flat();
    expect(items).toHaveLength(23);
    for (const original of reference.workspaces) {
      const { workspace, page } = resolveRoute(original.home);
      expect(page).toBe("overview");
      expect(NAV[workspace][0].href).toBe(original.home);
      expect(NAV[workspace].map(i => i.href)).toEqual(original.nav.map(i => i.href));
      for (const action of [original.primary, original.secondary])
        expect(resolveRoute(action.href).workspace).toBe(workspace);
    }
  });
});
