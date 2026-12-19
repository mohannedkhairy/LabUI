import { renderToStaticMarkup } from "react-dom/server";
import { expect, it, vi } from "vitest";
import type { Editor } from "codemirror";
import { insertFrame, PhraseBank, type Move } from "./PhraseBank";

const card:Move = {
  sec:"1. General logical moves",move:"Inference",patterns:["Thus, X."],note:"",bullets:[],
  corpus:[{text:"A published example",source:"Reference"}],
  yours:[{id:"abc",sample:"My sample",text:"Thus, <study>.",pattern:"Thus, X.",parts:[["Thus, ",false],["<study>.",true]]}],
};

it("separates editable frames, author sentences and attributed examples",()=>{
  const html=renderToStaticMarkup(<PhraseBank cards={[card]} hide={()=>{}}/>);
  expect(html).toContain("My sample");
  expect(html).toContain("&lt;study&gt;");
  expect(html).toContain("Reference");
  expect(html).toContain("Hide");
  const reader=renderToStaticMarkup(<PhraseBank cards={[card]}/>);
  expect(reader).not.toContain(">Hide<");
  const panel=renderToStaticMarkup(<PhraseBank cards={[card]} insert={()=>{}}/>);
  expect(panel.match(/title="Insert pattern"/g)).toHaveLength(1);
});

it("places the selection over the first slot after inserting a frame",()=>{
  const cm={getCursor:()=>({line:2,ch:4}),getLine:()=>"Here",focus:vi.fn(),replaceSelection:vi.fn(),setSelection:vi.fn()};
  insertFrame(cm as unknown as Editor,"Thus, X.");
  expect(cm.replaceSelection).toHaveBeenCalledWith(" Thus, X. ","end","+input");
  expect(cm.setSelection).toHaveBeenCalledWith({line:2,ch:11},{line:2,ch:12});
  expect(cm.focus).toHaveBeenCalled();
});
