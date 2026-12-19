import { useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import ReactMarkdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { useDraftGuard } from "../lib/navigationGuard";
import { recoverFields, recoveryQueue, type Recovery } from "../lib/plannerDraft";
import { api, del, downloadDraft, patch, post, put, type ReadyResponse } from "../api";
import { ErrorNote, Field, Modal, Select, TextArea, TextInput } from "../components/labForm";

type Kind = "task" | "experiment";
type View = "month" | "week" | "board" | "list";
interface Item {
  id: string; kind: Kind; title: string; date: string | null; status: string;
  column: string; closed: boolean; priority?: string; manuscript_id: string | null;
  manuscript_title: string | null; experiment_id?: string | null; experiment_name?: string | null;
  task_count?: number; open_tasks?: number; has_notes?: boolean;
}
interface Selection { kind: Kind; id?: string; date?: string }
const TASK_STATUS = { todo: "To do", in_progress: "In progress", done: "Done" };
const EXP_STATUS = { planned: "Planned", in_progress: "Running", done: "Done", failed: "Failed", abandoned: "Abandoned" };
const iso = (d: Date) => `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
const dayDate = (s: string) => new Date(`${s}T12:00:00`);

export function initialSelection(q: URLSearchParams): Selection | null {
  const open = q.get("open") ?? "";
  const split = open.indexOf(":");
  const kind = open.slice(0, split);
  const id = open.slice(split + 1);
  if (open) return split > 0 && id.trim() && (kind === "task" || kind === "experiment") ? { kind, id } : null;
  const create = q.get("new");
  return create === "task" || create === "experiment" ? { kind: create, date: q.get("date") ?? undefined } : null;
}
function ItemEditor({ selection, readOnly, onClose }: { selection: Selection; readOnly: boolean; onClose: () => void }) {
  const detail = useQuery({
    queryKey: ["planner-detail", selection.kind, selection.id],
    queryFn: () => api<Record<string, unknown>>(`/${selection.kind === "task" ? "tasks" : "experiments"}/${encodeURIComponent(selection.id!)}`),
    enabled: !!selection.id, gcTime: 0, refetchOnReconnect: false,
  });
  const path = "/plan/draft/" + selection.kind + (selection.id ? "?id=" + encodeURIComponent(selection.id) : "");
  const recovery = useQuery({
    queryKey: ["planner-draft", path], queryFn: () => api<Recovery>(path),
    enabled: !readOnly, gcTime: 0, retry: false, refetchOnReconnect: false,
  });
  if ((selection.id && detail.isLoading) || (!readOnly && recovery.isPending)) return <Modal title="Loading…" onClose={onClose}><p>Loading item…</p></Modal>;
  if (detail.error) return <Modal title="Could not load item" onClose={onClose}><ErrorNote>{detail.error.message}</ErrorNote></Modal>;
  return <EditorForm path={path} snapshot={recovery.data} recoveryError={recovery.error?.message} selection={selection} initial={detail.data} readOnly={readOnly} onClose={onClose} />;
}
function EditorForm({ selection, initial, readOnly, onClose, path, snapshot, recoveryError }: {
  path: string; snapshot?: Recovery; recoveryError?: string;
  selection: Selection; initial?: Record<string, unknown>; readOnly: boolean; onClose: () => void;
}) {
  const qc = useQueryClient();
  const exp = selection.kind === "experiment";
  const [revision] = useState(() => String(initial?.revision ?? ""));
  const [original] = useState<Record<string, string>>(() => {
    const base: Record<string, string> = exp ? {
      name: "", manuscript_id: "", ran_on: "", scheduled_for: selection.date ?? "", status: "planned",
      objective: "", methodology: "", conditions_json: "{}", equipment: "", observations: "",
      results_md: "", notes_md: "", tags_json: "[]", linked_papers_json: "[]",
    } : {
      title: "", description_md: "", status: "todo", priority: "normal", due_date: selection.date ?? "",
      manuscript_id: "", experiment_id: "", tags_json: "[]",
    };
    for (const k of Object.keys(base)) if (initial?.[k] != null) base[k] = String(initial[k]);
    return base;
  });
  const [recovered] = useState(snapshot?.draft);
  const [values, setValues] = useState(() => recoverFields(original, recovered));
  const [queue] = useState(() => snapshot && recoveryQueue(snapshot, body => put<{ revision: string }>(path, body)));
  const [closePrompt, setClosePrompt] = useState(false);
  const [clearing, setClearing] = useState(false);
  const [backupError, setBackupError] = useState("");
  const [backedUp, setBackedUp] = useState(recovered ? values : null);
  const dirty = Object.keys(original).some(k => original[k] !== values[k]);
  const stale = !!recovered && recovered.base !== revision;
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [preview, setPreview] = useState(false);
  const [mentionQ, setMentionQ] = useState("");
  const manuscripts = useQuery({ queryKey: ["manuscripts"], queryFn: () => api<{ id: string; title: string }[]>("/manuscripts") });
  const experiments = useQuery({ queryKey: ["experiments"], queryFn: () => api<{ id: string; name: string }[]>("/experiments") });
  const mentions = useQuery({
    queryKey: ["mentions", mentionQ], queryFn: () => api<{ results: { type: string; id: string; title: string }[] }>(`/mentions/search?q=${encodeURIComponent(mentionQ)}`),
    enabled: mentionQ.trim().length >= 2,
  });
  const set = (key: string, value: string) => setValues((v) => ({ ...v, [key]: value }));
  async function clearAndClose() {
    setClearing(true);
    try {
      await queue?.(null);
    } catch (e) {
      window.alert("Could not clear the recovery copy. " + (e as Error).message);
    }
    onClose();
  }
  const finish = async () => {
    qc.invalidateQueries({ queryKey: ["plan"] }); qc.invalidateQueries({ queryKey: ["experiments"] });
    qc.invalidateQueries({ queryKey: ["notes"] }); qc.invalidateQueries({ queryKey: ["display"] });
    void qc.invalidateQueries({ queryKey: ["note"] });
    await clearAndClose();
  };
  const save = useMutation({
    mutationFn: () => {
      const body: Record<string, string | null> = { ...values };
      for (const key of ["manuscript_id", "experiment_id", "due_date", "ran_on", "scheduled_for"])
        if (key in body && !body[key]) body[key] = null;
      if (selection.id) body.base_revision = revision;
      const route = exp ? "/experiments" : "/tasks";
      return selection.id ? put(`${route}/${encodeURIComponent(selection.id!)}`, body) : post(route, body);
    },
    onSuccess: finish,
  });
  const remove = useMutation({
    mutationFn: () => del(`/${exp ? "experiments" : "tasks"}/${encodeURIComponent(selection.id!)}`), onSuccess: finish,
  });
  const label = exp ? "experiment" : "task";
  const pending = save.isPending || remove.isPending || clearing;
  const protectedDraft = dirty || stale;
  useDraftGuard(protectedDraft, pending, backedUp === values && queue
    ? "Leave the planner and keep the recovery copy?"
    : "The latest changes have no recovery copy yet. Leave without saving?");
  useEffect(() => {
    if (!queue || readOnly || pending || stale) return;
    let live = true;
    const timer = setTimeout(() => {
      queue(dirty ? { base: revision, fields: values } : null).then(() => {
        if (live) { setBackedUp(values); setBackupError(""); }
      }, error => { if (live) setBackupError(error.message); });
    }, 600);
    return () => { live = false; clearTimeout(timer); };
  }, [queue, readOnly, pending, stale, dirty, revision, values]);
  const requestClose = () => {
    if (pending) return;
    if (protectedDraft) setClosePrompt(true);
    else void clearAndClose();
  };
  const textFields = exp ? [
    ["objective", "Objective"], ["methodology", "Methodology"], ["observations", "Observations"],
    ["results_md", "Results (Markdown)"], ["notes_md", "Notes (Markdown, mirrored to Notes)"],
  ] : [["description_md", "Description (Markdown)"]];
  return <Modal title={`${selection.id ? readOnly ? "View" : "Edit" : "New"} ${label}`} onClose={requestClose} wide>
    <ErrorNote>{save.error?.message || remove.error?.message}</ErrorNote>
    {readOnly && <p className="mb-3 text-sm text-amber-600">Read-only mode — adopt the library before editing.</p>}
    {(recoveryError || backupError) && <ErrorNote>Recovery unavailable. {recoveryError || backupError}</ErrorNote>}
    {stale ? <ErrorNote>The saved record changed after this draft. Download your copy before discarding it and reopening the record.</ErrorNote>
      : recovered && <p role="status" className="mb-2 text-sm">Recovered an unfinished {label}. Check the fields before saving.</p>}
    {protectedDraft && <div className="mb-3 flex flex-wrap gap-3 text-sm">
      {queue && !backupError && <span role="status">{backedUp === values ? "Recovery copy saved locally" : "Updating recovery copy…"}</span>}
      <button className="underline" onClick={() => downloadDraft(label + "-draft.json", JSON.stringify(values, null, 2))}>Download draft</button>
    </div>}
    {closePrompt && <div role="alert" className="mb-4 space-y-2 rounded-lg border border-amber-500 p-3 text-sm">
      <p>This {label} has unsaved changes.</p>
      <div className="flex flex-wrap gap-4">
        <button disabled={pending} onClick={() => setClosePrompt(false)}>Keep editing</button>
        {!stale && <button disabled={pending} onClick={() => save.mutate()}>Save and close</button>}
        {queue && backedUp === values && <button disabled={pending} onClick={onClose}>Keep draft and close</button>}
        <button disabled={pending} className="text-red-600" onClick={() => void clearAndClose()}>Discard changes</button>
      </div>
    </div>}
    <fieldset disabled={readOnly || pending || stale || closePrompt} className="space-y-3">
      <Field label={exp ? "Name" : "Title"}><TextInput value={values[exp ? "name" : "title"]} onChange={(e) => set(exp ? "name" : "title", e.target.value)} /></Field>
      <div className="grid gap-3 sm:grid-cols-2">
        <Field label="Status"><Select value={values.status} onChange={(v) => set("status", v)} options={exp ? EXP_STATUS : TASK_STATUS} /></Field>
        {!exp && <Field label="Priority"><Select value={values.priority} onChange={(v) => set("priority", v)} options={{ low: "Low", normal: "Normal", high: "High" }} /></Field>}
        {(exp ? [["scheduled_for", "Scheduled for"], ["ran_on", "Run date"]] : [["due_date", "Due date"]]).map(([key, title]) =>
          <Field key={key} label={title}><TextInput type="date" value={values[key]} onChange={(e) => set(key, e.target.value)} /></Field>)}
        <Field label="Manuscript"><Select value={values.manuscript_id} onChange={(v) => set("manuscript_id", v)}
          options={{ "": "None", ...Object.fromEntries((manuscripts.data ?? []).map((m) => [m.id, m.title])) }} /></Field>
        {!exp && <Field label="Linked experiment"><Select value={values.experiment_id} onChange={(v) => set("experiment_id", v)}
          options={{ "": "None", ...Object.fromEntries((experiments.data ?? []).map((e) => [e.id, e.name])) }} /></Field>}
        {exp && <Field label="Equipment"><TextInput value={values.equipment} onChange={(e) => set("equipment", e.target.value)} /></Field>}
      </div>
      {textFields.map(([key, title]) => <Field key={key} label={title}><TextArea rows={key === "notes_md" || key === "description_md" ? 6 : 3}
        value={values[key]} onChange={(e) => set(key, e.target.value)} /></Field>)}
      <Field label="Link a saved item (@ mention)"><TextInput placeholder="Search manuscripts, tasks, experiments, papers, notes…" value={mentionQ} onChange={(e) => setMentionQ(e.target.value)} /></Field>
      {mentions.error && <ErrorNote>{mentions.error.message}</ErrorNote>}
      {mentions.data?.results.map((m) => <button key={`${m.type}:${m.id}`} className="mr-2 text-sm text-blue-600"
        onClick={() => {
          const key = exp ? "notes_md" : "description_md";
          set(key, `${values[key]}\n@[${m.title.replaceAll("]", "")}](mention:${m.type}:${m.id})`); setMentionQ("");
        }}>{m.type}: {m.title}</button>)}
      <details><summary className="cursor-pointer text-sm text-neutral-500">Tags and structured metadata</summary>
        <Field label="Tags (JSON array)"><TextInput value={values.tags_json} onChange={(e) => set("tags_json", e.target.value)} /></Field>
        {exp && <>
          <Field label="Conditions (JSON object)"><TextArea rows={3} value={values.conditions_json} onChange={(e) => set("conditions_json", e.target.value)} /></Field>
          <Field label="Linked papers (JSON array)"><TextArea rows={2} value={values.linked_papers_json} onChange={(e) => set("linked_papers_json", e.target.value)} /></Field>
        </>}
      </details>
      <div className="flex flex-wrap gap-2">
        <button onClick={() => save.mutate()} className="rounded-lg bg-blue-600 px-4 py-2 text-sm text-white disabled:opacity-50">Save {label}</button>
        {selection.id && !dirty && <button onClick={() => setConfirmDelete(true)} className="rounded-lg border border-red-300 px-3 py-2 text-sm text-red-600">Delete {label}</button>}
      </div>
      {confirmDelete && !dirty && <div className="rounded-lg border border-red-300 p-3 text-sm">
        <p>Delete this {label}? {exp && "Its mirrored note will be kept, and linked tasks will be unlinked."}</p>
        <button onClick={() => remove.mutate()} className="mr-3 mt-2 text-red-600">Confirm delete</button>
        <button onClick={() => setConfirmDelete(false)}>Cancel</button>
      </div>}
    </fieldset>
    <button onClick={() => setPreview(!preview)} className="mt-3 text-sm text-blue-600">{preview ? "Hide" : "Show"} Markdown preview</button>
    {preview && <div className="prose mt-3 max-w-none rounded-lg border border-neutral-200 p-4 dark:prose-invert dark:border-neutral-800">
      <ReactMarkdown remarkPlugins={[remarkGfm]}>{exp ? [values.results_md, values.notes_md].filter(Boolean).join("\n\n---\n\n") : values.description_md}</ReactMarkdown>
    </div>}
  </Modal>;
}

export default function PlannerPage() {
  const qc = useQueryClient();
  const query = new URLSearchParams(window.location.search);
  const [view, setView] = useState<View>(() => ["month", "week", "board", "list"].includes(query.get("view") ?? "") ? query.get("view") as View : "month");
  const [kind, setKind] = useState(() => ["task", "experiment"].includes(query.get("kind") ?? "") ? query.get("kind")! : "");
  const [state, setState] = useState(query.get("state") === "closed" ? "closed" : "open");
  const [search, setSearch] = useState("");
  const [manuscript, setManuscript] = useState(query.get("ms") ?? "");
  const [day, setDay] = useState(() => {
    const month = query.get("month"); return month && /^\d{4}-\d{2}$/.test(month) ? `${month}-01` : iso(new Date());
  });
  const [selected, setSelected] = useState<Selection | null>(() => initialSelection(query));
  const [shiftLinked, setShiftLinked] = useState(true);
  const ready = useQuery({ queryKey: ["ready"], queryFn: () => api<ReadyResponse>("/ready") });
  const readOnly = ready.data?.allow_writes !== true;
  const plan = useQuery({ queryKey: ["plan"], queryFn: () => api<{ items: Item[]; today: string }>("/plan/items") });
  const manuscripts = useQuery({ queryKey: ["manuscripts"], queryFn: () => api<{ id: string; title: string }[]>("/manuscripts") });
  const move = useMutation({
    mutationFn: ({ item, body }: { item: Pick<Item, "kind" | "id">; body: Record<string, unknown> }) =>
      patch(`/plan/${item.kind}/${item.id}`, { ...body, shift_linked: shiftLinked }),
    onSuccess: () => { qc.invalidateQueries({ queryKey: ["plan"] }); qc.invalidateQueries({ queryKey: ["display"] }); },
  });
  const items = (plan.data?.items ?? []).filter((i) => (!kind || i.kind === kind) &&
    (state === "all" || (state === "closed" ? i.closed : !i.closed)) &&
    (!manuscript || i.manuscript_id === manuscript) && [i.title, i.manuscript_title, i.experiment_name].join(" ").toLowerCase().includes(search.toLowerCase()));
  const date = dayDate(day);
  const start = new Date(date);
  if (view === "month") start.setDate(1);
  start.setDate(start.getDate() - (start.getDay() + 6) % 7);
  const days = Array.from({ length: view === "week" ? 7 : 42 }, (_, i) => { const d = new Date(start); d.setDate(d.getDate() + i); return iso(d); });
  const onDrop = (e: React.DragEvent, body: Record<string, unknown>) => {
    e.preventDefault(); if (readOnly) return;
    try { const i = JSON.parse(e.dataTransfer.getData("application/labui-plan")); if ((i.kind === "task" || i.kind === "experiment") && typeof i.id === "string") move.mutate({ item: i, body }); }
    catch { /* unrelated drag */ }
  };
  const card = (i: Item) => <button key={`${i.kind}:${i.id}`} draggable={!readOnly}
    onDragStart={(e) => e.dataTransfer.setData("application/labui-plan", JSON.stringify({ kind: i.kind, id: i.id }))}
    onClick={() => setSelected({ kind: i.kind, id: i.id })}
    className={`mb-2 block w-full rounded-lg border px-2 py-2 text-left text-sm ${i.kind === "experiment" ? "border-blue-200 bg-blue-50 dark:border-blue-900 dark:bg-blue-950" : "border-neutral-200 bg-white dark:border-neutral-800 dark:bg-neutral-900"}`}>
    <span className="block text-[10px] uppercase tracking-wide text-neutral-400">{i.kind}{i.priority === "high" ? " · high priority" : ""}</span>
    <strong className={i.closed ? "font-normal text-neutral-500 line-through" : "font-medium"}>{i.title}</strong>
    <span className="mt-1 block text-xs text-neutral-500">{i.date || "Unscheduled"} · {i.status.replaceAll("_", " ")}</span>
    {i.kind === "experiment" && !!i.task_count && <span className="block text-xs text-neutral-500">{i.open_tasks}/{i.task_count} linked tasks open</span>}
    {(i.kind === "experiment" || i.manuscript_title) && (
      <span className="block truncate text-xs text-neutral-500" title={i.manuscript_title || undefined}>
        {i.manuscript_title ? "Manuscript · " + i.manuscript_title : "No manuscript linked"}
      </span>
    )}
  </button>;
  return <div className="h-full overflow-y-auto p-6"><div className="mx-auto max-w-7xl space-y-4">
    <header className="flex flex-wrap items-end justify-between gap-3">
      <div><h1 className="text-2xl font-semibold">Lab planner</h1><p className="mt-1 text-sm text-neutral-500">Tasks, experiments, and calendar — one shared plan</p></div>
      <div className="flex gap-2">{(["task", "experiment"] as Kind[]).map((k) => <button key={k} disabled={readOnly} onClick={() => setSelected({ kind: k })}
        className="rounded-lg bg-blue-600 px-3 py-2 text-sm text-white disabled:opacity-50">New {k}</button>)}</div>
    </header>
    {readOnly && <p className="rounded-lg bg-amber-50 px-3 py-2 text-sm text-amber-700 dark:bg-amber-950 dark:text-amber-300">Read-only mode — viewing the existing plan. Writes and drag moves are disabled.</p>}
    <ErrorNote>{plan.error?.message || move.error?.message}</ErrorNote>
    <div className="flex flex-wrap items-center gap-2">
      {(["month", "week", "board", "list"] as View[]).map((v) => <button key={v} onClick={() => setView(v)}
        className={`rounded-lg px-3 py-1.5 text-sm ${view === v ? "bg-blue-600 text-white" : "bg-neutral-100 dark:bg-neutral-900"}`}>{v[0].toUpperCase() + v.slice(1)}</button>)}
      <label className="ml-auto flex items-center gap-2 text-xs text-neutral-500"><input type="checkbox" checked={shiftLinked} onChange={(e) => setShiftLinked(e.target.checked)} />Shift linked open tasks when moving experiments</label>
    </div>
    <div className="grid gap-2 sm:grid-cols-4">
      <TextInput placeholder="Search plan…" value={search} onChange={(e) => setSearch(e.target.value)} />
      <Select value={kind} onChange={setKind} options={{ "": "Tasks and experiments", task: "Tasks", experiment: "Experiments" }} />
      <Select value={state} onChange={setState} options={{ open: "Open", all: "All statuses", closed: "Closed" }} />
      <Select value={manuscript} onChange={setManuscript} options={{ "": "All manuscripts", ...Object.fromEntries((manuscripts.data ?? []).map((m) => [m.id, m.title])) }} />
    </div>
    {(view === "month" || view === "week") && <>
      <div className="flex items-center gap-4 text-sm">
        <button onClick={() => { const d = dayDate(day); if (view === "month") { d.setDate(1); d.setMonth(d.getMonth() - 1); } else d.setDate(d.getDate() - 7); setDay(iso(d)); }}>← Previous</button>
        <button onClick={() => setDay(plan.data?.today ?? iso(new Date()))}>Today</button>
        <strong>{date.toLocaleDateString([], { month: "long", year: "numeric" })}</strong>
        <button onClick={() => { const d = dayDate(day); if (view === "month") { d.setDate(1); d.setMonth(d.getMonth() + 1); } else d.setDate(d.getDate() + 7); setDay(iso(d)); }}>Next →</button>
      </div>
      <div className="overflow-x-auto"><div className="grid min-w-[720px] grid-cols-7 gap-px overflow-hidden rounded-xl border border-neutral-200 bg-neutral-200 dark:border-neutral-800 dark:bg-neutral-800">
        {["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"].map((d) => <div key={d} className="bg-neutral-50 p-2 text-center text-xs dark:bg-neutral-950">{d}</div>)}
        {days.map((d) => <div key={d} onDragOver={(e) => { if (!readOnly) e.preventDefault(); }} onDrop={(e) => onDrop(e, { date: d })}
          className={`min-h-28 bg-white p-1 dark:bg-neutral-950 ${dayDate(d).getMonth() !== date.getMonth() && view === "month" ? "opacity-60" : ""}`}>
          <button disabled={readOnly} onClick={() => setSelected({ kind: kind === "experiment" ? "experiment" : "task", date: d })}
            className={`mb-1 rounded px-2 py-1 text-xs ${d === plan.data?.today ? "bg-blue-600 text-white" : "text-neutral-500"}`}>{dayDate(d).getDate()}</button>
          {items.filter((i) => i.date === d).map(card)}
        </div>)}
      </div></div>
      {!!items.filter((i) => !i.date).length && <section><h2 className="mb-2 text-sm font-medium">Unscheduled</h2><div className="grid gap-2 sm:grid-cols-3">{items.filter((i) => !i.date).map(card)}</div></section>}
    </>}
    {view === "board" && <div className="grid gap-3 md:grid-cols-3">{[["todo", "To do / planned"], ["doing", "In progress"], ["done", "Done"]].map(([column, title]) =>
      <section key={column} onDragOver={(e) => { if (!readOnly) e.preventDefault(); }} onDrop={(e) => onDrop(e, { column })}
        className="min-h-64 rounded-xl bg-neutral-50 p-3 dark:bg-neutral-900">
        <h2 className="mb-3 text-sm font-semibold">{title} ({items.filter((i) => i.column === column).length})</h2>{items.filter((i) => i.column === column).map(card)}
      </section>)}</div>}
    {view === "list" && <div>{[...items].sort((a, b) => (a.date || "9999").localeCompare(b.date || "9999") || a.title.localeCompare(b.title)).map(card)}</div>}
    {!items.length && !plan.isLoading && <p className="py-4 text-center text-sm text-neutral-500">No items match these filters.</p>}
    {plan.isLoading && <p className="text-sm text-neutral-500">Loading planner…</p>}
    {selected && ready.isSuccess && <ItemEditor key={`${selected.kind}:${selected.id ?? selected.date ?? "new"}`} selection={selected} readOnly={readOnly} onClose={() => {
      setSelected(null); if (window.location.pathname === "/plan" && window.location.search) window.history.replaceState(null, "", "/plan");
    }} />}
  </div></div>;
}
