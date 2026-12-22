const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const vm = require("node:vm");
const path = require("node:path");

function script(name) {
  return fs.readFileSync(path.join(__dirname, "../submission_strategy/jfr/web/static", name), "utf8");
}

test("the library check reports findings as text and changes nothing", () => {
  const code = script("library.js");
  const context = { plural: (n, one) => n + " " + one };
  vm.runInNewContext(code.slice(code.indexOf("function checkSections"), code.indexOf("load();\ngaps();")), context);
  const sections = context.checkSections({
    duplicates: [{ candidates: [{ paper_id: "one", title: "<img src=x>", note_count: 2 }, { paper_id: "two", year: 2020, doi: "10.1/x", note_count: 0 }] }],
    folder_suggestions: [{ paper_id: "one", folder_name: "<Salt>", title: "Salt study", matched_terms: ["salt"] }],
    title_repairs: [
      { paper_id: "one", current: "Salt ⠁ study", suggested: "Salt study", reason: "Same DOI", source_paper_id: "two" },
      { paper_id: "three", current: "F�ow", suggested: null, reason: "Check PDF" },
    ],
  });
  const text = JSON.stringify(sections);
  for (const part of ["<img src=x>", "one · no year · no DOI · 2 review note", "Folder: <Salt>", "Shared words: salt", "Suggested: Salt study", "From two", "Compare it with the PDF"])
    assert.ok(text.includes(part), part);
  // Everything is shown through textContent, and the check itself sends no edits.
  const check = code.slice(code.indexOf("byId('checkLibrary')"), code.indexOf("function checkSections"));
  assert.ok(!/innerHTML|'(PUT|POST|DELETE)'/.test(check));
});

test("Scout ignores stale widget refreshes and repeat submits during a manual request", async () => {
  const requests = [], messages = [], rendered = [];
  let submit;
  const panel = {
    dataset: { full: "true" },
    querySelector: () => ({ dataset: { status: "done", running: "false" } }),
    addEventListener: (_, listener) => { submit = listener; },
    appendChild: node => messages.push(node.textContent),
    set innerHTML(html) { rendered.push(html); },
  };
  const fetch = (url, opts) => new Promise(resolve => requests.push({ url, method: opts.method, resolve }));
  vm.runInNewContext(script("scout.js"), {
    document: { querySelector: () => panel, createElement: () => ({ setAttribute() {} }) },
    fetch, clearTimeout() {}, setTimeout() {}, AbortSignal,
  });
  const send = () => submit({ preventDefault() {}, target: { matches: () => true, querySelector: () => ({}) } });
  const first = send();
  await send();
  assert.equal(requests.filter(r => r.method === "POST").length, 1);
  requests[1].resolve({ ok: true, json: async () => ({ started: false, running: false }) });
  await new Promise(resolve => setImmediate(resolve));
  requests[2].resolve({ ok: true, text: async () => "fresh" });
  await first;
  requests[0].resolve({ ok: true, text: async () => "old" });
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(rendered, ["fresh"]);
  assert.match(messages[0], /30 seconds/);
});
