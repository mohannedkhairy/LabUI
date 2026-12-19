// Unit tests for the citation text-node pass.
import { describe, expect, it } from "vitest";
import { remarkCitations } from "./remarkCitations";

interface Node {
  type: string;
  value?: string;
  children?: Node[];
  data?: { hName?: string; hProperties?: Record<string, unknown> };
}

function run(text: string): Node[] {
  const tree: Node = {
    type: "root",
    children: [{ type: "paragraph", children: [{ type: "text", value: text }] }],
  };
  remarkCitations()(tree);
  return tree.children![0].children!;
}

describe("remarkCitations", () => {
  it("converts [n] and [n,m] into button nodes", () => {
    const nodes = run("See [1] and [2,4] for details.");
    expect(nodes.map((n) => n.type)).toEqual([
      "text",
      "citation",
      "text",
      "citation",
      "text",
    ]);
    expect(nodes[1].data?.hName).toBe("button");
    expect(nodes[1].data?.hProperties?.["data-ns"]).toBe("1");
    expect(nodes[3].data?.hProperties?.["data-ns"]).toBe("2,4");
    expect(nodes[1].children?.[0].value).toBe("[1]");
    expect(nodes[3].children?.[0].value).toBe("[2,4]");
  });

  it("expands ranges like the engine's citation extractor", () => {
    const nodes = run("Range [1–3] and mixed [1,3-5].");
    const cites = nodes.filter((n) => n.type === "citation");
    expect(cites[0].data?.hProperties?.["data-ns"]).toBe("1,2,3");
    expect(cites[1].data?.hProperties?.["data-ns"]).toBe("1,3,4,5");
  });

  it("handles spaced ranges and ignores invalid or reversed groups", () => {
    for (const group of ["[1–3]", "[1 – 3]", "[1 - 3]", "[1, 2–3]"]) {
      expect(run(group)[0].data?.hProperties?.["data-ns"]).toBe("1,2,3");
    }
    for (const group of ["[0]", "[3-1]", "[1 2]", "[1-999999999]"]) {
      expect(run(group)[0].type).toBe("text");
    }
  });

  it("leaves non-citation brackets alone", () => {
    const nodes = run("A [note] and [see 1] stay text.");
    expect(nodes).toHaveLength(1);
    expect(nodes[0].type).toBe("text");
  });

  it("does not touch code or math nodes", () => {
    const tree: Node = {
      type: "root",
      children: [
        { type: "inlineCode", value: "[1]" },
        { type: "code", value: "x = [1]" },
        { type: "inlineMath", value: "[1]" },
      ],
    };
    remarkCitations()(tree);
    expect(tree.children!.every((n) => n.type !== "citation")).toBe(true);
    expect(tree.children![0].value).toBe("[1]");
  });

  it("keeps surrounding text intact", () => {
    const nodes = run("[1] start and end [2]");
    expect(nodes[0].type).toBe("citation");
    expect(nodes[1].value).toBe(" start and end ");
    expect(nodes[2].type).toBe("citation");
  });
});