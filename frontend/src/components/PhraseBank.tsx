import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import type { Editor } from "codemirror";
import { api } from "../api";

export interface Personal {
  id:string; text:string; sample:string; pattern:string; parts:[string,boolean][];
}
export interface Move {
  sec:string; move:string; patterns:string[]; yours:Personal[];
  corpus:{text:string; source:string; section?:string}[]; note:string; bullets:string[];
}

export function insertFrame(cm:Editor, frame:string) {
  const from = cm.getCursor("from");
  const lead = /\S$/.test(cm.getLine(from.line).slice(0,from.ch)) ? " " : "";
  const text = lead + frame.trim().replace(/\s+/g," ") + " ";
  cm.replaceSelection(text,"end","+input");
  const slot = /\[[^\]]*\]|\.\.\.|…|\b[XYZNMW]\b/.exec(text) ?? /(?!^)\b[A-Z]\b/.exec(text);
  if (slot) {
    const ch = from.ch + slot.index;
    cm.setSelection({line:from.line,ch},{line:from.line,ch:ch+slot[0].length});
  }
  cm.focus();
}

export function Sentences({rows, hide, busy}:{
  rows:Personal[]; hide?:(id:string)=>void; busy?:boolean;
}) {
  return <>{rows.map((row,i) => <div key={row.id+i} className="flex items-start gap-3 border-t border-[var(--line)] py-3">
    <div className="min-w-0 flex-1 break-words">
      <p>{row.parts.map(([part,slot],j) => slot ? part :
        <strong key={j} className="font-semibold text-[var(--data)]">{part}</strong>)}</p>
      <div className="settings-muted mt-1 text-xs">{row.sample} · {row.pattern}</div>
    </div>
    {hide && <button className="settings-muted text-xs underline" disabled={busy}
      onClick={()=>hide(row.id)} title="Hide this sentence from every matching sample">Hide</button>}
  </div>)}</>;
}

export function PhraseBank({cards, hide, busy, insert, disabled}:{
  cards:Move[]; hide?:(id:string)=>void; busy?:boolean; insert?:(pattern:string)=>void; disabled?:boolean;
}) {
  const [query,setQuery] = useState("");
  const [section,setSection] = useState("");
  const [source,setSource] = useState("");
  const [mine,setMine] = useState(false);
  const [notice,setNotice] = useState("");
  const needle = query.toLowerCase().trim();
  const sources = [...new Set(cards.flatMap(c=>c.corpus.map(e=>e.source)))].sort();
  const filtered = cards.filter(c => (!section || section===c.sec) && (!mine || c.yours.length) &&
    (!source || c.corpus.some(e=>e.source===source)) &&
    (!needle || [c.move,c.sec,...c.patterns,...c.yours.map(y=>y.text),...c.corpus.map(e=>e.text),...c.bullets]
      .join(" ").toLowerCase().includes(needle)));
  async function usePattern(p:string) {
    if (insert) return insert(p);
    try { await navigator.clipboard.writeText(p); setNotice("Pattern copied."); }
    catch { setNotice("Select the pattern text and copy it with your keyboard."); }
  }
  if (!cards.length) return <p>No phrase bank installed. Your samples remain available.</p>;
  return <div className="space-y-3">
    <div className="flex flex-wrap items-center gap-2">
      <input className="settings-field min-w-36 flex-1" type="search" aria-label="Search phrases" placeholder="Find a move or phrase…" value={query} onChange={e=>setQuery(e.target.value)} />
      {!insert && <>
        <select className="settings-field max-w-60" aria-label="Manuscript section" value={section} onChange={e=>setSection(e.target.value)}>
          <option value="">All sections</option>{[...new Set(cards.map(c=>c.sec))].map(sec=><option key={sec}>{sec}</option>)}
        </select>
        <select className="settings-field max-w-44" aria-label="Published source" value={source} onChange={e=>setSource(e.target.value)}>
          <option value="">All sources</option>{sources.map(src=><option key={src}>{src}</option>)}
        </select>
      </>}
      <label className="flex items-center gap-1"><input type="checkbox" checked={mine} onChange={e=>setMine(e.target.checked)} />With my sentences</label>
    </div>
    <p className="settings-muted text-xs">{insert ? "Insert a pattern at the cursor and fill its first slot." : "Click a pattern to copy it. Published examples illustrate rhythm and phrasing."}</p>
    {notice && <p role="status">{notice}</p>}
    {!filtered.length && <p>No moves match these filters.</p>}
    {filtered.map(c=><article key={c.sec+c.move} className={insert?"space-y-2 border-t border-[var(--line)] pt-3":"home-tile space-y-3"}>
      <div className="home-eyebrow">{c.sec}</div>
      <h3 className={insert?"font-semibold":"text-xl"}>{c.move}</h3>
      <div className="flex flex-wrap gap-1.5">{c.patterns.map((p,i)=><button key={i}
        className="settings-button select-text break-words font-mono text-xs" disabled={disabled}
        onClick={()=>void usePattern(p)} title={insert?"Insert pattern":"Copy pattern"}>{p}</button>)}</div>
      <Sentences rows={insert?c.yours.slice(0,4):c.yours} hide={hide} busy={busy}/>
      {!!c.bullets.length && <ul className="list-disc space-y-1 pl-5">{c.bullets.map((b,i)=><li key={i}>{b}</li>)}</ul>}
      {(!!c.corpus.length || c.note) && <details>
        <summary className="cursor-pointer text-xs">Published examples ({c.corpus.filter(e=>!source || e.source===source).length}) and guidance</summary>
        {c.corpus.filter(e=>!source || e.source===source).map((e,i)=><blockquote key={i} className="my-3 border-l-2 border-[var(--line-firm)] pl-3">
          {e.text}<footer className="settings-muted mt-1 text-xs">{[e.source,e.section].filter(Boolean).join(" · ")}</footer></blockquote>)}
        {c.note && <p className="settings-muted mt-2 whitespace-pre-wrap text-xs">{c.note}</p>}
      </details>}
    </article>)}
  </div>;
}

export function SectionPhrases({section,insert,disabled}:{section:string;insert:(p:string)=>void;disabled:boolean}) {
  const [open,setOpen] = useState(false);
  const phrases = useQuery({queryKey:["style","phrases",section], enabled:open,
    queryFn:()=>api<{moves:Move[]}>("/rag/skills/phrases?section="+encodeURIComponent(section))});
  return <details className="mb-4 text-xs" onToggle={e=>setOpen(e.currentTarget.open)}>
    <summary className="cursor-pointer font-semibold">¶ Phrases</summary>
    {open && (phrases.error ? <p role="alert">{phrases.error.message}</p> : phrases.data ?
      <PhraseBank key={section} cards={phrases.data.moves} insert={insert} disabled={disabled}/> : <p>Loading patterns…</p>)}
  </details>;
}
