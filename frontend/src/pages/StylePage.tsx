import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { api, del, post, type ReadyResponse } from "../api";
import { PhraseBank, Sentences, type Move } from "../components/PhraseBank";
import { useDraftGuard } from "../lib/navigationGuard";
import type { FollowLink } from "./DashboardPage";

interface Sample { id:string; title:string; modified:number; preview:string; chars:number }
interface Detail { id:string; title:string; content:string; revision:string }
interface Bank {
  stats:{words:number; sentences:number; matched:number; hidden:number; mean_sentence_words:number};
  samples:{id:string; matched:number; sentences:number; words:number}[];
  moves:Move[]; cards:Move[];
  connectives:{marker:string; count:number; yours_per_k:number; corpus_per_k:number; status:string}[];
  openers:{opener:string; count:number; example:string; sample:string}[];
}
const root = "/rag/style";
const bankUrl = root + "/phrasebank";
const sampleUrl = (id:string) => root + "/" + encodeURIComponent(id);

type Action = {type:"add"} | {type:"delete";record:Detail} | {type:"hide";id:string} | {type:"restore"} | {type:"rebuild"};

function Overview({bank}:{bank:Bank}) {
  const {stats,openers,connectives} = bank;
  const rows = connectives.filter(r=>r.count>0);
  return <>
    <div>
      <h2 className="text-2xl">Your phrase bank</h2>
      <p className="settings-muted mt-1 text-xs">{stats.words.toLocaleString()} words · {stats.sentences} sentences · {stats.mean_sentence_words} words per sentence · {stats.matched} matches</p>
    </div>
    {!!rows.length && <div className="overflow-x-auto">
      <h3 className="mb-2 font-semibold">Connective use per 1,000 words</h3>
      <table className="w-full text-right text-xs">
        <thead className="settings-muted"><tr><th className="text-left">Marker</th><th>Yours</th><th>Corpus</th><th>Count</th></tr></thead>
        <tbody>{rows.map(r=><tr className="border-t border-[var(--line)]" key={r.marker}>
          <td className="py-2 text-left">{r.marker}</td><td>{r.yours_per_k}
            {r.status==="over" && <span className="home-chip ml-1" data-tone="warn">High</span>}</td>
          <td>{r.corpus_per_k}</td><td>{r.count}</td>
        </tr>)}</tbody>
      </table>
      <p className="settings-muted mt-1 text-xs">High marks repeated connectives used more than twice as often as in the reference corpus and above 0.3 per 1,000 words.</p>
    </div>}
    {!!openers.length && <div><h3 className="mb-2 font-semibold">Repeated openings</h3>
      {openers.map(o=><details key={o.opener} className="mb-1">
        <summary className="cursor-pointer">{o.opener}… <span className="settings-muted text-xs">× {o.count}</span></summary>
        <p className="settings-muted my-2 text-xs">{o.example} · {o.sample}</p>
      </details>)}</div>}
  </>;
}

export default function StylePage({follow}:{follow:FollowLink}) {
  const qc = useQueryClient();
  const params = new URLSearchParams(location.search);
  const phrases = params.get("tab")==="phrases";
  const [adding,setAdding] = useState(params.has("new"));
  const [selected,setSelected] = useState("");
  const [title,setTitle] = useState("");
  const [content,setContent] = useState("");
  const [notice,setNotice] = useState("");
  const ready = useQuery({queryKey:["ready"],queryFn:()=>api<ReadyResponse>("/ready")});
  const writable = ready.data?.allow_writes===true;
  const samples = useQuery({queryKey:["style","samples"],queryFn:()=>api<Sample[]>(root)});
  const bank = useQuery({queryKey:["style","bank"],queryFn:()=>api<Bank>(bankUrl)});
  const detail = useQuery({queryKey:["style","sample",selected],queryFn:()=>api<Detail>(sampleUrl(selected)),enabled:!!selected,gcTime:0});
  const data = bank.data;
  const dirty = adding && !!(title.trim() || content.trim());
  function select(id:string,add=false) {
    if (dirty && !window.confirm("Discard this unsaved sample?")) return;
    setContent(""); setTitle(""); setNotice(""); setSelected(id); setAdding(add); action.reset();
  }
  const action = useMutation({
    mutationFn: async (item:Action) => {
      if (item.type==="add") return post<{id:string}>(root,{title,content});
      if (item.type==="delete") {
        await del(sampleUrl(item.record.id)+"?revision="+encodeURIComponent(item.record.revision));
        return {};
      }
      if (item.type==="rebuild") return {bank:await post<Bank>(bankUrl+"/rebuild",{})};
      return post<{bank:Bank}>(bankUrl+"/hide",item.type==="hide"?{ids:[item.id],hidden:true}:{ids:["all"],hidden:false});
    },
    onMutate: async () => { setNotice(""); await qc.cancelQueries({queryKey:["style"]}); },
    onSuccess: async (result,item) => {
      if (item.type==="add" || item.type==="delete") {
        setAdding(false); setTitle(""); setContent("");
        setSelected("id" in result ? result.id : "");
        await qc.invalidateQueries({queryKey:["style"]});
      } else if ("bank" in result) {
        qc.setQueryData(["style","bank"],result.bank);
        await qc.invalidateQueries({queryKey:["style","phrases"]});
      }
      setNotice({add:"Sample saved.",delete:"Sample deleted.",hide:"Sentence hidden. Your sample is unchanged.",
        restore:"Hidden sentences restored.",rebuild:"Phrase bank updated."}[item.type]);
    },
  });
  const busy = action.isPending;
  useDraftGuard(dirty,busy,"Discard this unsaved writing sample?");
  const hide = writable ? (id:string)=>action.mutate({type:"hide",id}) : undefined;
  const error = action.error || ready.error || samples.error || bank.error || detail.error;
  const moves = (data?.moves ?? []).map(m=>({...m,yours:m.yours.filter(y=>!selected || y.sample===selected)})).filter(m=>m.yours.length);
  const link = (href:string,label:string,style:string,current=false) =>
    <a href={href} onClick={e=>follow(e,href)} className={style} aria-current={current?"page":undefined}>{label}</a>;
  const newButton = phrases ? link("/research/style?new=1","+ Add sample","settings-button home-signal") :
    <button className="settings-button home-signal" disabled={busy} onClick={()=>select("",true)}>+ Add sample</button>;
  return <div className="h-full overflow-y-auto p-4 text-sm sm:p-6">
    <div className="mx-auto max-w-6xl space-y-4">
      <header className="flex flex-wrap items-center justify-between gap-3">
        <div><h1 className="text-3xl">Writing style</h1>
          <p className="settings-muted mt-1">Explore how you introduce evidence, qualify claims and draw conclusions.</p></div>
        <div className="flex flex-wrap gap-2">{link("/research/chat?agent=writing","Style Writer ↗","settings-button")}
          {writable && !adding && newButton}</div>
      </header>
      <div className="flex flex-wrap items-center gap-2">
        <nav aria-label="Writing style views" className="flex flex-wrap gap-1">
          {link("/research/style","Samples ("+(samples.data?.length ?? "…")+")","settings-button aria-[current=page]:text-[var(--signal-ink)] aria-[current=page]:bg-[var(--signal-wash)]",!phrases)}
          {link("/research/style?tab=phrases","Phrase bank"+(data?" ("+data.stats.matched+" yours)":""),"settings-button aria-[current=page]:text-[var(--signal-ink)] aria-[current=page]:bg-[var(--signal-wash)]",phrases)}
        </nav>
        {!adding && <button className="home-toolbar ml-auto" disabled={busy} onClick={()=>action.mutate({type:"rebuild"})}>↻ Update from samples</button>}
        {!adding && writable && !!data?.stats.hidden && <button className="home-toolbar" disabled={busy}
          onClick={()=>action.mutate({type:"restore"})}>Restore hidden ({data.stats.hidden})</button>}
      </div>
      {error && <p role="alert">{error.message}</p>}
      {ready.isSuccess && !writable && <p role="status">This library is read-only.</p>}
      {(busy || notice) && <p role="status">{busy?"Updating…":notice}</p>}
      {(bank.isLoading || samples.isLoading) && <p role="status">Loading samples and phrases…</p>}
      {phrases ? data && <PhraseBank cards={data.cards} hide={hide} busy={busy}/> :
        <div className="grid items-start gap-4 md:grid-cols-[17rem_minmax(0,1fr)]">
          <aside className="home-tile space-y-3">
            <h2 className="home-eyebrow">Style samples</h2>
            <button className="settings-choice w-full" aria-pressed={!selected && !adding} disabled={busy} onClick={()=>select("")}>
              <strong>Your phrase bank</strong>
              <span className="mt-1 block text-xs">{data ? data.stats.matched+" sentences in "+data.moves.length+" moves" : "Overview"}</span>
            </button>
            <div className="max-h-56 space-y-1 overflow-y-auto md:max-h-[54vh]">
              {samples.data?.map(s=><button key={s.id} disabled={busy} className="settings-choice block w-full" aria-pressed={selected===s.id} onClick={()=>select(s.id)}>
                <strong className="block truncate">{s.title}</strong>
                <span className="settings-muted block text-xs">{s.chars.toLocaleString()} chars · {new Date(s.modified*1000).toLocaleDateString()}</span>
                <span className="settings-muted mt-1 line-clamp-2 break-words text-xs">{s.preview}</span>
              </button>)}
            </div>
          </aside>
          <section className="home-tile min-w-0 space-y-5">
            {adding && writable ? <form className="space-y-4" onSubmit={e=>{e.preventDefault();if(content.trim() && !busy) action.mutate({type:"add"});}}>
              <h2 className="text-2xl">New sample</h2>
              <label className="block">Sample title<input autoFocus className="settings-field mt-1" placeholder="Discussion" maxLength={60} disabled={busy} value={title} onChange={e=>setTitle(e.target.value)}/></label>
              <label className="block">Your writing<textarea className="settings-field mt-1" required rows={13} disabled={busy} value={content}
                placeholder="Paste a few paragraphs of your own prose…" onChange={e=>setContent(e.target.value)}/></label>
              <p className="settings-muted text-xs">Analysis runs locally. You can review the excerpts before sharing them with Style Writer.</p>
              <div className="flex items-center gap-4"><button className="settings-button home-signal" disabled={!content.trim() || busy}>Save sample</button>
                <button type="button" disabled={busy} onClick={()=>select("")}>Cancel</button></div>
            </form> : selected ? detail.data && <>
              <div className="flex flex-wrap items-center justify-between gap-3">
                <h2 className="break-all text-2xl">{detail.data.title}</h2>
                {writable && <button className="home-toolbar" disabled={busy} onClick={()=>{
                  if (detail.data && window.confirm("Delete “"+detail.data.title+"” and remove its sentences from your phrase bank?"))
                    action.mutate({type:"delete",record:detail.data});
                }}>Delete sample</button>}
              </div>
              <p className="whitespace-pre-wrap leading-relaxed [overflow-wrap:anywhere]">{detail.data.content}</p>
            </> : samples.data?.length===0 ? <div className="py-12 text-center">
              <h2 className="text-2xl">No samples yet</h2><p className="settings-muted mx-auto my-4 max-w-sm">Start with a paragraph from your introduction, results or discussion.</p>
              {writable && <button className="settings-button home-signal" disabled={busy} onClick={()=>select("",true)}>Add your first sample</button>}
            </div> : data && <Overview bank={data}/>}
            {selected && detail.isLoading && <p role="status">Loading sample…</p>}
            {!adding && !!samples.data?.length && data && <>
              <h3 className="font-semibold">{selected?"Moves in this sample":"Moves across your samples"}</h3>
              {!data.cards.length ? <p>Install the writing standard to match sentences to patterns.</p> :
                !moves.length && <p>No visible pattern matches.</p>}
              {moves.map(m=><section key={m.sec+m.move}><h4 className="home-eyebrow mb-1">{m.sec} · {m.move}</h4>
                <Sentences rows={m.yours} hide={hide} busy={busy}/></section>)}
            </>}
          </section>
        </div>}
    </div>
  </div>;
}
