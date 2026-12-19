import { useEffect, useMemo, useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { Editor } from "codemirror";
import { SectionPhrases, insertFrame } from "../components/PhraseBank";
import ManuscriptEditor from "../components/ManuscriptEditor";
import ModuleIcon from "../components/ModuleIcon";
import ManuscriptPreview, { type Follow } from "../components/ManuscriptPreview";
import { citationKey, type Citation, type Reference } from "../lib/writingCitations";
import { paperReaderHref } from "../lib/paperLinks";
import { api, download, documentRequest, downloadDraft, post, put, upload, type ReadyResponse } from "../api";
import { allowNavigation, useDraftGuard } from "../lib/navigationGuard";

interface WritingFile {
  slug: string;
  title: string;
  sort_order?: number;
  page_style?: string;
  words?: number;
  read_error?: string;
  word_count?: number;
  content?: string;
  cites?: string[];
  links?: { slug: string; label: string }[];
  backlinks?: string[];
}
interface Project {
  id: string;
  slug: string;
  title: string;
  jfr_manuscript_id?: string | null;
  principal_claim: string;
  techniques: string;
  files: WritingFile[];
  total_words?: number;
  updated_at: number;
}
interface AuditMarker {
  label: string;
  n: number;
  rate: number;
  low: number | null;
  high: number | null;
  verdict: "ok" | "low" | "high";
}
interface AuditReport {
  resolved_citations?: number;
  unresolved_keys?: string[];
  ok: boolean;
  error?: string;
  words?: number;
  read_error?: string;
  sentences?: number;
  paragraphs?: number;
  summary?: string;
  markers?: AuditMarker[];
  hard_flags?: { kind: string; match: string; context: string }[];
  section?: { name: string; rows: AuditMarker[]; note?: string | null } | null;
}

// M4 writing workspace: project/file tree, markdown editor + live preview,
// library citations, audit against the installed writing standard, exports.
export default function WritingPage({ follow }: { follow: Follow }) {
  const qc = useQueryClient();
  const [projectId, setProjectId] = useState<string | null>(() => window.location.pathname.match(/^\/write\/([\w-]+)$/)?.[1] ?? null);
  const [slug, setSlug] = useState<string | null>(null);
  const [edit, setEdit] = useState<{ text: string; revision: string } | null>(null);
  const [saveError, setSaveError] = useState("");
  const [reloading, setReloading] = useState(false);
  const [exporting, setExporting] = useState(false);
  const saving = useRef(false);
  const dirty = edit !== null;
  const [preview, setPreview] = useState(() => window.innerWidth >= 1280);
  const [showPanel, setShowPanel] = useState(false);
  const [citeQ, setCiteQ] = useState("");
  const [audit, setAudit] = useState<AuditReport | null>(null);
  const [notice, setNotice] = useState("");
  const [newProject, setNewProject] = useState("");
  const [newSection, setNewSection] = useState<string | null>(null);
  const editorRef = useRef<Editor | null>(null);
  const [focus, setFocus] = useState(false);
  const newRequested = new URLSearchParams(window.location.search).get("new") === "project";
  const [tree, setTree] = useState(() => newRequested && window.innerWidth < 1024);
  const projectInput = useRef<HTMLInputElement>(null);
  const immediate = useRef(false);
  const [operation, setOperation] = useState(false);
  const ready = useQuery({ queryKey: ["ready"], queryFn: () => api<ReadyResponse>("/ready") });
  const writable = ready.data?.allow_writes === true;

  useEffect(() => {
    if (newRequested && writable) projectInput.current?.focus();
  }, [newRequested, writable]);

  const projects = useQuery({
    queryKey: ["writing-projects"],
    queryFn: () => api<Project[]>("/rag/projects"),
  });

  useEffect(() => {
    if (!projectId && projects.data?.length) setProjectId(projects.data[0].id);
  }, [projects.data, projectId]);

  const project = useQuery({
    queryKey: ["writing-project", projectId],
    queryFn: () => api<Project>(`/rag/projects/${projectId}`),
    enabled: !!projectId,
  });

  useEffect(() => {
    if (!slug && project.data?.files?.length) setSlug(project.data.files[0].slug);
  }, [project.data, slug]);

  const filePath = `/rag/projects/${projectId}/files/${encodeURIComponent(slug ?? "")}`;
  const file = useQuery({
    queryKey: ["writing-file", projectId, slug],
    queryFn: () => documentRequest<WritingFile>(filePath),
    enabled: !!projectId && !!slug,
  });
  const draft = edit?.text ?? file.data?.data.content ?? "";

  const citations = useQuery({
    queryKey: ["writing-citations", projectId],
    queryFn: () => api<{ citations: Reference[] }>(`/rag/projects/${projectId}/citations`),
    enabled: !!projectId,
  });

  const save = useMutation({
    mutationFn: async (snapshot: NonNullable<typeof edit>) => {
      await qc.cancelQueries({ queryKey: ["writing-file", projectId, slug] });
      return documentRequest<WritingFile>(filePath, { content: snapshot.text, base_revision: snapshot.revision });
    },
    onSuccess: (saved, snapshot) => {
      qc.setQueryData(["writing-file", projectId, slug], saved);
      setEdit((current) => current && current.text !== snapshot.text ? { ...current, revision: saved.revision } : null);
      setSaveError("");
      setNotice("Saved");
      qc.invalidateQueries({ queryKey: ["writing-project", projectId] });
      qc.invalidateQueries({ queryKey: ["writing-projects"] });
      qc.invalidateQueries({ queryKey: ["writing-citations", projectId] });
    },
    onError: (e: Error) => setSaveError(e.message),
    onSettled: () => { saving.current = false; },
  });

  function saveDraft() {
    if (!edit || !editable || saving.current) return;
    saving.current = true;
    save.mutate(edit);
  }
  async function reload() {
    if (saving.current || !window.confirm("Discard this local draft and reload the saved section?")) return;
    setReloading(true);
    try {
      await file.refetch({ throwOnError: true });
      setEdit(null); setSaveError(""); setNotice(""); setAudit(null);
      await Promise.all([project.refetch(), citations.refetch()]);
    } catch (e) { setSaveError((e as Error).message); }
    finally { setReloading(false); }
  }
  function selectSection(id: string, section: string | null) {
    setEdit(null); setSaveError(""); setNotice(""); setAudit(null); setCiteQ("");
    setProjectId(id); setSlug(section); setTree(false); setNewSection(null); immediate.current = false;
    if (id !== projectId) setNewProject("");
    if (newRequested || window.location.pathname.startsWith("/write/")) {
      window.history.replaceState(null, "", `/write/${encodeURIComponent(id)}`);
    }
  }

  const createProject = useMutation({
    mutationFn: () => post<Project>("/rag/projects", { title: newProject || "Untitled manuscript" }),
    onSuccess: (p) => {
      selectSection(p.id, null);
      qc.invalidateQueries({ queryKey: ["writing-projects"] });
    },
    onError: (e: Error) => setNotice(e.message),
  });

  const createFile = useMutation({
    mutationFn: (title: string) =>
      post<WritingFile>(`/rag/projects/${projectId}/files`, { title }),
    onSuccess: (f) => {
      selectSection(projectId!, f.slug);
      qc.invalidateQueries({ queryKey: ["writing-projects"] });
      qc.invalidateQueries({ queryKey: ["writing-project", projectId] });
    },
    onError: (e: Error) => setNotice(e.message),
  });

  const runAudit = useMutation({
    mutationFn: () => api<AuditReport>(`${filePath}/audit`),
    onSuccess: (r) => {
      setAudit(r);
      setShowPanel(true); // on narrow windows the panel is an overlay
    },
    onError: (e: Error) => setNotice(e.message),
  });

  const switching = operation || createFile.isPending || createProject.isPending || reloading || runAudit.isPending || exporting;
  const editable = writable && !!file.data && !switching;
  useDraftGuard(dirty || !!newSection?.trim() || !!newProject.trim(), switching || save.isPending, "Discard unsaved manuscript changes?");
  function changeDraft(text: string, complete = false) {
    if (!editable || !file.data) return;
    immediate.current = complete;
    setEdit({ text, revision: edit?.revision ?? file.data.revision });
    setNotice(""); setAudit(null);
  }
  useEffect(() => {
    if (!edit || !editable || save.isPending || saveError) return;
    const timer = window.setTimeout(saveDraft, immediate.current ? 0 : 2500);
    return () => window.clearTimeout(timer);
  }, [edit, editable, save.isPending, saveError]);

  const citeQuery = useQuery({
    queryKey: ["cite-search", citeQ],
    queryFn: () => api<{ papers: Citation[] }>(`/rag/cite/search?q=${encodeURIComponent(citeQ)}&limit=8`),
    enabled: citeQ.trim().length >= 2,
  });

  function insert(text: string, citation = false) {
    const cm = editorRef.current;
    if (!cm || !editable) return;
    const { line, ch } = cm.getCursor();
    const lead = citation && !cm.somethingSelected() && /[\p{L}\p{N}_.@-]$/u.test(cm.getLine(line).slice(0,ch)) ? " " : "";
    cm.replaceSelection(lead + text, "end", citation ? "complete" : "+input");
    cm.focus();
    if (citation) { setCiteQ(""); setShowPanel(false); }
  }

  function select(slugToOpen: string) {
    if (projectId && slugToOpen !== slug && !saving.current && allowNavigation()) selectSection(projectId, slugToOpen);
  }

  async function perform(action: () => Promise<void>) {
    if (!writable || switching || saving.current) return;
    setOperation(true);
    try { await action(); }
    catch (error) { setNotice((error as Error).message); }
    finally { setOperation(false); }
  }

  function move(direction: number) {
    const order = files.map(f => f.slug);
    const base_order = [...order];
    const at = order.indexOf(slug ?? "");
    const to = at + direction;
    if (at < 0 || !order[to]) return;
    [order[at], order[to]] = [order[to], order[at]];
    void perform(async () => {
      await put("/rag/projects/" + projectId + "/files/order", { slugs: order, base_order });
      await Promise.all([project.refetch(), citations.refetch(), qc.invalidateQueries({queryKey:["writing-projects"]})]);
    });
  }

  function pushToTracker() {
    const current = project.data;
    if (!current || dirty) return;
    void perform(async () => {
      const linked = current.jfr_manuscript_id
        ? await api<{title:string; revision:string}>("/manuscripts/" + encodeURIComponent(current.jfr_manuscript_id))
        : null;
      const prompt = linked ? "Replace the title, abstract, claim and techniques of “" + linked.title + "” with this project’s values?"
        : "Create a manuscript in the local submission tracker? This copies the project title, abstract (or first section), claim and techniques.";
      if (!window.confirm(prompt)) return;
      const result = await post<{created:boolean}>("/rag/projects/" + projectId + "/push-jfr", { base_revision: linked?.revision });
      await project.refetch();
      for (const key of ["manuscripts","manuscript","dashboard","journal-fit"]) qc.invalidateQueries({ queryKey:[key] });
      setNotice(result.created ? "Manuscript added to the submission tracker." : "Linked manuscript updated.");
    });
  }

  function addFigure(image: File) {
    const cm = editorRef.current;
    if (!cm || !editable) return;
    if (image.size > 15 * 1024 * 1024) { setNotice("Choose a figure up to 15 MB."); return; }
    const from = cm.getCursor("from"), to = cm.getCursor("to");
    const form = new FormData();
    form.append("file", image);
    void perform(async () => {
      const asset = await upload<{url:string}>("/rag/projects/" + projectId + "/assets", form);
      // Keep the same selection throughout the upload. The editor is read-only
      // until the associated draft mutation has been applied.
      const alt = image.name.replace(/[\[\]\\\r\n]/g, " ");
      cm.replaceRange("\n![" + alt + "](" + asset.url + ")\n", from, to, "+input");
      setEdit({ text:cm.getValue(), revision:edit?.revision ?? file.data!.revision });
      setAudit(null);
    });
  }

  const words = useMemo(() => draft.split(/\s+/).filter(Boolean).length, [draft]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.altKey && !e.metaKey && !e.ctrlKey && ["KeyP","KeyF"].includes(e.code)) {
        e.preventDefault();
        if (e.code === "KeyP") setPreview(v => !v);
        else setFocus(v => !v);
      }
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "s") {
        e.preventDefault();
        saveDraft();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  const files = project.data?.files ?? [];
  const index = files.findIndex(f => f.slug === slug);
  const active = files.find((f) => f.slug === slug);

  return (
    <div className="relative flex h-full min-h-0 overflow-hidden">
      {/* projects + files */}
      <div className={`${tree ? "absolute inset-y-0 left-0 z-20 flex bg-[var(--surface)] shadow-xl" : focus ? "hidden" : "hidden lg:flex"} w-56 shrink-0 flex-col border-r border-neutral-200 dark:border-neutral-800`}>
        {tree && <button className="p-2 text-sm" onClick={() => setTree(false)}>Close sections</button>}
        <div className="border-b border-neutral-200 p-3 dark:border-neutral-800">
          <div className="flex gap-2">
            <input
              disabled={!writable || switching}
              ref={projectInput}
              value={newProject}
              onChange={(e) => setNewProject(e.target.value)}
              placeholder="New manuscript…"
              className="min-w-0 flex-1 rounded border border-neutral-300 bg-transparent px-2 py-1 text-sm dark:border-neutral-700"
            />
            <button
              aria-label="Create manuscript"
              onClick={() => createProject.mutate()}
              className="rounded bg-blue-600 px-2 py-1 text-sm text-white disabled:opacity-50"
              disabled={!writable || switching || dirty || save.isPending || newSection !== null}
            >
              +
            </button>
          </div>
        </div>
        <div className="overflow-y-auto p-2">
          {projects.data?.map((p) => (
            <div key={p.id} className="mb-1">
              <button
                onClick={() => {
                   if (p.id !== projectId && !saving.current && allowNavigation()) selectSection(p.id, null);
                }}
                className={`w-full rounded px-2 py-1.5 text-left text-sm ${
                  p.id === projectId
                    ? "bg-neutral-200 font-medium dark:bg-neutral-800"
                    : "hover:bg-neutral-100 dark:hover:bg-neutral-900"
                }`}
              >
                <span className="line-clamp-2">{p.title}</span>
                <span className="ml-1 text-xs text-neutral-400">{p.total_words ?? 0}w</span>
              </button>
              {p.id === projectId && (
                <div className="ml-2 mt-1 space-y-0.5 border-l border-neutral-200 pl-2 dark:border-neutral-800">
                  {files.map((f) => (
                    <button
                      key={f.slug}
                      onClick={() => select(f.slug)}
                      className={`block w-full truncate rounded px-2 py-1 text-left text-xs ${
                        f.slug === slug
                          ? "bg-blue-50 font-medium text-blue-700 dark:bg-blue-950 dark:text-blue-300"
                          : "text-neutral-600 hover:bg-neutral-100 dark:text-neutral-300 dark:hover:bg-neutral-900"
                      }`}
                    >
                      {f.title}
                      <span className="ml-1 text-neutral-400">{f.read_error ? "Unavailable" : (f.words ?? 0) + "w"}</span>
                    </button>
                  ))}
                  {newSection !== null ? (
                    <form
                      onSubmit={(e) => {
                        e.preventDefault();
                        const title = newSection.trim();
                        if (title && writable && !switching && !dirty && !saving.current) createFile.mutate(title);
                      }}
                      className="px-1 py-0.5"
                    >
                      <input
                        autoFocus
                        value={newSection}
                        onChange={(e) => setNewSection(e.target.value)}
                        disabled={switching}
                        onKeyDown={(e) => e.key === "Escape" && setNewSection(null)}
                        placeholder="Section title"
                        className="w-full rounded border border-neutral-300 bg-transparent px-1.5 py-0.5 text-xs dark:border-neutral-700"
                      />
                      <button className="text-xs underline" type="submit" disabled={switching || dirty}>Add</button>
                      <button className="ml-3 text-xs underline" type="button" disabled={switching} onClick={() => setNewSection(null)}>Cancel</button>
                    </form>
                  ) : (
                    <button
                      disabled={!writable || switching || dirty || save.isPending}
                      onClick={() => setNewSection("")}
                      className="block w-full rounded px-2 py-1 text-left text-xs text-blue-600 hover:bg-neutral-100 dark:hover:bg-neutral-900"
                    >
                      + section
                    </button>
                  )}
                </div>
              )}
            </div>
          ))}
          {projects.isSuccess && !projects.data.length && (
            <p className="p-2 text-xs text-neutral-500">
              No manuscripts yet. Create one above.
            </p>
          )}
        </div>
      </div>

      {/* editor */}
      <div className="flex min-w-0 flex-1 flex-col">
        <div className="flex flex-wrap items-center gap-1.5 border-b border-neutral-200 px-3 py-2 dark:border-neutral-800">
          <button className="text-xs lg:hidden" onClick={() => { setTree(true); setShowPanel(false); }}>Sections</button>
          <button className="text-xs" title="Alt+F" onClick={() => setFocus(v => !v)}>{focus ? "Exit focus" : "Focus"}</button>
          <div className="min-w-0 flex-1 truncate text-sm font-medium">
            {active?.title ?? "Select a section"}
            <span role="status" className="ml-2 text-xs">{save.isPending ? "Saving…" : dirty ? "Unsaved" : !writable && ready.data ? "Read-only" : notice === "Saved" ? "Saved" : ""}</span>
          </div>
          <span className="text-xs text-neutral-400">{words} words</span>
          <button
            onClick={() => setPreview((v) => !v)}
            className="rounded border border-neutral-300 px-2 py-1 text-xs dark:border-neutral-700"
          >
            {preview ? "Write only" : "Split preview"}
          </button>
          <button
            onClick={() => runAudit.mutate()}
            className="rounded border border-neutral-300 px-2 py-1 text-xs dark:border-neutral-700"
            disabled={!file.data || dirty || switching || save.isPending}
          >
            Audit
          </button>
          <button
            onClick={() => setShowPanel((v) => !v)}
            className={`inline-flex items-center gap-1.5 rounded border border-neutral-300 px-2 py-1 text-xs dark:border-neutral-700 ${!focus ? "xl:hidden" : ""}`}
          >
            {showPanel ? "Hide panel" : <><ModuleIcon name="Citations" size={14} />Citations</>}
          </button>
          <button
            onClick={saveDraft}
            disabled={!dirty || save.isPending || !editable}
            className="rounded bg-blue-600 px-3 py-1 text-xs text-white disabled:opacity-40"
          >
            Save
          </button>
          <select
            aria-label="Export manuscript"
            disabled={!project.data || switching || dirty || save.isPending}
            onChange={(e) => {
              const fmt = e.target.value;
              if (fmt && projectId) {
                const ext = fmt === "bibtex" ? "bib" : fmt === "html" ? "html" : "md";
                setExporting(true);
                download(`/rag/projects/${projectId}/export?format=${fmt}`, `${projectId}.${ext}`)
                  .then(() => setNotice(`Export prepared: ${projectId}.${ext}`))
                  .catch((err: Error) => setNotice(err.message))
                  .finally(() => setExporting(false));
              }
              e.target.value = "";
            }}
            className="rounded border border-neutral-300 bg-transparent px-2 py-1 text-xs dark:border-neutral-700"
            defaultValue=""
          >
            <option value="">Export…</option>
            <option value="md">Markdown</option>
            <option value="bibtex">BibTeX</option>
            <option value="html">HTML / print</option>
          </select>
        </div>
        {(projects.error || project.error || file.error || citations.error) && <p role="alert" className="px-3 py-2 text-sm">{(projects.error ?? project.error ?? file.error ?? citations.error)?.message}</p>}
        {saveError && <div role="alert" className="p-3 text-sm">
          {saveError} Autosave paused.
          <button className="ml-3 underline" onClick={() => downloadDraft(`${slug}-draft.md`, draft)}>Download draft</button>
          <button className="ml-3 underline" disabled={save.isPending || reloading} onClick={reload}>Reload saved section</button>
        </div>}
        {notice && notice !== "Saved" && (
          <div className="border-b border-amber-200 bg-amber-50 px-3 py-1 text-xs text-amber-800 dark:border-amber-900 dark:bg-amber-950 dark:text-amber-200">
            {notice}
            <button className="ml-2 underline" onClick={() => setNotice("")}>
              dismiss
            </button>
          </div>
        )}
        {file.data && <div className="flex flex-wrap items-center gap-3 border-b border-neutral-200 px-3 py-2 text-xs">
          <button disabled={!editable || dirty || index <= 0} onClick={() => move(-1)}>Move up</button>
          <button disabled={!editable || dirty || index < 0 || index === files.length - 1} onClick={() => move(1)}>Move down</button>
          <select aria-label="Link section" value="" className="max-w-36 bg-transparent" disabled={!editable}
            onChange={e => { if (e.target.value) insert("[[" + e.target.value + "]]"); }}>
            <option value="">Link section…</option>
            {files.filter(f => f.slug !== slug).map(f => <option value={f.slug} key={f.slug}>{f.title}</option>)}
          </select>
          <button disabled={!editable} onClick={() => insert("$" + (editorRef.current?.getSelection() || "x") + "$")}>Inline math</button>
          <button disabled={!editable} onClick={() => insert("\n$$\n" + (editorRef.current?.getSelection() || "x") + "\n$$\n")}>Equation</button>
          <label className="cursor-pointer focus-within:underline">Figure…
            <input type="file" accept="image/png,image/jpeg,image/webp,image/gif" className="sr-only" disabled={!editable || save.isPending}
              onChange={e => { const image = e.target.files?.[0]; if (image) addFigure(image); e.target.value = ""; }} />
          </label>
          <button disabled={!editable || dirty || save.isPending} onClick={pushToTracker}
            title="Copy the title, abstract, claim and techniques to the manuscript tracker">
            {project.data?.jfr_manuscript_id ? "Update manuscript" : "Create manuscript"}
          </button>
          {projectId && <a className="text-xs underline" href={"/research/chat?project=writing:" + encodeURIComponent(projectId)}
              onClick={e => follow(e,"/research/chat?project=writing:" + encodeURIComponent(projectId))}>Ask about saved project</a>}
          {project.data?.jfr_manuscript_id && <a className="underline" href={"/manuscripts/" + encodeURIComponent(project.data.jfr_manuscript_id) + "/edit"}
            onClick={e => follow(e, e.currentTarget.pathname)}>Tracker record</a>}
          {project.data?.jfr_manuscript_id && <a className="underline" href={"/recommend?ms=" + encodeURIComponent(project.data.jfr_manuscript_id)}
            onClick={e => follow(e, e.currentTarget.pathname + e.currentTarget.search)}>Journal fit</a>}
          {file.data.data.backlinks?.map(link => <button key={link} onClick={() => select(link)}>← {link}</button>)}
        </div>}
        <div className="flex min-h-0 flex-1 flex-col md:flex-row">
          {file.data ? <ManuscriptEditor key={filePath} editor={editorRef} editable={editable} value={draft}
            onChange={changeDraft} step={d => { if (files[index+d]) select(files[index+d].slug); }}
            unavailable={() => setNotice("Citation suggestions unavailable. Try the Citations search.")} />
            : <p className="p-4 text-sm">{file.isLoading ? "Loading section…" : projectId ? "Choose or add a section." : "Create a writing project to begin."}</p>}
          {preview && projectId && file.data && <ManuscriptPreview draft={draft} rows={citations.data?.citations ?? []}
            sections={files.map(f => f.slug)} projectId={projectId} select={select} follow={follow} />}
        </div>
      </div>

      {/* citations + audit */}
      <div
        className={`${
          showPanel ? "absolute inset-y-0 right-0 z-20 flex max-w-[85%] shadow-2xl" : "hidden"
        } w-72 shrink-0 flex-col overflow-y-auto border-l border-neutral-200 bg-[var(--surface)] p-3 dark:border-neutral-800 ${!focus ? "xl:static xl:z-auto xl:flex xl:shadow-none" : ""}`}
      >
        {active && <SectionPhrases section={active.title} disabled={!editable} insert={pattern=>{
          if (!editable || !editorRef.current) return;
          insertFrame(editorRef.current,pattern);
          setShowPanel(false);
        }} />}
        <h3 className="mb-2 flex items-center justify-between text-xs font-semibold uppercase tracking-wide text-neutral-400">
          <span className="inline-flex items-center gap-1.5"><ModuleIcon name="Citations" size={14} />Citations ({citations.data?.citations?.length ?? 0})</span>
          <button
            onClick={() => setShowPanel(false)}
            className={focus ? "" : "xl:hidden"}
            aria-label="Close panel"
          >
            ×
          </button>
        </h3>
        <div className="mb-3">
          <input
            value={citeQ}
            onChange={(e) => setCiteQ(e.target.value)}
            placeholder="Search the library…"
            className="w-full rounded border border-neutral-300 bg-transparent px-2 py-1 text-xs dark:border-neutral-700"
          />
          {citeQ.trim().length >= 2 && (
            <div className="mt-1 space-y-1">
              {citeQuery.isFetching && <p className="text-xs text-neutral-500">Searching…</p>}
              {citeQuery.data?.papers?.map((p) => (
                <button
                  key={citationKey(p)}
                  disabled={!editable}
                  onClick={() => insert("@" + citationKey(p), true)}
                  className="block w-full rounded border border-neutral-200 px-2 py-1 text-left text-xs hover:bg-neutral-100 dark:border-neutral-800 dark:hover:bg-neutral-900"
                >
                  <span className="line-clamp-2">@{citationKey(p)} · {p.title ?? p.paper_id}</span>
                  <span className="mt-0.5 block text-neutral-400">
                    {[p.authors, p.year].filter(Boolean).join(" · ") || p.paper_id}
                  </span>
                </button>
              ))}
              {citeQuery.error && <p role="alert">{citeQuery.error.message}</p>}
              {!citeQuery.error && !citeQuery.isFetching && !citeQuery.data?.papers?.length && (
                <p className="text-xs text-neutral-500">No matches.</p>
              )}
            </div>
          )}
        </div>
        <button className="mb-2 text-left text-xs underline" disabled={!writable || switching || dirty || save.isPending}
          onClick={() => perform(async () => {
            const result = await post<{synced:number}>("/rag/citations/sync", {});
            await Promise.all([citations.refetch(), qc.invalidateQueries({queryKey:["cite-search"]})]);
            setNotice("Added " + result.synced + " new citation keys. Existing keys are unchanged.");
          })}>Add missing author-year keys</button>
        {(dirty || citations.isFetching) && <p role="status" className="mb-2 text-xs">References reflect the last saved draft.</p>}
        <div className="space-y-2">
          {citations.data?.citations?.map((c) => (
            <div key={`${c.n}-${c.paper_id}`} className="rounded border border-neutral-200 p-2 text-xs dark:border-neutral-800">
              <div className="font-medium">
                [{c.n}] {c.paper_id ? <a className="underline" href={paperReaderHref(c.paper_id)} onClick={e => follow(e, paperReaderHref(c.paper_id!))}>{c.title || c.paper_id}</a> : c.title}
                <button className="block text-blue-700 dark:text-blue-300" disabled={!editable}
                  onClick={() => insert("@" + citationKey(c), true)}>Insert @{citationKey(c)}</button>
              </div>
              <div className="mt-0.5 text-neutral-500">
                {[c.authors, c.year, c.journal].filter(Boolean).join(" · ")}
              </div>
            </div>
          ))}
          {!citations.data?.citations?.length && (
            <p className="text-xs text-neutral-500">
              Cite a library paper with <code>@paper-id</code> and it appears here, numbered by first use.
            </p>
          )}
        </div>

        {audit && (
          <div className="mt-5">
            <h3 className="mb-2 text-xs font-semibold uppercase tracking-wide text-neutral-400">
              Draft audit
            </h3>
            {audit.resolved_citations !== undefined && <p className="mb-1 text-xs">
              Library citations matched · {audit.resolved_citations}
            </p>}
            {!!audit.unresolved_keys?.length && <p role="alert" className="mb-2 break-words text-xs text-amber-700 dark:text-amber-300">
              Missing from library · {audit.unresolved_keys.map(key => "@" + key).join(", ")}
            </p>}
            {!audit.ok ? (
              <p className="text-xs text-neutral-500">{audit.error}</p>
            ) : (
              <>
                <p className="mb-2 text-xs text-neutral-500">{audit.summary}</p>
                <div className="space-y-1">
                  {audit.markers
                    ?.filter((m) => m.verdict !== "ok" || m.n > 0)
                    .slice(0, 12)
                    .map((m) => (
                      <div key={m.label} className="flex items-center justify-between text-xs">
                        <span className={m.verdict === "ok" ? "text-neutral-500" : "text-amber-700 dark:text-amber-300"}>
                          {m.label}
                        </span>
                        <span className="text-neutral-400">
                          {m.n} · {m.rate}/k
                        </span>
                      </div>
                    ))}
                </div>
                {!!audit.hard_flags?.length && (
                  <div className="mt-3">
                    <p className="mb-1 text-xs font-medium text-red-600 dark:text-red-400">
                      Hard flags ({audit.hard_flags.length})
                    </p>
                    {audit.hard_flags.slice(0, 8).map((f, i) => (
                      <p key={i} className="mb-1 text-xs text-neutral-500">
                        <span className="font-medium">{f.kind}</span>: …{f.context}…
                      </p>
                    ))}
                  </div>
                )}
              </>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
