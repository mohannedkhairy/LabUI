import { useEffect, useState, type MouseEvent } from "react";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import remarkMath from "remark-math";
import rehypeKatex from "rehype-katex";
import { authHeaders } from "../api";
import { paperReaderHref } from "../lib/paperLinks";
import { citationIndex, type Reference } from "../lib/writingCitations";

type Node = { type: string; value?: string; children?: Node[]; url?: string };

export function manuscriptLinks(rows: Reference[], sections: Set<string>) {
  const index = citationIndex(rows);
  function split(value: string) {
    const out: Node[] = [];
    const tokens = /(?<![\p{L}\p{M}\p{N}_.@\\-])@([\p{L}\p{M}\p{N}_-]+)|\[\[\s*([\p{L}\p{M}\p{N}_-]+)(?:\s*\|\s*([^\[\]]+?))?\s*\]\]/gu;
    let last = 0;
    for (const match of value.matchAll(tokens)) {
      const ref = index.get(match[1]);
      const section = match[2];
      if (!ref && !sections.has(section)) continue;
      out.push({ type:"text", value:value.slice(last, match.index) });
      const label = ref ? "[" + ref.n + "]" : match[3] || section;
      const url = ref ? (ref.paper_id ? paperReaderHref(ref.paper_id) : "#ref-" + ref.n) : section + ".md";
      out.push({ type:"link", url, children:[{ type:"text", value:label }] });
      last = match.index + match[0].length;
    }
    out.push({ type:"text", value:value.slice(last) });
    return out;
  }
  function visit(node: Node) {
    if (!node.children || ["link", "linkReference", "code", "inlineCode", "math", "inlineMath"].includes(node.type)) return;
    node.children = node.children.flatMap(child => {
      if (child.type === "text" && child.value) return split(child.value);
      visit(child);
      return [child];
    });
  }
  return () => (tree: unknown) => visit(tree as Node);
}

// Load only registered project URLs. Never put a launch token in Markdown,
// the DOM, or a request to an external image host.
function Figure({ path, alt }: { path: string; alt: string }) {
  const [url, setUrl] = useState("");
  useEffect(() => {
    const controller = new AbortController();
    let blobUrl = "";
    setUrl("");
    void fetch(path, { headers:authHeaders(), signal:controller.signal, redirect:"error" })
      .then(r => r.ok ? r.blob() : null)
      .then(blob => {
        if (!controller.signal.aborted && blob?.type.startsWith("image/")) {
          blobUrl = URL.createObjectURL(blob);
          setUrl(blobUrl);
        }
      }).catch(() => {});
    return () => { controller.abort(); if (blobUrl) URL.revokeObjectURL(blobUrl); };
  }, [path]);
  return url ? <img src={url} alt={alt} /> : <span>{alt || "Figure unavailable"}</span>;
}

export type Follow = (event: MouseEvent<HTMLAnchorElement>, href: string) => void;

export default function ManuscriptPreview({ draft, rows, sections, projectId, select, follow }: {
  draft: string; rows: Reference[]; sections: string[]; projectId: string;
  select(slug: string): void; follow: Follow;
}) {
  return <div className="manuscript-preview h-full min-w-0 flex-1 overflow-y-auto border-l border-neutral-200 p-4">
    <ReactMarkdown remarkPlugins={[remarkGfm, remarkMath, manuscriptLinks(rows, new Set(sections))]}
      rehypePlugins={[rehypeKatex]} components={{
        a({href = "", children}) {
          const target = sections.find(slug => slug + ".md" === href);
          if (target) return <button onClick={() => select(target)}>{children}</button>;
          if (href.startsWith("/research/paper/")) return <a href={href} onClick={e => follow(e,href)}>{children}</a>;
          if (/^#ref-\d+$/.test(href)) return <button onClick={() => document.getElementById(href.slice(1))?.scrollIntoView()}>{children}</button>;
          return <a href={href} target="_blank" rel="noreferrer">{children}</a>;
        },
        img({src, alt}) {
          if (typeof src !== "string" || !src.startsWith("/api/rag/projects/" + projectId + "/assets/")
              || !/^\/api\/rag\/projects\/[\w-]+\/assets\/asset_[\w-]+$/.test(src)) return <span>{alt || "External image omitted"}</span>;
          return <Figure key={src} path={src} alt={alt || "Figure"} />;
        },
      }}>{draft}</ReactMarkdown>
    {rows.length > 0 && <h2>References</h2>}
    {rows.map(ref => <p id={"ref-" + ref.n} key={ref.n} className="text-sm">
      [{ref.n}] {[ref.title, ref.authors, ref.year, ref.journal, ref.doi].filter(Boolean).join(" · ")}
    </p>)}
  </div>;
}
