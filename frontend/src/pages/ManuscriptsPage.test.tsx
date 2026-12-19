import { renderToStaticMarkup } from "react-dom/server";
import { expect, it, vi } from "vitest";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { blankDetails, manuscriptDetails } from "../components/ManuscriptDetails";
import { groupPassages, manuscriptQuery } from "../components/ManuscriptEvidence";
import type { SearchResult } from "../types";
import ManuscriptsPage, { Registry } from "./ManuscriptsPage";

function render(techniques_json: string) {
  return renderToStaticMarkup(<Registry rows={[{
    id:"wp.study", title:"<Study>", abstract:"Private summary", principal_claim:"Claim",
    abstract_format:"flat", techniques_json, figures_json:"[]", bibtex_key:null,
    created_at:"2026-01-02T10:01:00Z", updated_at:"2026-01-02T10:01:00Z",
  }]} link={(href,label) => <a href={href}>{label}</a>} />);
}

it("preserves manuscript identity across writing, recommendations and history", () => {
  const html = render('["A","B","C","D"]');
  for (const href of ["/manuscripts/wp.study/edit","/recommend?ms=wp.study","/submissions?ms=wp.study","/lab?ms=wp.study"])
    expect(html).toContain('href="' + href + '"');
  expect(html).toContain("&lt;Study&gt;");
  expect(html).toContain("+1");
  expect(html).not.toContain("Private summary");
});

it("keeps legacy records accessible even when techniques are malformed", () => {
  expect(render("oops")).toContain("Check record");
  expect(render('[{"bad":1}]')).toContain("Check record");
});

it("shows ordered authors, planned journal and only safe file links", () => {
  const html = renderToStaticMarkup(<Registry rows={[{
    id:"m", title:"Draft", abstract:"Private", principal_claim:"Claim",
    abstract_format:"flat", techniques_json:"[]", figures_json:"[]", bibtex_key:null,
    created_at:"2026-01-02", updated_at:"2026-01-02",
    authors_json:JSON.stringify(["Li, Mei", "Zoë"]), corresponding_author:"Zoë", target_journal:"Journal & Review",
    file_links_json:JSON.stringify(["https://files.example/draft?a=1&b=2","javascript:alert(1)",
      "file:///private","https://user:pass@host","https:///bad","https://bad host/","https://host:0/"]),
  }]} link={(_,label) => label} />);
  expect(html).toContain("Li, Mei · Zoë");
  expect(html).toContain("Corresponding · Zoë");
  expect(html).toContain("Target · Journal &amp; Review");
  expect(html).toContain('href="https://files.example/draft?a=1&amp;b=2"');
  expect(html).toContain('rel="noopener noreferrer"');
  expect(html.match(/href=/g)).toHaveLength(1);
  expect(html).not.toContain("pass@host");
  expect(html).toContain("Check record");
});

function editor(writable: boolean, authors = '["Li, Mei","Zoë"]') {
  const qc = new QueryClient();
  qc.setQueryData(["ready"], { allow_writes:writable });
  qc.setQueryData(["paper-links","fixture"], { total:2, links:[
    { id:1, rag_paper_id:"key & id", title:"<Source>", authors:"Li", year:2024, link_type:"contrasts",
      note:"<note>", available:true, has_pdf:true, revision:"rev-a" },
    { id:2, rag_paper_id:"missing", title:"missing", authors:"", year:null, link_type:"cites",
      note:"Saved context", available:false, has_pdf:false, revision:"rev-b" },
  ] });
  qc.setQueryData(["manuscript","edit","fixture"], {
    id:"fixture", revision:"abc", title:"Study", abstract:"Summary", principal_claim:"Claim",
    techniques_json:"[]", authors_json:authors, corresponding_author:"Zoë",
    target_journal:"Planned", file_links_json:'["https://files.example/draft"]',
  });
  vi.stubGlobal("location", { pathname:"/manuscripts/fixture/edit" });
  vi.stubGlobal("window", { __TAURI_INTERNALS__: { invoke:vi.fn() } });
  try {
    return renderToStaticMarkup(<QueryClientProvider client={qc}>
      <ManuscriptsPage follow={() => {}} navigate={() => {}} />
    </QueryClientProvider>);
  } finally {
    vi.unstubAllGlobals();
    qc.clear();
  }
}

it("keeps evidence readable when a paper is missing or the tracker is read-only", () => {
  const html = editor(true);
  expect(html.match(/>Edit note</g)).toHaveLength(1);
  expect(html.match(/>Remove link</g)).toHaveLength(2);
  const readonly = editor(false);
  for (const fragment of ["Linked papers · 2", "contrasts", "&lt;Source&gt;", "&lt;note&gt;",
    "/research/paper/key%20%26%20id/view?page=1", "Unavailable in the current index.", "Saved context", "Search from claim"])
    expect(readonly).toContain(fragment);
  for (const fragment of ["Edit note", "Remove link", "/research/paper/missing/view"]) expect(readonly).not.toContain(fragment);
});

it("uses a trimmed claim or abstract and limits the query without splitting Unicode characters", () => {
  expect(manuscriptQuery("  claim ", "fallback")).toBe("claim");
  expect(manuscriptQuery("  ", " summary ")).toBe("summary");
  expect(manuscriptQuery("", " ")).toBe("");
  expect(manuscriptQuery("", "🧪".repeat(501))).toBe("🧪".repeat(500));
});

it("groups passages by paper ID while retaining rank, pages and section provenance", () => {
  const row = (paper_id: string, page: number): SearchResult => ({
    paper_id, chunk_id:paper_id + page, text:"passage", title:"Same title", section_name:"Section " + page,
    page_start:page, page_end:page + 1, authors:null, doi:null, year:null, abstract:null, journal:null, url:null,
  });
  const results = [row("b",7), row("a",9), row("b",3)];
  const papers = groupPassages(results);
  expect(papers.map(p => p.paper_id)).toEqual(["b","a"]);
  expect(papers[0].passages).toEqual([results[0], results[2]]);
  expect(papers[1].passages).toEqual([results[1]]);
});

it("prefills names, contact choices, target and files and keeps saved links available read-only", () => {
  const html = editor(true);
  for (const fragment of ["Li, Mei\nZoë</textarea>", 'value="Zoë"', '<option value="Li, Mei"',
    'value="Planned"', 'https://files.example/draft</textarea>', "Save changes"]) expect(html).toContain(fragment);
  const readonly = editor(false);
  expect(readonly).toContain("disabled");
  expect(readonly).not.toContain("Save changes");
  expect(readonly).toContain('href="https://files.example/draft"');
  expect(readonly).toContain("Copy link");
});

it("keeps malformed imported author lists from being overwritten", () => {
  const html = editor(true, "malformed");
  expect(html).toContain("A saved list is unreadable");
  expect(html).toMatch(/<button[^>]*disabled=""[^>]*>Save changes/);
});

it("uses the same ordered payload for registry and submission creation and explicitly clears blank lists", () => {
  expect(manuscriptDetails({
    authors:" Li, Mei \r\n\r\nZoë ", corresponding_author:" Zoë ", target_journal:" Planned ",
    file_links:" https://files.example/draft?a=1&b=2\nhttp://files.example/fig\n",
  })).toEqual({
    authors:["Li, Mei","Zoë"], corresponding_author:"Zoë", target_journal:"Planned",
    file_links:["https://files.example/draft?a=1&b=2","http://files.example/fig"],
  });
  expect(manuscriptDetails(blankDetails)).toEqual({ ...blankDetails, authors:[], file_links:[] });
});

it("filters the registry without changing counts or losing access to a published record", () => {
  const row = {
    id:"draft", title:"Pending manuscript", abstract:"", principal_claim:"", abstract_format:null,
    techniques_json:"[]", figures_json:"[]", bibtex_key:null, created_at:"2026-12-01", updated_at:"2026-12-01",
  };
  const view = (status: string) => renderToStaticMarkup(<Registry status={status}
    rows={[{...row, is_published:0}, {...row, id:"paper", title:"Published study", is_published:1}]}
    link={(href,label) => <a href={href}>{label}</a>} />);
  const html = view("published");
  for (const label of ["All · 2", "In progress · 1", "Published · 1", "Published study", "/manuscripts/paper/edit",
    "/submissions?ms=paper", "/manuscripts?status=in-progress"]) expect(html).toContain(label);
  expect(html).not.toContain("Pending manuscript");
  expect(html).not.toContain("/recommend?ms=paper");
  expect(view("in-progress")).not.toContain("Published study");
  expect(view("in-progress")).toContain("/recommend?ms=draft");
  expect(view("unknown")).toContain("Published study");
  expect(view("unknown")).toContain("Pending manuscript");
});
