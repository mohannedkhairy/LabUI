// remark plugin: turn inline citations like [1] or [2,4] in markdown text
// into clickable buttons. Implemented as a text-node post-pass over mdast:
// only `text` nodes are split, so code, math, and link URLs are untouched.
// The synthetic node carries data.hName/hProperties, which mdast-util-to-hast
// renders as <button type="button" class="labui-cite" data-ns="2,4">[2,4]</button>;
// Markdown.tsx overrides `button` to render the React citation button.

interface MdNode {
  type: string;
  value?: string;
  children?: MdNode[];
  data?: { hName?: string; hProperties?: Record<string, unknown> };
}

const CITE_RE = /\[(\d{1,3}(?:\s*[,–-]\s*\d{1,3})*)\]/g;

/** Parse "1", "2,4", "1–3", "1,3-5" → number list; null if not a clean group. */
function parseNs(group: string): number[] | null {
  const ns: number[] = [];
  for (const part of group.split(",")) {
    const range = part.match(/^\s*(\d{1,3})\s*[–-]\s*(\d{1,3})\s*$/);
    if (range) {
      const a = Number(range[1]);
      const b = Number(range[2]);
      if (a < 1 || b < a || b - a > 32) return null; // absurd span — leave as text
      for (let k = a; k <= b; k++) ns.push(k);
    } else {
      const n = Number(part.trim());
      if (n < 1 || !Number.isFinite(n)) return null;
      ns.push(n);
    }
  }
  return ns;
}

function splitText(value: string): MdNode[] {
  const out: MdNode[] = [];
  let last = 0;
  for (const m of value.matchAll(CITE_RE)) {
    const ns = parseNs(m[1]);
    if (!ns) continue;
    const index = m.index ?? 0;
    if (index > last) out.push({ type: "text", value: value.slice(last, index) });
    out.push({
      type: "citation",
      data: {
        hName: "button",
        hProperties: {
          type: "button",
          className: "labui-cite",
          "data-ns": ns.join(","),
        },
      },
      children: [{ type: "text", value: m[0] }],
    });
    last = index + m[0].length;
  }
  if (last === 0) return [{ type: "text", value }];
  if (last < value.length) out.push({ type: "text", value: value.slice(last) });
  return out;
}

function transform(node: MdNode): void {
  if (!node.children) return;
  // Never rewrite inside code or math.
  if (
    node.type === "link" ||
    node.type === "linkReference" ||
    node.type === "code" ||
    node.type === "inlineCode" ||
    node.type === "math" ||
    node.type === "inlineMath"
  ) {
    return;
  }
  const out: MdNode[] = [];
  for (const child of node.children) {
    if (child.type === "text" && typeof child.value === "string") {
      out.push(...splitText(child.value));
    } else {
      transform(child);
      out.push(child);
    }
  }
  node.children = out;
}

export function remarkCitations() {
  return (tree: unknown) => {
    transform(tree as MdNode);
  };
}