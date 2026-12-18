import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import ReactMarkdown, { defaultUrlTransform } from "react-markdown";
import remarkGfm from "remark-gfm";
import { api, del, documentRequest, downloadDraft, patch, post, put, type ReadyResponse } from "../api";
import { allowNavigation, useDraftGuard } from "../lib/navigationGuard";
import { ErrorNote, Field, Modal, Select, TextArea, TextInput } from "../components/labForm";
import { privateClipImage } from "../lib/privateClipImage";

interface Note { id: string; title: string; folder: string | null; experiment: string | null; preview: string; modified: number }
interface Folder { id: string; name: string; count: number }
export function splitNote(raw: string): { title: string; body: string } {
  let title = "";
  const fm = raw.match(/^---\n([\s\S]*?)\n---\n?/);
  if (fm) {
    title = fm[1].split("\n").find((l) => l.startsWith("title:"))?.slice(6).trim().replace(/^["']|["']$/g, "") ?? "";
    raw = raw.slice(fm[0].length);
  }
  raw = raw.replace(/^\n+/, "");
  const heading = raw.match(/^#\s+(.+?)\s*\n/);
  if (!title && heading) title = heading[1];
  if (heading && heading[1].trim() === title.trim()) raw = raw.slice(heading[0].length).replace(/^\n+/, "");
  return { title, body: raw };
}
function mentionUrl(url: string) {
  const m = url.match(/^mention:(task|experiment|manuscript|paper|note|memory):(.+)$/);
  if (!m) return privateClipImage(defaultUrlTransform(url));
  const id = encodeURIComponent(m[2]);
  if (m[1] === "task" || m[1] === "experiment") return `/plan?open=${m[1]}:${id}`;
  if (m[1] === "note") return `/research/notes?note=${id}`;
  if (m[1] === "paper") return `/research/paper/${id}/view`;
  return "#";
}
function NoteEditor({ id, data, revision, readOnly, onDeleted }: { id: string; data: string; revision: string; readOnly: boolean; onDeleted: () => void }) {
  const parsed = splitNote(data);
  const qc = useQueryClient();
  const [draft, setDraft] = useState<{ title: string; body: string; revision: string } | null>(null);
  const { title, body } = draft ?? parsed;
  const path = `/rag/notes/${encodeURIComponent(id)}`;
  const [reloadError, setReloadError] = useState("");
  const [reloading, setReloading] = useState(false);
  const [preview, setPreview] = useState(readOnly);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [notice, setNotice] = useState("");
  const save = useMutation({
    mutationFn: () => documentRequest<{ synced: boolean; experiment: string | null }>(path, { title, content: body, base_revision: draft?.revision ?? revision }),
    onSuccess: async ({ data: v }) => {
      await qc.invalidateQueries({ queryKey: ["note", id] });
      if (qc.getQueryState(["note", id])?.status === "error") {
        setReloadError("Saved, but could not reload the note. Keep a copy before reloading.");
        return;
      }
      setDraft(null);
      setNotice(v.synced ? "Saved and synced to the experiment." : v.experiment ? "Saved locally. The experiment could not be updated." : "Saved.");
      qc.invalidateQueries({ queryKey: ["notes"] });
      qc.invalidateQueries({ queryKey: ["plan"] });
    },
  });
  const remove = useMutation({ mutationFn: () => del(path), onSuccess: () => {
    qc.invalidateQueries({ queryKey: ["notes"] }); qc.invalidateQueries({ queryKey: ["note-folders"] }); onDeleted();
  } });
  const pending = save.isPending || remove.isPending || reloading;
  useDraftGuard(!!draft, pending, "Discard unsaved changes to this note?");
  function change(next: { title: string; body: string }) {
    setDraft({ ...next, revision: draft?.revision ?? revision });
    setNotice(""); setConfirmDelete(false);
  }
  async function reload() {
    if (!window.confirm("Discard the local draft and reload this note?")) return;
    setReloading(true);
    try {
      await qc.refetchQueries({ queryKey: ["note", id] }, { throwOnError: true });
      setDraft(null); setReloadError(""); save.reset(); setNotice("");
    } catch (e) { setReloadError((e as Error).message); }
    finally { setReloading(false); }
  }
  return <section className="min-w-0 flex-1 rounded-xl border border-neutral-200 p-4 dark:border-neutral-800">
    <ErrorNote>{reloadError || save.error?.message || remove.error?.message}</ErrorNote>
    {draft && <div className="mb-2 text-sm" role="status">
      {save.isPending ? "Saving…" : "Unsaved note"}
      {(save.isError || reloadError) && <>
        <button className="ml-3 underline" onClick={() => downloadDraft(`${id}-draft.md`, `# ${title}\n\n${body}`)}>Download draft</button>
        <button className="ml-3 underline" disabled={pending} onClick={reload}>Reload saved note</button>
      </>}
    </div>}
    <div className="flex flex-wrap items-center gap-2">
      <div className="min-w-40 flex-1"><TextInput aria-label="Note title" disabled={readOnly || pending} value={title} onChange={(e) => change({ title: e.target.value, body })} /></div>
      <button disabled={readOnly || pending || !draft} onClick={() => save.mutate()} className="rounded-lg bg-blue-600 px-3 py-2 text-sm text-white disabled:opacity-50">Save note</button>
      <button onClick={() => setPreview(!preview)} className="rounded-lg border border-neutral-300 px-3 py-2 text-sm dark:border-neutral-700">{preview ? "Editor" : "Preview"}</button>
      <button disabled={readOnly || pending || !!draft} onClick={() => setConfirmDelete(true)} className="text-sm text-red-600 disabled:opacity-50">Delete</button>
    </div>
    {notice && <p role="status" className="mt-2 text-sm text-emerald-600">{notice}</p>}
    {confirmDelete && <div className="my-3 rounded-lg border border-red-300 p-3 text-sm">
      <p>Delete this note? An experiment's saved notes remain in its experiment record.</p>
      <button disabled={readOnly || pending || !!draft} onClick={() => remove.mutate()} className="mr-3 mt-2 text-red-600">Confirm delete</button><button onClick={() => setConfirmDelete(false)}>Cancel</button>
    </div>}
    {preview ? <div className="prose mt-4 max-w-none dark:prose-invert"><ReactMarkdown remarkPlugins={[remarkGfm]} urlTransform={mentionUrl}>{body}</ReactMarkdown></div>
      : <TextArea aria-label="Note content" disabled={readOnly || pending} rows={24} className="mt-3 font-mono" value={body} onChange={(e) => change({ title, body: e.target.value })} />}
  </section>;
}
export default function NotesPage() {
  const qc = useQueryClient();
  const [selected, setSelected] = useState<string | null>(() => new URLSearchParams(window.location.search).get("note"));
  const [folder, setFolder] = useState("");
  const [search, setSearch] = useState("");
  const [newNote, setNewNote] = useState(false);
  const [noteTitle, setNoteTitle] = useState("");
  const [editFolder, setEditFolder] = useState<{ id?: string; name: string } | null>(null);
  const [deleteFolder, setDeleteFolder] = useState(false);
  const ready = useQuery({ queryKey: ["ready"], queryFn: () => api<ReadyResponse>("/ready") });
  const readOnly = ready.data?.allow_writes !== true;
  const notes = useQuery({ queryKey: ["notes"], queryFn: () => api<Note[]>("/rag/notes") });
  const folders = useQuery({ queryKey: ["note-folders"], queryFn: () => api<Folder[]>("/rag/notes/folders") });
  const detail = useQuery({ queryKey: ["note", selected], queryFn: () => documentRequest<{ id: string; content: string }>(`/rag/notes/${encodeURIComponent(selected!)}`), enabled: !!selected });
  const changed = () => { qc.invalidateQueries({ queryKey: ["notes"] }); qc.invalidateQueries({ queryKey: ["note-folders"] }); };
  const create = useMutation({
    mutationFn: () => post<{ id: string }>("/rag/notes", { title: noteTitle || "Untitled Note", folder: folder && folder !== "unfiled" ? folder : null }),
    onSuccess: (v) => { changed(); if (allowNavigation()) setSelected(v.id); setNewNote(false); setNoteTitle(""); },
  });
  const folderSave = useMutation({
    mutationFn: () => editFolder?.id ? put(`/rag/notes/folders/${editFolder.id}`, { name: editFolder.name }) : post("/rag/notes/folders", { name: editFolder?.name }),
    onSuccess: () => { changed(); setEditFolder(null); },
  });
  const folderRemove = useMutation({
    mutationFn: () => del(`/rag/notes/folders/${folder}`), onSuccess: () => { changed(); setFolder(""); setDeleteFolder(false); },
  });
  const move = useMutation({ mutationFn: (folder: string) => patch(`/rag/notes/${selected}/folder`, { folder: folder || null }), onSuccess: changed });
  const current = notes.data?.find((n) => n.id === selected);
  const rows = (notes.data ?? []).filter((n) => (!folder || (folder === "unfiled" ? !n.folder : n.folder === folder)) &&
    `${n.title} ${n.preview}`.toLowerCase().includes(search.toLowerCase()));
  return <div className="h-full overflow-y-auto p-6"><div className="mx-auto max-w-7xl space-y-4">
    <header className="flex flex-wrap justify-between gap-3"><div><h1 className="text-2xl font-semibold">Notes</h1><p className="mt-1 text-sm text-neutral-500">Plain Markdown files, folders, and linked experiment notes</p></div>
      <div className="flex gap-2"><button disabled={readOnly} onClick={() => setNewNote(true)} className="rounded-lg bg-blue-600 px-3 py-2 text-sm text-white disabled:opacity-50">New note</button>
        <button disabled={readOnly} onClick={() => setEditFolder({ name: "" })} className="rounded-lg border border-neutral-300 px-3 py-2 text-sm disabled:opacity-50 dark:border-neutral-700">New folder</button></div>
    </header>
    {readOnly && <p className="text-sm text-amber-600">Read-only mode — existing notes are available; edits are disabled.</p>}
    <ErrorNote>{notes.error?.message || folders.error?.message || detail.error?.message || move.error?.message || folderRemove.error?.message}</ErrorNote>
    <div className="grid gap-4 lg:grid-cols-[18rem_1fr]">
      <aside className="space-y-2">
        <TextInput placeholder="Search notes…" value={search} onChange={(e) => setSearch(e.target.value)} />
        <Select value={folder} onChange={setFolder} options={{ "": `All notes (${notes.data?.length ?? 0})`, unfiled: "Unfiled", ...Object.fromEntries((folders.data ?? []).map((f) => [f.id, `${f.name} (${f.count})`])) }} />
        {folder && folder !== "unfiled" && <div className="flex gap-3 text-xs">
          <button disabled={readOnly} onClick={() => setEditFolder({ id: folder, name: folders.data?.find((f) => f.id === folder)?.name ?? "" })}>Rename folder</button>
          <button disabled={readOnly} onClick={() => setDeleteFolder(true)} className="text-red-600">Delete folder</button>
        </div>}
        {deleteFolder && <div className="rounded border border-red-300 p-2 text-xs">Delete the folder and keep its notes unfiled?
          <button onClick={() => folderRemove.mutate()} className="m-2 text-red-600">Confirm</button><button onClick={() => setDeleteFolder(false)}>Cancel</button></div>}
        {rows.map((n) => <button key={n.id} onClick={() => { if (n.id !== selected && allowNavigation()) setSelected(n.id); }} className={`block w-full rounded-lg border p-3 text-left ${selected === n.id ? "border-blue-500" : "border-neutral-200 dark:border-neutral-800"}`}>
          <strong className="block text-sm">{n.title}</strong><span className="mt-1 line-clamp-2 block text-xs text-neutral-500">{n.preview}</span>
          {n.experiment && <span className="mt-1 block text-xs text-blue-500">Experiment {n.experiment}</span>}
        </button>)}
        {!rows.length && !notes.isLoading && <p className="py-4 text-sm text-neutral-500">No notes found.</p>}
      </aside>
      <div className="min-w-0">
        {selected && <div className="mb-2 flex flex-wrap items-center gap-3 text-sm">
          <label className="flex-1"><span className="sr-only">Move to folder</span><Select value={current?.folder ?? ""} onChange={(v) => { if (!readOnly) move.mutate(v); }}
            options={{ "": "Unfiled", ...Object.fromEntries((folders.data ?? []).map((f) => [f.id, f.name])) }} /></label>
          {current?.experiment && <a href={`/plan?open=experiment:${encodeURIComponent(current.experiment)}`} className="text-blue-600">Open experiment ↗</a>}
        </div>}
        {detail.data ? <NoteEditor key={detail.data.data.id} id={detail.data.data.id} data={detail.data.data.content} revision={detail.data.revision} readOnly={readOnly} onDeleted={() => setSelected(null)} />
          : <p className="p-8 text-sm text-neutral-500">{detail.isLoading ? "Loading note…" : "Choose a note to read or edit."}</p>}
      </div>
    </div>
    {newNote && <Modal title="New note" onClose={() => setNewNote(false)}><ErrorNote>{create.error?.message}</ErrorNote><Field label="Title"><TextInput value={noteTitle} onChange={(e) => setNoteTitle(e.target.value)} /></Field>
      <button disabled={create.isPending || readOnly} onClick={() => create.mutate()} className="mt-3 rounded-lg bg-blue-600 px-3 py-2 text-sm text-white">Create note</button></Modal>}
    {editFolder && <Modal title={editFolder.id ? "Rename folder" : "New folder"} onClose={() => setEditFolder(null)}><ErrorNote>{folderSave.error?.message}</ErrorNote><Field label="Name"><TextInput value={editFolder.name} maxLength={60} onChange={(e) => setEditFolder({ ...editFolder, name: e.target.value })} /></Field>
      <button disabled={folderSave.isPending || readOnly} onClick={() => folderSave.mutate()} className="mt-3 rounded-lg bg-blue-600 px-3 py-2 text-sm text-white">Save folder</button></Modal>}
  </div></div>;
}
