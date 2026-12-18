import { useLayoutEffect, useRef, type RefObject } from "react";
import CodeMirror, { type Editor } from "codemirror";
import "codemirror/lib/codemirror.css";
import "codemirror/mode/gfm/gfm";
import "codemirror/addon/display/placeholder";
import "codemirror/addon/comment/comment";
import "codemirror/addon/edit/continuelist";
import "codemirror/addon/selection/active-line";
import "codemirror/addon/hint/show-hint";
import "codemirror/addon/hint/show-hint.css";
import "./manuscript.css";
import { authHeaders } from "../api";
import { citationContext, citationKey, completionQueue } from "../lib/writingCitations";

interface Props {
  editor: RefObject<Editor | null>;
  value: string;
  editable: boolean;
  onChange(text: string, complete: boolean): void;
  unavailable(): void;
  step(direction: number): void;
}

// A new keyed instance per section prevents undo crossing document boundaries.
export default function ManuscriptEditor(props: Props) {
  const host = useRef<HTMLDivElement>(null);
  const latest = useRef(props);
  useLayoutEffect(() => { latest.current = props; });
  useLayoutEffect(() => {
    const container = host.current!;
    const cm = CodeMirror(container, {
      value: props.value, readOnly: !props.editable, lineWrapping: true,
      mode: { name:"gfm", highlightFormatting:true, emptyBlockTags:true },
      styleActiveLine: { nonEmpty:true }, screenReaderLabel:"Manuscript section",
      placeholder:"Write Markdown… Type @ to find a paper or [[section]] to link sections.",
      extraKeys: {
        "Ctrl-/": () => cm.toggleComment(), "Cmd-/": () => cm.toggleComment(),
        Enter:"newlineAndIndentContinueMarkdownList",
        "Alt-Up": () => latest.current.step(-1), "Alt-Down": () => latest.current.step(1),
      },
    });
    props.editor.current = cm;
    const queue = completionQueue(async (q, signal) => {
      const response = await fetch("/api/rag/citations/autocomplete?q=" + encodeURIComponent(q) + "&limit=12",
        { headers: authHeaders(), signal, cache: "no-store" });
      if (!response.ok) throw new Error("Citation search failed");
      return (await response.json()).citations;
    });
    function close() { queue.cancel(); cm.closeHint(); }
    function schedule() {
      close();
      if (!latest.current.editable || cm.somethingSelected() || !cm.hasFocus()) return;
      const { line, ch } = cm.getCursor();
      const source = cm.getLine(line);
      const ctx = citationContext(source, ch);
      if (!ctx || /\bcomment\b/.test(cm.getTokenTypeAt({ line, ch }) ?? "")) return;
      const current = () => latest.current.editable && !cm.somethingSelected()
        && cm.getCursor().line === line && cm.getCursor().ch === ch && cm.getLine(line) === source;
      const from = { line, ch:ctx.start }, to = { line, ch:ctx.end };
      queue.schedule(ctx.query, rows => {
        if (!cm.hasFocus() || !current()) return;
        const list = rows.filter(citationKey).map(row => {
          const text = "@" + citationKey(row);
          return { text, displayText: [text, row.title, row.authors, row.year].filter(Boolean).join(" · "),
            hint() { if (current()) cm.replaceRange(text, from, to, "complete"); } };
        });
        if (list.length) cm.showHint({ hint: () => ({ list, from, to }),
          completeSingle:false, closeOnUnfocus:true, updateOnCursorActivity:false });
      }, () => latest.current.unavailable());
    }
    cm.on("cursorActivity", close);
    // Schedule after cursorActivity, using the final selection for this edit.
    cm.on("changes", (_, changes) => {
      if (changes.every(c => c.origin === "setValue")) return;
      latest.current.onChange(cm.getValue(), changes.some(c => c.origin === "complete"));
      if (changes.some(c => /input|paste|delete/.test(c.origin ?? ""))) schedule();
    });
    cm.on("blur", () => queue.cancel());
    const resize = new ResizeObserver(() => cm.refresh());
    resize.observe(container);
    return () => {
      resize.disconnect(); close(); props.editor.current = null; container.replaceChildren();
    };
  }, []);
  useLayoutEffect(() => {
    const cm = props.editor.current!;
    cm.setOption("readOnly", !props.editable);
    if (!props.editable) cm.closeHint();
  }, [props.editable]);
  useLayoutEffect(() => {
    const cm = props.editor.current!;
    if (cm.getValue() !== props.value.replace(/\r\n?/g, "\n")) {
      cm.setValue(props.value);
      cm.clearHistory();
    }
  }, [props.value]);
  return <div ref={host} className="manuscript-editor min-h-0 min-w-0 flex-1" />;
}
