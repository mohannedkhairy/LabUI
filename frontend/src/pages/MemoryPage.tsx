import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, del, post, type ReadyResponse } from "../api";
import { formatTime } from "../lib/format";
import { useDraftGuard } from "../lib/navigationGuard";
import type { FollowLink } from "./DashboardPage";

interface Memory {
  memory_id: string;
  content: string;
  memory_type: string;
  created_at: number;
  source_session: string | null;
  source_query: string | null;
  indexed: number;
}
const root = "/rag/memory";
const tones: Record<string,string> = { finding:"data", hypothesis:"warn", insight:"signal", question:"data" };

function useRefreshMemory() {
  const client = useQueryClient();
  return () => Promise.all(["research-memory","dashboard","mentions"].map(key =>
    client.invalidateQueries({queryKey:[key]})));
}

export function SaveAnswer({ session, text, follow }: { session:string; text:string; follow:FollowLink }) {
  const refresh = useRefreshMemory();
  const save = useMutation({
    mutationFn: () => post(root, { content:text, memory_type:"note", source_session:session }),
    onSuccess: refresh,
  });
  useDraftGuard(false, save.isPending, "");
  return <div className="mt-3 text-xs">
    {save.isSuccess ? <a href="/research/memory" className="underline" onClick={e => follow(e,"/research/memory")}>
      Saved to research memory</a> :
      <button type="button" className="underline" disabled={save.isPending} onClick={() => {
        if (window.confirm("Save this full answer as a local note in research memory? It will link back to this conversation.")) save.mutate();
      }}>{save.isPending ? "Saving…" : "Save to memory"}</button>}
    {save.error && <p role="alert">{save.error.message}</p>}
  </div>;
}

type Action = "delete" | "index";
export function MemoryCard({ item, follow, writable, busy, act }: {
  item:Memory; follow:FollowLink; writable:boolean; busy:boolean; act:(action:Action, m:Memory) => void;
}) {
  const href = item.source_session ? "/research/chat?session=" + encodeURIComponent(item.source_session) : "";
  return <article className="home-tile space-y-3 text-sm">
    <div className="flex flex-wrap items-center gap-3 text-xs">
      <span className="home-chip" data-tone={tones[item.memory_type]}>{item.memory_type || "note"}</span>
      <span className="settings-muted">{formatTime(item.created_at)}</span>
      {!!item.indexed && <span className="settings-muted">Semantically indexed</span>}
      {href && <a className="underline" href={href} onClick={e => follow(e,href)}>Open conversation</a>}
    </div>
    <p className="whitespace-pre-wrap leading-relaxed [overflow-wrap:anywhere]">{item.content}</p>
    {item.source_query && <p className="settings-muted break-words text-xs">From “{item.source_query}”</p>}
    {writable && <div className="flex flex-wrap justify-end gap-4 text-xs">
      {!item.indexed && <button disabled={busy} className="underline" onClick={() => act("index",item)}>Index for semantic search</button>}
      <button disabled={busy} className="text-[var(--danger)] underline" onClick={() => act("delete",item)}>Delete memory</button>
    </div>}
  </article>;
}

export default function MemoryPage({ follow }: { follow:FollowLink }) {
  const [query,setQuery] = useState("");
  const [semantic,setSemantic] = useState(false);
  const [adding,setAdding] = useState(false);
  const [draft,setDraft] = useState("");
  const [kind,setKind] = useState("finding");
  const [notice,setNotice] = useState("");
  const refresh = useRefreshMemory();
  const ready = useQuery({queryKey:["ready"], queryFn:() => api<ReadyResponse>("/ready")});
  const writable = ready.data?.allow_writes === true;
  const list = useQuery({queryKey:["research-memory"], queryFn:() => api<Memory[]>(root)});
  // Model calls only run on submit. Cache invalidation and window focus never repeat them.
  const search = useMutation({
    mutationFn: (input:{query:string; keyword_only:boolean}) => post<Memory[]>(root + "/search",input),
    retry:false,
  });
  function all() { search.reset(); setQuery(""); setNotice(""); }
  const change = useMutation({
    mutationFn: async (action:{type:"add"} | {type:Action; item:Memory}) => {
      if (action.type === "add") return post(root,{content:draft.trim(),memory_type:kind});
      const url = root + "/" + encodeURIComponent(action.item.memory_id);
      return action.type === "delete" ? del(url) : post(url + "/index",{});
    },
    retry:false,
    onSuccess: async (_,action) => {
      if (action.type === "add") { setDraft(""); setAdding(false); setKind("finding"); }
      all();
      setNotice({add:"Memory saved.",delete:"Memory deleted.",index:"Memory indexed."}[action.type]);
      await refresh();
    },
  });
  useDraftGuard(!!draft.trim(),change.isPending,"Discard this unsaved memory?");
  const busy = change.isPending || search.isPending;
  const rows = search.data ?? list.data;
  const act = (type:Action,item:Memory) => {
    const question = type === "index"
      ? "Send this memory to the configured embedding server for semantic indexing?"
      : "Delete this memory and its search entries? The original conversation will be kept.";
    if (window.confirm(question + "\n\n" + item.content.slice(0,160))) {
      setNotice(""); change.mutate({type,item});
    }
  };
  return <div className="h-full overflow-y-auto p-4 sm:p-6">
    <div className="mx-auto max-w-4xl space-y-4 text-sm">
      <header className="flex flex-wrap items-center justify-between gap-3">
        <h1 className="text-3xl">Research memory</h1>
        {writable && !adding && <button className="settings-button" onClick={() => setAdding(true)}>+ Add memory</button>}
      </header>
      {adding && writable && <form className="home-tile space-y-3" onSubmit={e => {
        e.preventDefault();
        if (!busy && draft.trim()) { setNotice(""); change.mutate({type:"add"}); }
      }}>
        <label className="block">Memory type<select className="settings-field mt-1" value={kind}
          disabled={busy} onChange={e => setKind(e.target.value)}>
          {["Finding","Hypothesis","Insight","Question","Note"].map(t => <option key={t} value={t.toLowerCase()}>{t}</option>)}
        </select></label>
        <label className="block">Memory text<textarea className="settings-field mt-1" rows={4} value={draft} required
          disabled={busy} onChange={e => setDraft(e.target.value)} /></label>
        <div className="flex items-center gap-4"><button className="settings-button home-signal" disabled={busy || !draft.trim()}>Save memory</button>
          <button type="button" disabled={busy} onClick={() => {
            if (!draft.trim() || window.confirm("Discard this unsaved memory?")) { setDraft(""); setAdding(false); setKind("finding"); }
          }}>Cancel</button></div>
      </form>}
      <form className="home-tile space-y-3" onSubmit={e => {
        e.preventDefault();
        if (busy) return;
        setNotice("");
        if (!query.trim()) all();
        else search.mutate({query:query.trim(),keyword_only:!semantic});
      }}>
        <div className="flex flex-wrap gap-2">
          <input type="search" aria-label="Search research memory" placeholder="Search research memory…" maxLength={1024}
            className="settings-field min-w-40 flex-1" value={query} onChange={e => setQuery(e.target.value)} />
          <button className="settings-button home-signal" disabled={busy}>Search</button>
          <button type="button" disabled={change.isPending} className="settings-button" onClick={all}>All</button>
        </div>
        <label className="flex items-center gap-2 text-xs"><input type="checkbox" checked={semantic}
          onChange={e => setSemantic(e.target.checked)} />Include semantic matches</label>
        <p className="settings-muted text-xs">{semantic ? "Search sends your query to the configured embedding server. Semantic matches use indexed memories only." :
          "Keyword search runs locally. You can index individual memories for semantic search."}</p>
      </form>
      {ready.isSuccess && !writable && <p role="status">This library is read-only.</p>}
      {ready.error && <p role="alert">{ready.error.message}</p>}
      {change.error && <p role="alert">{change.error.message}</p>}
      {notice && <p role="status">{notice}</p>}
      {change.isPending && !notice && <p role="status">{change.variables.type === "index" ? "Indexing…" : "Saving…"}</p>}
      {search.isPending ? <p role="status">Searching…</p> :
        search.error ? <p role="alert">{search.error.message}</p> :
        list.isError && !search.data ? <p role="alert">{list.error.message}</p> :
        !rows ? <p role="status">Loading memories…</p> : <>
          {search.data && <p role="status">{rows.length ? "Top matches" : "No matches"} for “{search.variables.query}”</p>}
          {!search.data && rows.length === 200 && <p className="settings-muted">Showing the latest 200 memories. Search includes older entries.</p>}
          {!search.data && !rows.length && <p className="home-tile text-center">No memories yet.{writable && " Add a finding here or save a completed answer from Chat."}</p>}
          {rows.map(item => <MemoryCard key={item.memory_id} item={item} writable={writable} busy={busy} follow={follow} act={act} />)}
        </>}
    </div>
  </div>;
}
