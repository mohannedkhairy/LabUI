// Markdown renderer for chat answers and stored turns.
// Bundled only (no CDN): KaTeX CSS + fonts come from the katex package.
import type { ReactNode } from "react";
import ReactMarkdown, { type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import remarkMath from "remark-math";
import rehypeKatex from "rehype-katex";
import "katex/dist/katex.min.css";
import { remarkCitations } from "../lib/remarkCitations";
import { privateClipImage } from "../lib/privateClipImage";

/** Strip react-markdown's `node` prop before spreading onto DOM elements. */
function domProps<T extends { node?: unknown }>(props: T): Omit<T, "node"> {
  const copy = { ...props } as Record<string, unknown>;
  delete copy.node;
  return copy as Omit<T, "node">;
}

function CitationButton({
  ns,
  onCite,
  children,
}: {
  ns: number[];
  onCite?: (ns: number[]) => void;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      onClick={() => onCite?.(ns)}
      title={
        ns.length > 1 ? `Jump to sources ${ns.join(", ")}` : `Jump to source ${ns[0]}`
      }
      className="mx-0.5 inline-flex items-center rounded border border-blue-200 bg-blue-50 px-1 align-baseline font-mono text-[0.75em] font-medium leading-4 text-blue-700 transition hover:bg-blue-100 dark:border-blue-900 dark:bg-blue-950 dark:text-blue-300 dark:hover:bg-blue-900"
    >
      {children}
    </button>
  );
}

export default function Markdown({
  text,
  sourceNumbers,
  onCite,
  className = "",
}: {
  text: string;
  sourceNumbers?: (number | null)[];
  onCite?: (ns: number[]) => void;
  className?: string;
}) {
  const components: Components = {
    img: (p) => <img {...domProps(p)} src={privateClipImage(typeof p.src === "string" ? p.src : "")} />,
    h1: (p) => (
      <h1
        {...domProps(p)}
        className="mb-2 mt-4 text-lg font-semibold first:mt-0"
      />
    ),
    h2: (p) => (
      <h2
        {...domProps(p)}
        className="mb-2 mt-4 text-base font-semibold first:mt-0"
      />
    ),
    h3: (p) => (
      <h3
        {...domProps(p)}
        className="mb-1.5 mt-3 text-sm font-semibold first:mt-0"
      />
    ),
    h4: (p) => (
      <h4 {...domProps(p)} className="mb-1 mt-3 text-sm font-semibold first:mt-0" />
    ),
    p: (p) => <p {...domProps(p)} className="my-2 first:mt-0 last:mb-0" />,
    ul: (p) => (
      <ul {...domProps(p)} className="my-2 list-disc space-y-1 pl-5" />
    ),
    ol: (p) => (
      <ol {...domProps(p)} className="my-2 list-decimal space-y-1 pl-5" />
    ),
    li: (p) => <li {...domProps(p)} className="leading-relaxed" />,
    a: (p) => (
      <a
        {...domProps(p)}
        target="_blank"
        rel="noreferrer"
        className="text-blue-600 underline decoration-blue-300 underline-offset-2 hover:decoration-blue-600 dark:text-blue-400 dark:decoration-blue-800"
      />
    ),
    blockquote: (p) => (
      <blockquote
        {...domProps(p)}
        className="my-2 border-l-2 border-neutral-300 pl-3 text-neutral-500 dark:border-neutral-700"
      />
    ),
    pre: (p) => (
      <pre
        {...domProps(p)}
        className="my-2 overflow-x-auto rounded-lg bg-neutral-100 p-3 dark:bg-neutral-800"
      />
    ),
    code: (p) => {
      const cls = typeof p.className === "string" ? p.className : "";
      // Block code carries a language-* class and sits inside <pre>.
      if (cls.startsWith("language-")) {
        return <code className={`${cls} font-mono text-xs`}>{p.children}</code>;
      }
      return (
        <code className="rounded bg-neutral-100 px-1 py-0.5 font-mono text-[0.85em] dark:bg-neutral-800">
          {p.children}
        </code>
      );
    },
    table: (p) => (
      <div className="my-2 overflow-x-auto">
        <table {...domProps(p)} className="w-full border-collapse text-xs" />
      </div>
    ),
    th: (p) => (
      <th
        {...domProps(p)}
        className="border border-neutral-200 bg-neutral-100 px-2 py-1 text-left font-semibold dark:border-neutral-700 dark:bg-neutral-800"
      />
    ),
    td: (p) => (
      <td
        {...domProps(p)}
        className="border border-neutral-200 px-2 py-1 align-top dark:border-neutral-700"
      />
    ),
    hr: (p) => (
      <hr {...domProps(p)} className="my-4 border-neutral-200 dark:border-neutral-800" />
    ),
    button: (p) => {
      const rest = domProps(p);
      const cls = typeof rest.className === "string" ? rest.className : "";
      if (cls.includes("labui-cite")) {
        const ns = String((rest as Record<string, unknown>)["data-ns"] ?? "")
          .split(",")
          .map((s) => Number.parseInt(s, 10))
          .filter((n) => Number.isFinite(n));
        if (sourceNumbers && ns.some(n => !sourceNumbers.includes(n))) return <span>{rest.children}</span>;
        return (
          <CitationButton ns={ns} onCite={onCite}>
            {rest.children}
          </CitationButton>
        );
      }
      return <button {...rest} />;
    },
  };

  return (
    <div className={`labui-prose text-sm leading-relaxed ${className}`}>
      <ReactMarkdown
        remarkPlugins={[remarkGfm, remarkMath, remarkCitations]}
        rehypePlugins={[[rehypeKatex, { throwOnError: false, strict: false }]]}
        components={components}
      >
        {text}
      </ReactMarkdown>
    </div>
  );
}
