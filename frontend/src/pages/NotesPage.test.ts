import { describe, expect, it } from "vitest";
import { splitNote } from "./NotesPage";
describe("notes file/editor boundary", () => {
  it("removes stored frontmatter and the matching generated heading once", () => {
    expect(splitNote("---\ntitle: Test\nexperiment: exp_001\n---\n\n# Test\n\nBody.\n")).toEqual({ title: "Test", body: "Body.\n" });
  });
  it("preserves a real content heading that differs from the stored title", () => {
    expect(splitNote("---\ntitle: Notebook\n---\n\n# Experiment\n\nBody")).toEqual({ title: "Notebook", body: "# Experiment\n\nBody" });
  });
  it("recovers a title from a legacy heading-only note", () => {
    expect(splitNote("# Legacy\n\nBody")).toEqual({ title: "Legacy", body: "Body" });
  });
  it("does not discard a malformed frontmatter block", () => {
    expect(splitNote("---\ntitle: not closed")).toEqual({ title: "", body: "---\ntitle: not closed" });
  });
});
