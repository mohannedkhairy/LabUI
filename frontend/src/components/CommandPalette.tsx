import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent } from "react";
import { queryOptions, useQuery } from "@tanstack/react-query";
import { api, type ReadyResponse } from "../api";
import { fonts, palettes, setAppearance, type Appearance } from "../appearance";
import { NAV, WORKSPACES, type Workspace } from "../navigation";
import ModuleIcon from "./ModuleIcon";

export const searchShortcut = typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform) ? "⌘K" : "Ctrl K";
export type RecordHit = { label: string; sub: string; tag: string; href: string };
type Command = RecordHit | { label: string; sub: string; tag: string; change: Partial<Appearance> | "toggle" };

const pages: RecordHit[] = WORKSPACES.flatMap(workspace =>
  NAV[workspace].map(item => ({
    label: item.id === "overview" ? workspace + " overview" : item.label,
    sub: item.href, tag: workspace, href: item.href,
  })));
function link(label: string, href: string, tag: string, sub = href): RecordHit {
  return { label, href, tag, sub };
}
pages.push(
  link("Research agents", "/research/chat#agent-select", "Research & AI"),
  link("Manuscript evidence", "/lab", "Research & AI"),
  link("Phrase bank", "/research/style?tab=phrases", "Writing & Publishing"),
  link("Dashboard", "/", "Application"),
  link("Lab display", "/display", "Application"),
  link("Settings", "/settings", "Application"),
);

function look(label: string, change: Partial<Appearance>, sub = "appearance"): Command {
  return { label, change, sub, tag: "look" };
}
const looks = [
  ...(Object.keys(palettes) as Appearance["palette"][]).map(palette =>
    look("Theme: " + palettes[palette].label, { palette }, palettes[palette].blurb)),
  ...(Object.keys(fonts) as Appearance["font"][]).map(font =>
    look("Fonts: " + fonts[font].label, { font }, fonts[font].blurb)),
  look("Background: Graph paper", { bg: "grid" }), look("Background: Dots", { bg: "dots" }),
  look("Background: Plain", { bg: "plain" }), look("Mode: Light", { mode: "light" }),
  look("Mode: Dark", { mode: "dark" }), look("Mode: System", { mode: "system" }),
];

export function commands(query: string, writable: boolean): Command[] {
  const term = query.trim().toLowerCase();
  const actions: Command[] = [{ label: "Toggle light / dark", sub: "theme", tag: "action", change: "toggle" }];
  if (writable) actions.push(
    link("New writing project", "/write?new=project", "action", "Writing projects"),
    link("New task", "/plan?new=task", "action", "Planner"),
    link("New experiment", "/plan?new=experiment", "action", "Planner"),
  );
  if (term) actions.push(...looks);
  return [
    ...pages.filter(p => p.label.toLowerCase().includes(term)),
    ...actions.filter(a => (a.label + " " + a.sub).toLowerCase().includes(term)),
  ];
}

export function recordSearchPath(query: string, workspace: Workspace) {
  const q = query.trim();
  const length = Array.from(q).length;
  if (length < 2 || length > 120) return null;
  const space = NAV[workspace][0].href.split("/").pop()!;
  return "/workspaces/search?" + new URLSearchParams({ q, limit: "12", workspace: space });
}

export function recordOptions(path: string | null, settled: string | null) {
  return queryOptions({
    queryKey: ["global-search", path], enabled: !!path && path === settled,
    queryFn: ({ signal }) => api<{ items: RecordHit[] }>(path!, signal),
    gcTime: 0, retry: false, refetchOnWindowFocus: false,
  });
}

function useRecords(query: string, workspace: Workspace) {
  const path = recordSearchPath(query, workspace);
  const [settled, setSettled] = useState<string | null>(null);
  useEffect(() => {
    if (!path) { setSettled(null); return; }
    const timer = window.setTimeout(() => setSettled(path), 160);
    return () => window.clearTimeout(timer);
  }, [path]);
  // Change the key immediately so an earlier response can never be selected
  // while the next lookup is waiting for the user to finish typing.
  const result = useQuery(recordOptions(path, settled));
  const rows = result.data?.items ?? [];
  const busy = !!path && result.isPending;
  const hint = !path ? "Type 2 or more characters to search your work" : busy ? "Searching your work…"
    : result.isError ? "Record search unavailable" : rows.length + (rows.length === 1 ? " matching item" : " matching items");
  return { rows, busy, hint, failed: result.isError };
}

export default function CommandPalette({ workspace, navigate, close }: {
  workspace: Workspace; navigate: (href: string) => void; close: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  const [notice, setNotice] = useState("");
  const ready = useQuery({ queryKey: ["ready"], queryFn: () => api<ReadyResponse>("/ready") });
  const records = useRecords(query, workspace);
  const items = [...commands(query, ready.data?.allow_writes === true), ...records.rows];
  const active = Math.min(index, items.length - 1);
  useLayoutEffect(() => {
    const el = dialog.current!;
    el.showModal();
    input.current?.focus();
    return () => el.close();
  }, []);
  useLayoutEffect(() => {
    dialog.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: "nearest" });
  }, [active, query]);

  function choose(item?: Command) {
    if (!item) return;
    if ("href" in item) {
      close();
      navigate(item.href);
      return;
    }
    const change = item.change === "toggle"
      ? { mode: document.documentElement.classList.contains("dark") ? "light" as const : "dark" as const }
      : item.change;
    void setAppearance(change).then(saved => {
      if (saved) close();
      else setNotice("Appearance changed for this session only. Preferences could not be saved.");
    });
  }
  function keyboard(e: KeyboardEvent<HTMLDialogElement>) {
    e.stopPropagation();
    if (e.nativeEvent.isComposing) return;
    if (e.key === "Escape") close();
    else if (e.target !== input.current) return;
    else if (e.key === "ArrowDown") setIndex(Math.max(0, Math.min(active + 1, items.length - 1)));
    else if (e.key === "ArrowUp") setIndex(Math.max(0, active - 1));
    else if (e.key === "Enter") choose(items[active]);
    else return;
    e.preventDefault();
  }

  return <dialog ref={dialog} id="cmdk" aria-label="Command palette" onKeyDown={keyboard}
    onCancel={e => { e.preventDefault(); close(); }}
    onClick={e => { if (e.target === e.currentTarget) close(); }}>
    <div className="cmdk-panel">
      <div className="flex items-center border-b border-[var(--line)]">
        <input id="cmdk-input" role="combobox" aria-label="Search everything" aria-expanded="true"
          aria-controls="cmdk-list" aria-autocomplete="list" aria-activedescendant={active >= 0 ? "cmdk-" + active : undefined}
          ref={input} autoComplete="off" spellCheck={false} maxLength={120} value={query}
          placeholder="Search pages, papers, tasks, and writing projects…"
          onChange={e => { setQuery(e.target.value); setIndex(0); setNotice(""); }} />
        <button type="button" className="cmdk-close" aria-label="Close search" onClick={close}><ModuleIcon name="Close" /></button>
      </div>
      <div id="cmdk-list" role="listbox" aria-label="Commands and records" aria-busy={records.busy}>
        {items.map((item, i) => <div key={i} id={"cmdk-" + i} role="option" aria-selected={i === active}
          className="cmdk-row" onMouseMove={() => { if (active !== i) setIndex(i); }}
          onMouseDown={e => e.preventDefault()} onClick={() => choose(item)}>
          {"href" in item && <ModuleIcon name={item.href} />}
          <span className="min-w-0 flex-1"><span className="block truncate">{item.label}</span>
            {item.sub && <span className="cmdk-sub block truncate">{item.sub}</span>}</span>
          <span className="cmdk-tag">{item.tag}</span>
        </div>)}
      </div>
      {!items.length && <p className="px-5 pb-4 text-sm">{records.busy ? "Searching…" : records.failed
        ? "Could not search your records. Try again in a moment." : "Nothing matches."}</p>}
      {notice && <p className="px-5 pb-3 text-sm" role="alert">{notice}</p>}
      <div id="cmdk-foot"><span>↑ ↓ move</span><span>↵ open</span><span>Esc close</span>
        <span className="ml-auto" role="status">{records.hint}</span></div>
    </div>
  </dialog>;
}
