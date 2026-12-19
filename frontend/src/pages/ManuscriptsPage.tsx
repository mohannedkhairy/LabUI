import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState, type MouseEvent } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, post, put, type ReadyResponse } from "../api";
import { ManuscriptDetails, manuscriptDetails } from "../components/ManuscriptDetails";
import { ManuscriptEvidence } from "../components/ManuscriptEvidence";
import { useDraftGuard } from "../lib/navigationGuard";
import { paperReaderHref } from "../lib/paperLinks";
import type { Manuscript, PaperClip } from "../types";

type Actions = {
  follow: (event: MouseEvent<HTMLAnchorElement>, href: string) => void;
  navigate: (href: string) => void;
};
type RecordData = Manuscript & { revision: string };
type Link = (href: string, label: string, style?: string) => React.ReactNode;

function stringList(raw: string) {
  try {
    const items: unknown = JSON.parse(raw);
    if (Array.isArray(items) && items.every(t => typeof t === "string")) return items as string[];
  } catch { /* Preserve invalid legacy data until it can be repaired. */ }
  return null;
}

function safeLink(value: string) {
  const authority = /^https?:\/\/([^/?#]+)/.exec(value)?.[1];
  if (!authority || authority.includes("@") || authority.endsWith(":") || /[\s\\\x00-\x1f\x7f]/.test(value)) return false;
  try {
    const url = new URL(value);
    return !!url.hostname && url.port !== "0" && !url.username && !url.password;
  } catch { return false; }
}

function FileLinks({ urls }: { urls: string[] }) {
  const native = typeof window !== "undefined" && !!window.__TAURI_INTERNALS__;
  const [manual, setManual] = useState("");
  const [copied, setCopied] = useState("");
  return <div className="flex flex-wrap gap-3 text-xs">
    {urls.filter(safeLink).map((url, i) => <span key={i}>
      <a href={url} target="_blank" rel="noopener noreferrer" title={url} className="underline underline-offset-4"
        onClick={async event => {
          if (!native) return;
          event.preventDefault();
          setManual("");
          try { await invoke("open_manuscript_link", { url }); }
          catch { setManual(url); }
        }}>
        File {i+1} · {new URL(url).hostname} ↗</a>
      {native &&
        <button type="button" className="ml-2 underline" onClick={async () => {
          setManual("");
          try { await navigator.clipboard.writeText(url); setCopied(url); }
          catch { setManual(url); }
        }}>{copied === url ? "Copied" : "Copy link"}</button>}
    </span>)}
    {manual && <span role="status" className="break-all select-all">Copy manually · {manual}</span>}
  </div>;
}

export function Registry({ rows, link, status }: { rows: Manuscript[]; link: Link; status?: string | null }) {
  const published = rows.filter(row => row.is_published).length;
  const filter = status === "published" || status === "in-progress" ? status : "";
  const visible = filter ? rows.filter(row => !!row.is_published === (filter === "published")) : rows;
  return <div className="home-tile overflow-x-auto">
    <nav aria-label="Manuscript status" className="mb-4 flex flex-wrap gap-4 text-sm">
      {[["", `All · ${rows.length}`], ["in-progress", `In progress · ${rows.length - published}`],
        ["published", `Published · ${published}`]].map(([key,label]) =>
          <span key={key}>{filter === key ? <strong aria-current="page">{label}</strong>
            : link(key ? "/manuscripts?status=" + key : "/manuscripts", label)}</span>)}
    </nav>
    {!visible.length ? <p>No manuscripts {filter === "published" ? "published" : "in progress"}.</p> :
    <table className="w-full text-left text-sm">
      <caption className="sr-only">Manuscripts in the submission tracker</caption>
      <thead className="settings-muted"><tr>{["Title","ID","Principal claim","Techniques","Added","Actions"].map(name =>
        <th key={name} scope="col" className="pb-3 pr-4 font-medium">{name}</th>)}</tr></thead>
      <tbody>{visible.map(row => {
        const id = encodeURIComponent(row.id);
        const tags = stringList(row.techniques_json);
        const authors = stringList(row.authors_json ?? "[]");
        const files = stringList(row.file_links_json ?? "[]");
        return <tr key={row.id} className="border-t border-[var(--line)]">
          <th scope="row" className="min-w-44 max-w-xs py-4 pr-4 font-medium break-words">
            {row.title}
            <div><span className="home-chip">{row.is_published ? "Published" : "In progress"}</span></div>
            <div className="settings-muted space-y-1 text-xs font-normal">
              {!!authors?.length && <p>{authors.join(" · ")}</p>}
              {row.corresponding_author && <p>Corresponding · {row.corresponding_author}</p>}
              {row.target_journal && <p>Target · {row.target_journal}</p>}
              {(!authors || !files || !files.every(safeLink)) && <p>Check record</p>}
              {!!files?.length && <FileLinks urls={files} />}
            </div>
          </th>
          <td className="settings-muted max-w-32 pr-4 font-mono text-xs break-all">{row.id}</td>
          <td className="min-w-40 max-w-xs pr-4"><span className="line-clamp-3">{row.principal_claim}</span></td>
          <td className="pr-4">{tags ? <div className="flex flex-wrap gap-1">
            {tags.slice(0,3).map((t,i) => <span key={i} className="home-chip">{t}</span>)}
            {tags.length > 3 && <span>+{tags.length-3}</span>}</div> : "Check record"}</td>
          <td className="settings-muted whitespace-nowrap pr-4">{row.created_at.slice(0,10)}</td>
          <td><div className="flex flex-wrap gap-3">
            {link("/research/chat?project=manuscript:" + id,"Ask about manuscript")}
            {!row.is_published && link("/recommend?ms=" + id,"Recommend")}
            {link("/manuscripts/" + id + "/edit","Edit")}
            {link("/lab?ms=" + id,"Evidence")}
            {link("/submissions?ms=" + id,"History")}
          </div></td>
        </tr>;
      })}</tbody>
    </table>}
  </div>;
}

export function Clips({ id, link }: { id: string; link: Link }) {
  const clips = useQuery({ queryKey:["manuscript-clips", id],
    queryFn: () => api<PaperClip[]>("/rag/clips?manuscript_id=" + encodeURIComponent(id)) });
  return <aside className="home-tile self-start space-y-3 text-sm">
    <h2 className="text-xl">Attached clips</h2>
    {clips.isLoading && <p role="status">Loading clips…</p>}
    {clips.error && <p role="alert">{clips.error.message}</p>}
    {!clips.data?.length && clips.isSuccess && <p className="settings-muted">Attach highlights and figures from the paper reader.</p>}
    {clips.data?.map(c => <div key={c.clip_id} className="border-t border-[var(--line)] pt-3">
      {link(paperReaderHref(c.paper_id,c.page), (c.type === "figure" ? "Figure" : "Highlight") + " · " + c.paper_id + " · p. " + c.page)}
      <p className="line-clamp-4">{c.text}</p>{c.note && <p className="settings-muted">{c.note}</p>}
    </div>)}
  </aside>;
}

function Editor({ record, writable, link, navigate }: {
  record?: RecordData; writable: boolean; link: Link; navigate: Actions["navigate"];
}) {
  // Pin both the initial fields and their revision while the user is typing.
  const [base] = useState(record);
  const tags = stringList(base?.techniques_json ?? "[]");
  const authors = stringList(base?.authors_json ?? "[]");
  const files = stringList(base?.file_links_json ?? "[]");
  const readable = !!(tags && authors && files);
  const original = { authors:authors?.join("\n") ?? "", file_links:files?.join("\n") ?? "",
    corresponding_author:base?.corresponding_author ?? "", target_journal:base?.target_journal ?? "",
    ms_id:base?.id ?? "", title:base?.title ?? "", abstract:base?.abstract ?? "",
    principal_claim:base?.principal_claim ?? "", techniques:tags?.join(", ") ?? "", bibtex_key:base?.bibtex_key ?? "" };
  const [form, setForm] = useState(original);
  const [editingEvidence, setEditingEvidence] = useState(false);
  const qc = useQueryClient();
  const save = useMutation({
    mutationFn: () => {
      const fields = { ...form, title: form.title.trim(), bibtex_key: form.bibtex_key.trim() || null,
        ...manuscriptDetails(form),
        techniques: form.techniques === original.techniques ? tags : form.techniques.split(",").map(t => t.trim()).filter(Boolean) };
      return base ? put<{id:string}>("/manuscripts/" + encodeURIComponent(base.id), { ...fields, base_revision: base.revision })
        : post<{id:string}>("/manuscripts", fields);
    },
    onSuccess() {
      for (const key of ["manuscripts","manuscript","dashboard","workspace","journal-fit","submissions","submission","publications"])
        void qc.invalidateQueries({ queryKey:[key] });
    },
  });
  const dirty = JSON.stringify(form) !== JSON.stringify(original);
  useDraftGuard(dirty && !save.isSuccess, save.isPending, "Discard unsaved manuscript changes?");
  useEffect(() => { if (save.isSuccess) navigate("/manuscripts"); }, [save.isSuccess, navigate]);
  const field = (key: keyof typeof form) => ({
    name:key, value:form[key], onChange:(e: React.ChangeEvent<HTMLInputElement | HTMLTextAreaElement>) =>
      setForm({ ...form, [key]:e.target.value }), className:"settings-field mt-1",
  });
  const valid = !editingEvidence && !!(form.title.trim() && form.abstract.trim() && form.principal_claim.trim() && readable);
  const busy = save.isPending || save.isSuccess;
  return <div className="grid gap-5 lg:grid-cols-[minmax(0,3fr)_minmax(20rem,2fr)]">
    <form className="home-tile min-w-0 self-start text-sm" onSubmit={e => {
      e.preventDefault();
      if (writable && valid && !busy) save.mutate();
    }}>
      {base && <p className="settings-muted mb-4 break-all">Manuscript ID · {base.id}</p>}
      {!readable && <p role="alert">A saved list is unreadable. Editing is disabled to preserve the original record.</p>}
      {base && record?.revision !== base.revision && <p role="alert">The saved record changed. Copy your edits before reopening.</p>}
      <fieldset className="grid gap-4" disabled={!writable || busy || !readable}>
        {!base && <label>Manuscript ID (optional)<input {...field("ms_id")} maxLength={128} placeholder="Leave blank to generate an ID" /></label>}
        <label>Title<input {...field("title")} required /></label>
        <label>Abstract<textarea {...field("abstract")} rows={8} required /></label>
        <label>Principal claim<input {...field("principal_claim")} required /></label>
        <label>Techniques (comma-separated)<input {...field("techniques")} /></label>
        <label>BibTeX key (optional)<input {...field("bibtex_key")} /></label>
        <ManuscriptDetails form={form} onChange={details => setForm({ ...form, ...details })} />
      </fieldset>
      {files && !files.every(safeLink) && <p role="alert">Check the saved file addresses. Only valid links can open.</p>}
      {!!files?.length && <div className="mt-2 flex items-center gap-3">Saved files <FileLinks urls={files} /></div>}
      {save.error && <p className="mt-3" role="alert">{save.error.message}</p>}
      {editingEvidence && <p className="settings-muted mt-3">Finish editing linked papers before saving the manuscript.</p>}
      <div className="mt-5 flex flex-wrap items-center gap-4">
        {writable && <button className="settings-button home-signal" disabled={!valid || busy}>
          {save.isPending ? "Saving…" : base ? "Save changes" : "Save manuscript"}</button>}
        {link("/manuscripts",writable ? "Cancel" : "Back to manuscripts")}
        {base && link("/recommend?ms=" + encodeURIComponent(base.id),"Recommend journals")}
      </div>
    </form>
    {base && <div className="min-w-0 space-y-5">
      <ManuscriptEvidence manuscript={{ id: base.id, title: form.title, principal_claim: form.principal_claim, abstract: form.abstract }}
        writable={writable && !busy} link={link} onEditing={setEditingEvidence} />
      <Clips id={base.id} link={link} />
    </div>}
  </div>;
}

export default function ManuscriptsPage({follow, navigate}: Actions) {
  const creating = location.pathname === "/manuscripts/new";
  const id = location.pathname.split("/")[2];
  const editing = !creating && !!id;
  const ready = useQuery({ queryKey:["ready"], queryFn:() => api<ReadyResponse>("/ready") });
  const writable = ready.data?.allow_writes === true;
  const list = useQuery({ queryKey:["manuscripts"], queryFn:() => api<Manuscript[]>("/manuscripts"), enabled:!id });
  const detail = useQuery({ queryKey:["manuscript","edit",id], queryFn:() => api<RecordData>("/manuscripts/" + id),
    enabled:editing, retry:false, gcTime:0 });
  const link: Link = (href,label,style="underline underline-offset-4") =>
    <a className={style} href={href} onClick={e => follow(e,href)}>{label}</a>;
  const query = editing ? detail : list;
  return <div className="h-full overflow-y-auto p-4 sm:p-6">
    <div className="mx-auto max-w-7xl space-y-5">
      <header className="flex flex-wrap items-center justify-between gap-3">
        <div><h1 className="text-3xl">{creating ? "Add manuscript" : editing ? (writable ? "Edit manuscript" : "Manuscript") : "Manuscripts"}</h1>
          <p className="settings-muted mt-1 text-sm">Submission tracker records · {link("/write","Open writing projects")}</p></div>
        {!id && writable && link("/manuscripts/new","+ Add manuscript","settings-button home-signal text-sm")}
      </header>
      {ready.error && <p role="alert">{ready.error.message}</p>}
      {ready.isSuccess && !writable && <p role="status">This library is read-only.</p>}
      {!creating && query.isLoading && <p role="status">Loading manuscripts…</p>}
      {!creating && query.error && <p role="alert">{query.error.message} {link("/manuscripts","All manuscripts")}</p>}
      {creating || editing ? (creating || detail.data) && <Editor key={id} record={editing ? detail.data : undefined}
        writable={writable} navigate={navigate} link={link} /> :
        list.data && (list.data.length ? <Registry rows={list.data} link={link} status={new URLSearchParams(location.search).get("status")} /> :
          <div className="home-tile text-center"><p>No manuscripts yet.</p>
            {writable && link("/manuscripts/new","Add your first manuscript")}</div>)}
    </div>
  </div>;
}
