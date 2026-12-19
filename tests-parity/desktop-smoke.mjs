// Fresh-app navigation + planner/notes write flows, entirely in an isolated
// fixture. Starts and stops its own Rust engine and headless Chromium.
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { mkdtemp, mkdir, writeFile, readFile, access } from "node:fs/promises";
import { createServer } from "node:net";
import { createServer as httpServer } from "node:http";
import { randomUUID } from "node:crypto";
import { resolve } from "node:path";

const root = await mkdtemp("/tmp/opencode/desktop-smoke.");
const token = randomUUID();
const port = async () => {
  const server = createServer();
  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  const value = server.address().port;
  await new Promise((r) => server.close(r));
  return value;
};
const enginePort = await port(), cdpPort = await port();
// Deterministic local model discovery, never requests inference from the user's server.
const modelRequests = [];
const generationRequests = [];
const embeddingRequests = [];
let modelMode = "ready";
const modelServer = httpServer((req, res) => {
  modelRequests.push(req.url);
  res.setHeader("Content-Type", "application/json");
  if (req.url === "/v1/chat/completions" || req.url === "/v1/messages") {
    let raw = "";
    req.on("data", (part) => { raw += part; });
    req.on("end", () => {
      const body = JSON.parse(raw); generationRequests.push({ headers: req.headers, body });
      const claude = req.url === "/v1/messages";
      if (!body.stream) {
        if (body.messages[0]?.content?.startsWith("Write a concise scientific summary")) {
          res.end(JSON.stringify({ choices: [{ finish_reason: "stop", message: { content: "<think>hidden</think>Generated fixture summary." } }] }));
          return;
        }
        res.end(JSON.stringify(claude ? { stop_reason: "end_turn", content: [{ type: "text", text: "OK" }] }
          : { choices: [{ finish_reason: "stop", message: { content: "OK" } }] }));
        return;
      }
      res.setHeader("Content-Type", "text/event-stream");
      res.end(claude ? 'event: content_block_delta\ndata: {"type":"content_block_delta","delta":{"type":"text_delta","text":"Cloud fixture Δ answer."}}\n\nevent: message_stop\ndata: {"type":"message_stop"}\n\n'
        : 'data: {"choices":[{"delta":{"content":"Cloud fixture Δ answer."}}]}\n\ndata: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\ndata: [DONE]\n\n');
    });
    return;
  }
  if (req.url === "/v1/embeddings") {
    let raw = "";
    req.on("data", (part) => { raw += part; });
    req.on("end", () => {
      const body = JSON.parse(raw); embeddingRequests.push(body);
      const count = Array.isArray(body.input) ? body.input.length : 1;
      res.end(JSON.stringify({ data: Array.from({ length: count }, (_, index) => ({ index, embedding: [1, ...Array(1023).fill(0)] })) }));
    });
    return;
  }
  if (req.url !== "/v1/models") { res.statusCode = 404; res.end("{}"); return; }
  if (modelMode === "error") { res.statusCode = 503; res.end('{"error":"Fixture unavailable"}'); return; }
  if (modelMode === "empty") { res.end('{"data":[]}'); return; }
  res.end(JSON.stringify({ data: ["fixture-chat-a", "fixture-chat-b", "fixture-embedding", "fixture-rerank"].map(id => ({ id })) }));
});
await new Promise(r => modelServer.listen(0, "127.0.0.1", r));
await mkdir(`${root}/library`);
await writeFile(`${root}/library/model-settings.json`, JSON.stringify({
  lm_studio_url: `http://127.0.0.1:${modelServer.address().port}/v1`, gen_model: "fixture-chat-a",
  embed_model: "fixture-embedding", embed_dim: 1024, embed_instruction: "Fixture only.",
  rerank_provider: "off", rerank_model: "", temperature: 0.3, top_p: 0.9,
}));
const base = `http://127.0.0.1:${enginePort}`, cdp = `http://127.0.0.1:${cdpPort}`;
const engine = spawn(resolve("engine/target/debug/labui-engine"), [
  "serve", "--standalone", "--data-dir", `${root}/library`, "--allow-writes",
  "--port", `${enginePort}`, "--token-stdin", "--spa", resolve("frontend/dist"),
], { env: { ...process.env, RAG_DATA_DIR: `${root}/forbidden/rag`,
  JFR_DATA_DIR: `${root}/forbidden/jfr`, RAG_NOTES_DIR: `${root}/forbidden/notes`,
  RAG_MANUSCRIPTS_DIR: `${root}/forbidden/manuscripts`, RAG_PAPERS_DIR: `${root}/forbidden/papers` } });
engine.stdin.write(`${token}\n`);
let log = "";
engine.stdout.on("data", (s) => { log += s; });
engine.stderr.on("data", (s) => { log += s; });
let chrome, ws;
async function until(fn, name) {
  const end = Date.now() + 20000;
  while (Date.now() < end) {
    try { if (await fn()) return; } catch { /* startup/render not ready */ }
    await new Promise((r) => setTimeout(r, 75));
  }
  throw new Error(`Timed out: ${name}`);
}
const get = async (path) => {
  const r = await fetch(base + path, { headers: { Authorization: `Bearer ${token}` } });
  assert.equal(r.ok, true, `${path}: ${r.status}`);
  assert.ok(r.headers.get("content-type")?.includes("application/json"), `${path}: expected JSON`);
  return r.json();
};
const post = async (path, body) => {
  const r = await fetch(base + path, { method: "POST", headers: { Authorization: `Bearer ${token}`, "Content-Type": "application/json" }, body: JSON.stringify(body) });
  assert.equal(r.ok, true, `${path}: ${r.status}`);
  return r.json();
};
let id = 0;
const pending = new Map(), errors = [], externalRequests = [];
function send(method, params = {}) {
  const key = ++id;
  return new Promise((resolve, reject) => {
    const timeout = setTimeout(() => { pending.delete(key); reject(new Error(method)); }, 25000);
    pending.set(key, { resolve: (v) => { clearTimeout(timeout); resolve(v); }, reject });
    ws.send(JSON.stringify({ id: key, method, params }));
  });
}
async function evaluate(expression) {
  const result = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
  if (result.exceptionDetails) throw new Error(JSON.stringify(result.exceptionDetails));
  return result.result.value;
}
const wait = (expression) => until(() => evaluate(`!!(${expression})`), expression);
async function click(text) {
  assert.equal(await evaluate(`(() => {
    const b=[...document.querySelectorAll("button,a,summary")].find(b=>b.textContent.trim()===${JSON.stringify(text)});
    if(!b||b.matches(":disabled"))return false; b.click();return true;
  })()`), true, `enabled control ${text}`);
}
async function fill(selector, value) {
  await evaluate(`(() => {
    const e=document.querySelector(${JSON.stringify(selector)});
    if(!e)throw new Error("Missing field");
    Object.getOwnPropertyDescriptor(Object.getPrototypeOf(e),"value").set.call(e,${JSON.stringify(value)});
    e.dispatchEvent(new Event(e.tagName==="SELECT"?"change":"input",{bubbles:true}));
  })()`);
}
async function field(label, value) {
  const selector = await evaluate(`(() => {
    const l=[...document.querySelectorAll("label")].find(l=>l.querySelector("span")?.textContent===${JSON.stringify(label)});
    const e=l?.querySelector("input,textarea");if(!e)throw new Error("Missing label");
    e.dataset.smoke="active"; return '[data-smoke="active"]';
  })()`);
  await fill(selector, value);
  await evaluate(`document.querySelector('[data-smoke="active"]').removeAttribute("data-smoke")`);
}
async function shot(name) {
  const { data } = await send("Page.captureScreenshot", { format: "png" });
  await writeFile(`${root}/${name}.png`, Buffer.from(data, "base64"));
}
async function checkSidebar(workspace) {
  await wait(`document.querySelector(".bench-sidebar")?.getBoundingClientRect().width>0 && !document.querySelector(".bench-sidebar").hidden && !document.querySelector('.bench-sidebar[role="dialog"]')`);
  assert.equal(await evaluate(`(() => {
    const nav=document.querySelector(${JSON.stringify(`nav[aria-label="${workspace} navigation"]`)});
    const side=nav?.closest(".bench-sidebar"), main=document.querySelector("#app-content"), header=document.querySelector(".bench-header");
    if(!side||!main||!header)return false;
    const a=side.getBoundingClientRect(), b=main.getBoundingClientRect(), h=header.getBoundingClientRect();
    return a.width>0&&a.right<=b.left+1&&a.top>=h.bottom-1
      &&getComputedStyle(nav).flexDirection==="column"
      &&!!header.querySelector('nav[aria-label="Workspaces"]')
      &&!header.querySelector(".bench-navigation");
  })()`), true, `${workspace}: categories above, tool links on the left`);
}
try {
  await until(() => get("/api/ready").then((r) => r.standalone && r.allow_writes), "standalone ready");
  assert.equal((await get("/api/rag/library")).total_all, 0);
  for (const path of ["/api/tasks","/api/experiments","/api/manuscripts","/api/submissions","/api/rag/notes","/api/rag/projects","/api/rag/memory","/api/rag/style"])
    assert.deepEqual(await get(path), [], `empty ${path}`);
  assert.equal((await get("/api/scout/status")).scheduled, false);
  chrome = spawn("chromium", ["--headless=new", "--disable-gpu", "--disable-extensions",
    "--no-first-run", "--no-default-browser-check", `--user-data-dir=${root}/chromium`,
    `--remote-debugging-port=${cdpPort}`, "about:blank"], { stdio: "ignore" });
  await until(() => fetch(`${cdp}/json/version`).then((r) => r.ok), "Chromium ready");
  const target = await (await fetch(`${cdp}/json/new?about:blank`, { method: "PUT" })).json();
  ws = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((r, j) => { ws.onopen = r; ws.onerror = j; });
  ws.onmessage = ({ data }) => {
    const m = JSON.parse(data);
    if (m.id) {
      const p = pending.get(m.id); pending.delete(m.id);
      if (m.error) p?.reject(new Error(JSON.stringify(m.error))); else p?.resolve(m.result);
    } else if (m.method === "Runtime.exceptionThrown") errors.push(m.params.exceptionDetails.text);
    else if (m.method === "Network.requestWillBeSent" && /^https?:/.test(m.params.request.url) && !m.params.request.url.startsWith(base + "/"))
      externalRequests.push(m.params.request.url);
  };
  await send("Runtime.enable"); await send("Page.enable"); await send("Network.enable");
  await send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 1000, deviceScaleFactor: 1, mobile: false });
  await send("Page.addScriptToEvaluateOnNewDocument", { source: `window.__LABUI__={token:${JSON.stringify(token)}};` });
  await send("Page.navigate", { url: base });
  await wait(`document.body.textContent.includes("A clean bench.")`);
  assert.equal((await get("/api/dashboard")).manuscript_count, 0);
  for (const label of ["Out for review","Research memory","Manuscripts","Conversations","Notes"])
    assert.equal(await evaluate(`document.body.textContent.includes(${JSON.stringify(label)})`), true);
  await shot("github-dashboard-empty");
  const paletteKey = (key, modifiers = 0) => send("Input.dispatchKeyEvent", {
    type: "keyDown", key, code: key === "k" ? "KeyK" : key, modifiers,
  });
  await evaluate(`document.querySelector('.dashboard-page button[aria-haspopup="dialog"]').click()`);
  await wait(`document.activeElement?.id==="cmdk-input"`);
  await fill("#cmdk-input", "overview");
  await paletteKey("ArrowDown");
  await wait(`document.querySelector('#cmdk-list [aria-selected="true"]')?.textContent.includes("Research & AI overview")`);
  await paletteKey("Escape");
  await wait(`!document.querySelector("#cmdk")`);
  await paletteKey("k", 2);
  await wait(`document.activeElement?.id==="cmdk-input"`);
  await fill("#cmdk-input", "theme: sage");
  await paletteKey("Enter");
  await wait(`!document.querySelector("#cmdk") && document.documentElement.dataset.palette==="sage"`);
  await evaluate(`document.querySelector(".bench-search").click()`);
  await wait(`document.activeElement?.id==="cmdk-input"`);
  await fill("#cmdk-input", "theme: bench");
  await paletteKey("Enter");
  await wait(`!document.querySelector("#cmdk") && document.documentElement.dataset.palette==="bench"`);
  await evaluate(`document.querySelector(".global-model-trigger").click()`);
  await wait(`document.querySelector('[aria-label="Available generation models"]')?.textContent.includes("fixture-chat-b")`);
  await evaluate(`[...document.querySelectorAll(".model-option")].find(e=>e.textContent.includes("fixture-chat-b")).click()`);
  await wait(`document.querySelector(".global-model-trigger").textContent.includes("fixture-chat-b")`);
  assert.match(await evaluate(`document.querySelector(".global-model-trigger").getAttribute("aria-label")`), /LM Studio · fixture-chat-b/);
  const generatorStatus = await get("/api/rag/status");
  assert.equal(generatorStatus.generator_provider_id, "lmstudio");
  assert.equal(generatorStatus.generator_configured, true);
  assert.equal(generatorStatus.ollama, true);
  assert.equal(generatorStatus.generator_connection_verified, false);
  await shot("github-global-model-picker");
  modelMode = "error";
  await click("Refresh");
  await wait(`document.querySelector("#global-model-popover")?.textContent.includes("Model list unavailable")`);
  assert.equal(await evaluate(`document.querySelector(".global-model-trigger").textContent.includes("fixture-chat-b")`), true);
  await shot("github-model-picker-unavailable");
  modelMode = "empty";
  await click("Refresh");
  await wait(`document.querySelector("#global-model-popover")?.textContent.includes("No models found")`);
  modelMode = "ready";
  await click("Refresh");
  await wait(`document.querySelector(".model-option")`);
  await click("Use default");
  await wait(`document.querySelector(".global-model-trigger").textContent.includes("fixture-chat-a")`);
  await evaluate(`[...document.querySelectorAll(".model-option")].find(e=>e.textContent.includes("fixture-chat-b")).click()`);
  await wait(`document.querySelector(".global-model-trigger").textContent.includes("fixture-chat-b")`);
  await send("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", code: "Escape" });
  await wait(`!document.querySelector("#global-model-popover")`);
  assert.equal(await evaluate(`document.activeElement===document.querySelector(".global-model-trigger")`), true);
  await click("Lab");
  await wait(`document.querySelector('[data-space-overview="lab"]')?.textContent.includes("Tasks to focus on")`);
  assert.deepEqual(await evaluate(`[...document.querySelectorAll('nav[aria-label="Lab navigation"] a')].map(a=>a.textContent)`),
    ["Overview","Calendar","Tasks","Experiments","Equipment inventory"]);
  await checkSidebar("Lab");
  await shot("lab-top-categories-left-tools");
  await click("New task"); await wait(`location.search.includes("new=task") && document.querySelector("fieldset")`); await field("Title", "Smoke task"); await click("Save task");
  await wait(`!document.querySelector("fieldset")`);
  assert.equal((await get("/api/tasks"))[0].title, "Smoke task");
  await click("Tasks"); await wait(`document.body.textContent.includes("Smoke task")`);
  await click("New experiment");
  await wait(`document.querySelector("fieldset")`);
  await field("Name", "Smoke experiment");
  await field("Notes (Markdown, mirrored to Notes)", "Initial mirrored note.");
  await click("Close");
  await wait(`document.body.textContent.includes("Keep editing")`);
  await click("Keep editing");
  await wait(`document.body.textContent.includes("Recovery copy saved locally")`);
  await click("Close");
  await click("Keep draft and close");
  await wait(`!document.querySelector("fieldset")`);
  assert.equal((await get("/api/experiments")).length, 0);
  await click("New experiment");
  await wait(`document.body.textContent.includes("Recovered an unfinished experiment")`);
  assert.equal(await evaluate(`[...document.querySelectorAll("textarea")].some(e=>e.value==="Initial mirrored note.")`), true);
  await click("Save experiment"); await wait(`!document.querySelector("fieldset")`);
  assert.equal((await get("/api/plan/draft/experiment")).draft, null);
  const experiment = (await get("/api/experiments"))[0];
  assert.equal(experiment.name, "Smoke experiment");
  await click("Overview");
  await wait(`document.querySelector('[data-space-overview="lab"]')?.textContent.includes("Smoke experiment")`);
  await paletteKey("k", 2);
  await wait(`document.activeElement?.id==="cmdk-input"`);
  await fill("#cmdk-input", "Smoke experiment");
  await wait(`document.querySelector('#cmdk-list [aria-selected="true"]')?.textContent.includes("Smoke experiment")`);
  await fill("#cmdk-input", "Smoke task");
  await wait(`!document.querySelector("#cmdk-list").textContent.includes("Smoke experiment") && document.querySelector('#cmdk-list [aria-selected="true"]')?.textContent.includes("Smoke task")`);
  await shot("global-search-task");
  await paletteKey("Enter");
  await wait(`location.search.includes("open=task:") && document.querySelector("fieldset input")?.value==="Smoke task"`);
  await click("Close");
  await click("Research & AI"); await click("Notes");
  await checkSidebar("Research & AI");
  await wait(`document.body.textContent.includes("Smoke experiment")`);
  await evaluate(`[...document.querySelectorAll("aside button")].find(b=>b.textContent.includes("Smoke experiment")).click()`);
  await wait(`document.querySelector('textarea[aria-label="Note content"]')`);
  await fill('textarea[aria-label="Note content"]', "Edited mirrored note.");
  await click("Save note"); await wait(`document.body.textContent.includes("Saved and synced")`);
  assert.equal((await get(`/api/experiments/${experiment.id}`)).notes_md, "Edited mirrored note.");
  await click("New folder"); await field("Name", "Smoke folder"); await click("Save folder");
  await wait(`!document.querySelector("h2") || document.querySelector("h2").textContent!=="New folder"`);
  assert.ok((await get("/api/rag/notes/folders")).some((f) => f.name === "Smoke folder"));
  await click("New note"); await field("Title", "Smoke note"); await click("Create note");
  await wait(`document.querySelector('input[aria-label="Note title"]')?.value==="Smoke note"`);
  await fill('textarea[aria-label="Note content"]', "A standalone Markdown note.");
  await click("Save note"); await wait(`[...document.querySelectorAll('[role="status"]')].some(e=>e.textContent==="Saved.")`);
  const note = (await get("/api/rag/notes")).find((n) => n.title === "Smoke note");
  assert.ok(note);
  const folder = (await get("/api/rag/notes/folders")).find((f) => f.name === "Smoke folder");
  await evaluate(`document.querySelector('label select').dataset.smoke="folder"`);
  await fill('[data-smoke="folder"]', folder.id);
  await until(() => get("/api/rag/notes").then((rows) => rows.find((n) => n.id === note.id)?.folder === folder.id), "note folder move");
  await shot("notes-write-flow");
  await fill('textarea[aria-label="Note content"]', "Pending local note.");
  await evaluate(`window.confirm=()=>false`);
  await paletteKey("k", 2);
  await wait(`document.activeElement?.id==="cmdk-input"`);
  await fill("#cmdk-input", "Lab overview");
  await paletteKey("Enter");
  await wait(`!document.querySelector("#cmdk")`);
  assert.equal(await evaluate(`document.querySelector('[aria-label="Note content"]').value`), "Pending local note.");
  await click("Dashboard");
  assert.equal(await evaluate(`location.pathname`), "/research/notes");
  await evaluate(`[...document.querySelectorAll("aside button")].find(b=>b.textContent.includes("Smoke experiment")).click()`);
  assert.equal(await evaluate(`document.querySelector('[aria-label="Note content"]').value`), "Pending local note.");
  const otherNote = await fetch(`${base}/api/rag/notes/${note.id}`, { method: "PUT",
    headers: { Authorization: `Bearer ${token}`, "Content-Type": "application/json" },
    body: JSON.stringify({title: "Smoke note", content: "Note from another window."}) });
  assert.equal(otherNote.status, 200);
  await click("Save note");
  await wait(`document.body.textContent.includes("This note changed elsewhere")`);
  assert.equal(await evaluate(`document.querySelector('[aria-label="Note content"]').value`), "Pending local note.");
  await evaluate(`window.confirm=()=>true`);
  await click("Reload saved note");
  await wait(`document.querySelector('[aria-label="Note content"]').value==="Note from another window."`);
  const ms = await post("/api/manuscripts", { title: "Dashboard fixture manuscript", abstract: "Isolated test abstract.", principal_claim: "Isolated test claim." });
  const journal = await post("/api/journals", { name: "Dashboard fixture journal" });
  const sub = await post("/api/submissions", { manuscript_id: ms.id, journal_id: journal.id, initial_state: "submitted", occurred_on: new Date().toISOString().slice(0,10) });
  // Fixture-only memory records: never invoke a real model just to seed a UI test.
  const seeded = spawnSync("python3", ["-c", `
import sqlite3, sys, time, json
from pathlib import Path
root = Path(sys.argv[1])
assert str(root).startswith("/tmp/opencode/desktop-smoke.")
with sqlite3.connect(root / "library/rag/memory.db") as conn:
    conn.execute("INSERT INTO sessions(session_id,title,agent_id,created_at,updated_at,turn_count) VALUES(?,?,?,?,?,1)",
        ("dashboard-fixture-session","Dashboard saved conversation","chat",time.time(),time.time()))
    conn.execute("INSERT INTO turns(turn_id,session_id,turn_index,role,content,created_at) VALUES(?,?,0,'user',?,?)",
         ("dashboard-fixture-turn","dashboard-fixture-session","A question from the saved fixture conversation.",time.time()))
    conn.execute("INSERT INTO turns(turn_id,session_id,turn_index,role,content,sources_json,created_at) VALUES(?,?,1,'assistant',?,?,?)",
        ("reader-fixture-turn","dashboard-fixture-session","A fixture answer with a paper source [1].",
         json.dumps([{"n":1,"paper_id":"reader_fixture","title":"Selectable fixture paper","page_start":2,"page_end":2}]),time.time()))
    conn.execute("CREATE TABLE memories(memory_id TEXT,content TEXT,memory_type TEXT,importance REAL,source_query TEXT,created_at REAL,access_count INTEGER)")
    conn.execute("INSERT INTO memories VALUES('dashboard-fixture-memory','A retained fixture finding.','finding',0.7,'Fixture?',?,0)",(time.time(),))
`, root], { encoding: "utf8" });
  assert.equal(seeded.status, 0, seeded.stderr);
  await click("Dashboard");
  await wait(`document.body.textContent.includes("Waiting on a journal") && document.body.textContent.includes("Dashboard fixture manuscript")`);
  const home = await get("/api/dashboard");
  assert.equal(home.manuscript_count, 1);
  assert.equal(home.in_progress_count, 1);
  assert.equal(home.published_count, 0);
  assert.equal(home.total_subs, 1);
  assert.equal(home.journal_count, 1);
  assert.equal(home.active_sub_count, 1);
  assert.equal(home.chat_session_count, 1);
  assert.equal(home.recent_findings[0].content, "A retained fixture finding.");
  await shot("github-dashboard-populated");
  await evaluate(`document.querySelector('.dashboard-page a[href="/manuscripts"]').click()`);
  await wait(`document.querySelector('table a[href^="/manuscripts/"]')`);
  await click("Edit");
  await wait(`document.querySelector('input[name="title"]')?.value === "Dashboard fixture manuscript"`);
  await fill('input[name="techniques"]', "imaging, spectroscopy");
  await fill('textarea[name="authors"]', "Li, Mei\nZoë");
  await fill('input[name="corresponding_author"]', "Zoë");
  await fill('input[name="target_journal"]', "Fixture Journal");
  await fill('textarea[name="file_links"]', "https://files.example/draft\nhttps://files.example/figures");
  await click("Save changes");
  await wait(`location.pathname === "/manuscripts" && document.querySelector("table")?.textContent.includes("spectroscopy")`);
  assert.deepEqual(JSON.parse((await get("/api/manuscripts/" + ms.id)).techniques_json), ["imaging","spectroscopy"]);
  assert.equal(await evaluate(`document.querySelector("table").textContent.includes("Target · Fixture Journal") &&
    document.querySelector("table").textContent.includes("Corresponding · Zoë") &&
    document.querySelectorAll('table a[href^="https://files.example/"]').length === 2`), true);
  await shot("manuscript-registry");
  await click("Published · 0");
  await wait(`document.body.textContent.includes("No manuscripts published.")`);
  await click("In progress · 1");
  await wait(`document.querySelector("table")?.textContent.includes("Dashboard fixture manuscript")`);
  await click("History");
  await wait(`location.pathname === "/submissions" && document.body.textContent.includes("Submission history for Dashboard fixture manuscript")`);
  assert.equal(await evaluate(`document.body.textContent.includes("Revisions → Revision submitted → Accepted")`), true);
  await click("Start submission");
  await wait(`document.querySelector('[role="dialog"] select')?.value === ${JSON.stringify(ms.id)}`);
  await click("+ New manuscript record");
  await wait(`document.querySelector('[role="dialog"] textarea[name="authors"]')`);
  assert.equal(await evaluate(`[...document.querySelectorAll('[role="dialog"] button')]
    .find(b => b.textContent.trim() === "Start submission")?.disabled`), true);
  await field("Title", "Quick fixture manuscript");
  await field("Abstract", "Quick abstract");
  await field("Principal claim", "Separate claim");
  await fill('[role="dialog"] textarea[name="authors"]', "Li, Mei");
  await fill('[role="dialog"] input[name="corresponding_author"]', "Li, Mei");
  await fill('[role="dialog"] input[name="target_journal"]', "Planned Journal");
  await fill('[role="dialog"] textarea[name="file_links"]', "https://files.example/quick");
  await click("Create manuscript");
  await wait(`document.querySelector('[role="dialog"] select')?.selectedOptions[0]?.textContent === "Quick fixture manuscript"`);
  const quickId = await evaluate(`document.querySelector('[role="dialog"] select').value`);
  assert.notEqual(quickId, ms.id);
  const quick = await get("/api/manuscripts/" + quickId);
  assert.equal(quick.target_journal, "Planned Journal");
  assert.equal(quick.corresponding_author, "Li, Mei");
  assert.deepEqual(JSON.parse(quick.file_links_json), ["https://files.example/quick"]);
  await evaluate(`document.querySelector('[role="dialog"] button').click()`);
  await wait(`!document.querySelector('[role="dialog"]')`);
  assert.equal((await get("/api/dashboard")).total_subs, 1);
  await click("Dashboard");
  await wait(`document.querySelector('.home-focus a[href^="/submissions/"]')`);
  await evaluate(`document.querySelector('.home-focus a').click()`);
  await wait(`location.pathname===${JSON.stringify(`/submissions/${sub.id}`)} && document.body.textContent.includes("Dashboard fixture journal")`);
  await wait(`document.querySelector('[aria-label="Publication path"] [aria-current="step"]')?.textContent.includes("Submitted")`);
  await click("Edit timeline dates");
  await wait(`document.activeElement?.id === "timeline"`);
  await evaluate("history.back()");
  await wait(`!location.hash`);
  await evaluate("history.back()");
  await wait(`location.pathname==="/" && document.querySelector(".dashboard-page")`);
  await evaluate(`document.querySelector('.dashboard-page a[href="/research/chat?session=dashboard-fixture-session"]').click()`);
  await wait(`location.search.includes("session=dashboard-fixture-session") && document.body.textContent.includes("A question from the saved fixture conversation.")`);
  await wait(`document.querySelector('button[aria-current="true"]')?.textContent.includes("Dashboard saved conversation")`);
  await evaluate("window.confirm=()=>true");
  await wait(`document.body.textContent.includes("Save to memory")`);
  await click("Save to memory");
  await wait(`document.body.textContent.includes("Saved to research memory")`);
  await click("Saved to research memory");
  await wait(`location.pathname==="/research/memory" && document.querySelectorAll("main article").length===2`);
  await fill('input[aria-label="Search research memory"]', "answer");
  await click("Search");
  await wait(`document.querySelectorAll("main article").length===1 && document.querySelector("main article a")?.getAttribute("href")==="/research/chat?session=dashboard-fixture-session"`);
  await shot("research-memory-search");
  await evaluate("window.confirm=()=>false");
  await click("Delete memory");
  assert.equal((await get("/api/rag/memory")).length, 2);
  await evaluate("window.confirm=()=>true");
  await click("Delete memory");
  await wait(`document.body.textContent.includes("Memory deleted.") && document.querySelectorAll("main article").length===1`);
  assert.equal((await get("/api/rag/memory"))[0].memory_id,"dashboard-fixture-memory");
  assert.equal((await get("/api/rag/sessions/dashboard-fixture-session")).turns.length, 2);
  await click("Dashboard");
  await wait(`location.pathname==="/" && document.querySelector(".dashboard-page")`);
  await evaluate(`[...document.querySelectorAll('.dashboard-page a')].find(a=>a.href.includes("note=")&&a.textContent.includes("Smoke note")).click()`);
  await wait(`document.querySelector('input[aria-label="Note title"]')?.value==="Smoke note"`);
  await click("Dashboard");
  await wait(`document.querySelector(".dashboard-page")`);
  await click("Add papers");
  await wait(`location.pathname==="/research/upload" && document.body.textContent.includes("Drag PDFs or a folder here")`);
  assert.equal(await evaluate(`document.body.textContent.includes("has not been ported")`), false);
  await writeFile(`${root}/smoke upload.pdf`, "%PDF-1.4\n1 0 obj <</Type/Catalog>> endobj\ntrailer <</Root 1 0 R>>\n%%EOF");
  await send("DOM.enable");
  const documentNode = await send("DOM.getDocument", { depth: 1 });
  const fileInputNode = await send("DOM.querySelector", {
    nodeId: documentNode.root.nodeId, selector: 'input[type="file"][accept*="pdf"]',
  });
  assert.ok(fileInputNode.nodeId, "Add papers file input");
  await send("DOM.setFileInputFiles", { files: [`${root}/smoke upload.pdf`], nodeId: fileInputNode.nodeId });
  await evaluate(`document.querySelector('input[type="file"][accept*="pdf"]').dispatchEvent(new Event("change", { bubbles: true }))`);
  await wait(`document.body.textContent.includes("1 file · 0 ok · 0 failed")`);
  await click("Upload all");
  await wait(`document.body.textContent.includes("1 file · 1 ok · 0 failed") && document.body.textContent.includes("Uploads finished")`);
  await access(`${root}/library/papers/smoke upload.pdf`);
  await shot("add-papers-uploaded");
  await click("Dashboard");
  await wait(`document.querySelector(".dashboard-page")`);
  await click("Research & AI");
   await click("Library"); await wait(`document.body.textContent.includes("Your library is empty.")`);
   await click("Writing & Publishing"); await wait(`document.querySelector('[data-space-overview="writing"]')?.textContent.includes("Publication progress")`);
   await checkSidebar("Writing & Publishing");
   await shot("writing-top-categories-left-tools");
  await evaluate("history.back()");
  await wait(`location.pathname==="/library" && document.querySelector('nav[aria-label="Research & AI navigation"]')`);
  await click("Lab display ↗"); await wait(`document.body.textContent.includes("From the evidence")`);
  assert.equal(await evaluate(`!!document.querySelector("header.bench-header")`), false);
  await click("Exit display"); await wait(`location.pathname==="/library"`);
  await click("Settings"); await wait(`document.querySelector('select option[value="fixture-chat-b"]')`);
  assert.equal(await evaluate(`document.querySelectorAll('[role="group"][aria-label="Theme"] button').length`), 6);
  assert.equal(await evaluate(`document.querySelectorAll('[role="group"][aria-label="Fonts"] button').length`), 6);
  await click("light");
  assert.equal(await evaluate(`document.documentElement.classList.contains("dark")`), false);
  for (const [name, key] of [["Bench", "bench"], ["Sage", "sage"], ["Harbor", "harbor"], ["Plum", "plum"], ["Ochre", "ochre"], ["Graphite", "graphite"]]) {
    await evaluate(`[...document.querySelectorAll('[aria-label="Theme"] button')].find(e=>e.textContent.includes(${JSON.stringify(name)})).click()`);
    assert.equal(await evaluate(`document.documentElement.dataset.palette`), key);
  }
  await evaluate(`[...document.querySelectorAll('[aria-label="Theme"] button')].find(e=>e.textContent.includes("Sage")).click()`);
  assert.notEqual(await evaluate(`getComputedStyle(document.documentElement).getPropertyValue("--signal").trim()`), "#de4b2c");
  await evaluate(`[...document.querySelectorAll('[aria-label="Fonts"] button')].find(e=>e.querySelector(".font-semibold")?.textContent==="System").click()`);
  assert.equal(await evaluate(`document.documentElement.dataset.font`), "system");
  for (const [name, family] of [["Editorial", "Public Sans"], ["Classic", "Inter"], ["Plex", "IBM Plex Sans"], ["Readable", "Atkinson Hyperlegible"], ["Modern", "DM Sans"]]) {
    await evaluate(`[...document.querySelectorAll('[aria-label="Fonts"] button')].find(e=>e.querySelector(".font-semibold")?.textContent===${JSON.stringify(name)}).click()`);
    assert.ok((await evaluate(`getComputedStyle(document.body).fontFamily`)).includes(family), `font family for ${name}`);
    assert.equal(await evaluate(`document.fonts.load('14px "${family}"').then(faces=>faces.length>0&&faces.every(f=>f.status==="loaded"))`), true);
  }
  await click("Dots");
  await shot("settings-appearance-light");
  await click("dark");
  assert.equal(await evaluate(`document.documentElement.classList.contains("dark")`), true);
  await click("system");
  await send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: "light" }] });
  await wait(`!document.documentElement.classList.contains("dark")`);
  await send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: "dark" }] });
  await wait(`document.documentElement.classList.contains("dark")`);
  await click("dark");
  await shot("settings-appearance-dark");
  await evaluate(`document.querySelector('h2#models-heading').closest("section").querySelector("select").dataset.smoke="gen-model"`);
  await fill('[data-smoke="gen-model"]', "fixture-chat-b");
  await click("Model server & retrieval configuration");
  await evaluate(`document.querySelector('#models-heading').closest("section").querySelector('input[type="url"]').dataset.smoke="model-url"`);
  await fill('[data-smoke="model-url"]', "file:///etc/passwd");
  await click("Save model configuration");
  await wait(`document.body.textContent.includes("Use an HTTP(S) model server URL")`);
  await fill('[data-smoke="model-url"]', `http://127.0.0.1:${modelServer.address().port}/v1`);
  await evaluate(`[...document.querySelectorAll('section[aria-labelledby="models-heading"] label')].find(label=>label.textContent.trim()==="Temperature").querySelector("input").dataset.smoke="temperature"`);
  await fill('[data-smoke="temperature"]', "0.5");
  await evaluate(`window.confirm=()=>false`);
  await click("Dashboard");
  assert.equal(await evaluate(`location.pathname`), "/settings", "Protect unsaved retrieval settings");
  await evaluate(`window.confirm=()=>true`);
  await click("Save model configuration");
  await wait(`document.body.textContent.includes("Saved configuration is pending restart")`);
  const saved = JSON.parse(await readFile(`${root}/library/model-settings.json`, "utf8"));
  assert.equal(saved.temperature, 0.5);
  assert.equal((await get("/api/settings/models")).running.temperature, 0.3);
  assert.equal((await get("/api/settings/models")).restart_required, true);
  await evaluate(`document.querySelector("#models-heading").scrollIntoView()`);
  await shot("settings-models-pending-restart");
  await click("Discard pending configuration");
  await wait(`document.body.textContent.includes("Pending configuration discarded")`);
  assert.equal((await get("/api/settings/models")).restart_required, false);
  await send("Page.reload");
  await wait(`document.documentElement.dataset.font==="modern" && document.querySelector('[aria-label="Generation model preference"]')?.value==="fixture-chat-b"`);
  assert.equal(await evaluate(`document.documentElement.dataset.palette`), "sage");
  assert.equal(await evaluate(`document.documentElement.dataset.bg`), "dots");
  assert.equal(await evaluate(`document.documentElement.classList.contains("dark")`), true);
  await click("Research & AI"); await click("Chat & agents");
  await wait(`document.querySelector('select[aria-label="Generation model"]')?.value==="fixture-chat-b"`);
  await fill('select[aria-label="Generation model"]', "fixture-chat-a");
  await click("Settings");
  await wait(`document.querySelector('[aria-label="Generation model preference"]')?.value==="fixture-chat-a"`);
  await send("Emulation.setDeviceMetricsOverride", { width: 390, height: 844, deviceScaleFactor: 1, mobile: false });
  assert.equal(await evaluate(`document.documentElement.scrollWidth<=innerWidth`), true);
  await shot("settings-mobile");
  await click("Dashboard");
  await wait(`document.querySelector(".dashboard-page")`);
  assert.equal(await evaluate(`document.documentElement.scrollWidth<=innerWidth`), true);
  await shot("github-dashboard-mobile");
  await evaluate(`document.querySelector(".global-model-trigger").click()`);
  await wait(`document.querySelector("#global-model-popover")`);
  assert.equal(await evaluate(`(() => {const r=document.querySelector("#global-model-popover").getBoundingClientRect();return r.left>=0&&r.right<=innerWidth;})()`), true);
  await shot("github-model-picker-mobile");
  await send("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", code: "Escape" });
  assert.ok(modelRequests.length > 0);
  assert.ok(modelRequests.every(path => path === "/v1/models"), "settings must never trigger inference");
  assert.equal(generationRequests.length, 0);
  await click("Settings");
  await wait(`document.querySelector("#models-heading")`);
  await evaluate(`window.confirm=()=>true`);
  await click("Test retrieval embeddings");
  await wait(`document.querySelector("#models-heading").closest("section").textContent.includes("Embedding inference passed")`);
  assert.equal(embeddingRequests.length, 1);
  assert.deepEqual(embeddingRequests[0].input, ["Acceptance probe: a short scientific passage."]);
  // Cloud provider settings and chat use loopback fakes only. No real API keys,
  // external inference, retrieval reconfiguration or background passage sending.
  await send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 1000, deviceScaleFactor: 1, mobile: false });
  await click("Settings");
  await wait(`document.querySelector('[aria-label="Generation provider"]')`);
  const retrievalBefore = await get("/api/settings/models");
  await fill('[aria-label="Generation provider"]', "openai");
  await fill('[aria-label="Generation API base URL"]', `http://127.0.0.1:${modelServer.address().port}/v1`);
  await fill('[aria-label="Cloud API key"]', "browser-fixture-key");
  await fill('[aria-label="Provider model ID"]', "fixture-chat-b");
  await evaluate(`document.querySelector("#generation-heading").closest("section").querySelector("form").requestSubmit()`);
  await wait(`document.querySelector("#generation-heading").closest("section").textContent.includes("Consent is required")`);
  assert.equal((await get("/api/settings/generation")).active_provider, "lmstudio");
  await evaluate(`document.querySelector('[aria-label="Allow cloud research context"]').click()`);
  await click("Discover provider models");
  await wait(`document.querySelector("#generation-heading").closest("section").textContent.includes("model IDs returned")`);
  assert.equal(generationRequests.length, 0, "Discovery is not inference");
  await click("Save and use provider");
  await wait(`document.querySelector("#generation-heading").closest("section").textContent.includes("Provider saved and applied")`);
  await wait(`document.querySelector(".global-model-trigger").textContent.includes("OpenAI") && document.querySelector(".global-model-trigger").textContent.includes("fixture-chat-b")`);
  assert.equal(await evaluate(`document.querySelector('[aria-label="Cloud API key"]').value`), "");
  const publicGeneration = await get("/api/settings/generation");
  assert.ok(!JSON.stringify(publicGeneration).includes("browser-fixture-key"));
  assert.equal(await evaluate(`Object.values(localStorage).some(value=>value.includes("browser-fixture-key"))`), false);
  assert.ok(!(await readFile(`${root}/library/.credentials/generation.json`, "utf8")).includes("browser-fixture-key"));
  assert.deepEqual(await get("/api/settings/models"), retrievalBefore, "Cloud selection cannot redirect retrieval");
  const activeCloud = await get("/api/rag/models");
  const stale = await fetch(`${base}/api/rag/query`, { method: "POST", headers: { Authorization: `Bearer ${token}`, "Content-Type": "application/json" },
    body: JSON.stringify({ query: "Do not send this stale request", gen_provider: "lmstudio", web_search: false }) });
  assert.equal(stale.status, 409);
  const blocked = await fetch(`${base}/api/rag/knowledge/extract`, { method: "POST", headers: { Authorization: `Bearer ${token}`, "Content-Type": "application/json" }, body: "{}" });
  assert.equal(blocked.status, 409, "Cloud extraction requires separate opt-in");
  assert.equal(generationRequests.length, 0);
  await evaluate(`document.querySelector("#generation-heading").scrollIntoView()`);
  await shot("cloud-provider-settings");
  await send("Emulation.setDeviceMetricsOverride", { width: 390, height: 844, deviceScaleFactor: 1, mobile: false });
  await evaluate(`document.querySelector("#generation-heading").scrollIntoView()`);
  assert.equal(await evaluate(`document.documentElement.scrollWidth<=innerWidth`), true);
  await shot("cloud-provider-settings-mobile");
  await send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 1000, deviceScaleFactor: 1, mobile: false });
  await evaluate(`window.confirm=()=>true`);
  await click("Test model (may incur a charge)");
  await wait(`document.querySelector("#generation-heading").closest("section").textContent.includes("provider returned text")`);
  assert.equal(generationRequests.length, 1);
  assert.deepEqual(generationRequests[0].body.messages, [{ role: "user", content: "Reply with OK." }]);
  await click("Research & AI"); await click("Chat & agents");
  await wait(`document.body.textContent.includes("cloud generation")`);
  await evaluate(`document.querySelector('[aria-label="Include web search"]').click()`);
  await fill("textarea", "Local fake cloud streaming test");
  await click("Send");
  await wait(`document.body.textContent.includes("Cloud fixture Δ answer.") && ![...document.querySelectorAll("button")].some(b=>b.textContent==="Stop")`);
  assert.equal(generationRequests.length, 2);
  assert.equal(generationRequests[1].headers.authorization, "Bearer browser-fixture-key");
  assert.equal(generationRequests[1].body.model, "fixture-chat-b");
  assert.equal(generationRequests[1].body.reasoning_effort, undefined);
  await shot("cloud-provider-chat");
  await evaluate(`window.confirm=()=>false`);
  await fill("textarea", "Compare those results");
  await click("Send");
  assert.equal(await evaluate(`document.querySelector("textarea").value`), "Compare those results");
  assert.equal(generationRequests.length, 2);
  await evaluate(`window.confirm=()=>true`);
  await click("Send");
  await wait(`document.querySelectorAll(".labui-prose").length>=2 && ![...document.querySelectorAll("button")].some(b=>b.textContent==="Stop")`);
  const turns = generationRequests[2].body.messages;
  assert.deepEqual(turns.map(m=>m.role), ["system","user","assistant","user"]);
  assert.equal(turns[1].content, "Local fake cloud streaming test");
  assert.ok(turns[2].content.includes("Cloud fixture Δ answer."));
  assert.ok(turns[3].content.includes("Compare those results"));
  await click("Settings");
  await wait(`document.querySelector('[aria-label="Generation provider"]')?.value==="openai"`);
  await evaluate(`document.querySelector('[aria-label="Clear saved API key"]').click()`);
  await click("Save and use provider");
  await wait(`document.querySelector("#generation-heading").closest("section").textContent.includes("Key status: not configured")`);
  const disconnected = await fetch(`${base}/api/rag/query`, { method: "POST", headers: { Authorization: `Bearer ${token}`, "Content-Type": "application/json" },
    body: JSON.stringify({ query: "Disconnected", gen_provider: "openai", gen_scope: activeCloud.selection_scope, web_search: false }) });
  assert.equal(disconnected.status, 503);
  assert.equal(generationRequests.length, 3, "Clearing the key cannot silently fall back");
  await fill('[aria-label="Generation provider"]', "lmstudio");
  await click("Save and use provider");
  await wait(`document.querySelector(".global-model-trigger").textContent.includes("LM Studio")`);
  // Search-term editing is persisted independently; it must never trigger scans.
  await fill('[aria-label="Scout search terms"]', "");
  await click("Save scout terms");
  await wait(`document.querySelector("#scout-settings-heading").closest("section").textContent.includes("Enter 1–12")`);
  await fill('[aria-label="Scout search terms"]', "CO2 capture\nbattery\nCO2 capture");
  await evaluate(`window.confirm=()=>false`);
  await click("Dashboard");
  assert.equal(await evaluate(`location.pathname`), "/settings", "Unsaved scout settings protect navigation");
  await evaluate(`window.confirm=()=>true`);
  await click("Save scout terms");
  await wait(`document.querySelector("#scout-settings-heading").closest("section").textContent.includes("Search terms saved")`);
  assert.deepEqual((await get("/api/scout/settings")).search_terms, ["CO2 capture", "battery"]);
  assert.equal((await get("/api/scout/status")).latest, null, "Saving scout terms is not a scan");
  await click("Research & AI"); await click("Publication scout");
  await click("Configure scout search terms");
  await wait(`document.querySelector('[aria-label="Scout search terms"]')?.value==="CO2 capture\\nbattery"`);
  await shot("scout-search-terms");
  await click("Restore default terms"); await click("Save scout terms");
  await wait(`document.querySelector("#scout-settings-heading").closest("section").textContent.includes("Search terms saved")`);
  assert.deepEqual((await get("/api/scout/settings")).search_terms, ["nanobubble", "nano bubbles", "ultrafine bubbles", "ultra fine bubbles"]);
  // Real PDF rendering/selecting/cropping, with synthetic records only.
  await send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 1000, deviceScaleFactor: 1, mobile: false });
  const fixturePdf = (passages) => {
    const objects = ["<< /Type /Catalog /Pages 2 0 R >>",
      `<< /Type /Pages /Kids [${passages.map((_,i)=>`${3+i*2} 0 R`).join(" ")}] /Count ${passages.length} >>`];
    const font = 3 + passages.length * 2;
    for (const [index, passage] of passages.entries()) {
      objects.push(`<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 500] /Resources << /Font << /F1 ${font} 0 R >> >> /Contents ${4+index*2} 0 R >>`);
      const stream = `BT /F1 16 Tf 30 450 Td (${passage}) Tj ET`;
      objects.push(`<< /Length ${Buffer.byteLength(stream)} >>\nstream\n${stream}\nendstream`);
    }
    objects.push("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
    let pdf = "%PDF-1.4\n", offsets = [0];
    for (const [i, obj] of objects.entries()) {
      offsets.push(Buffer.byteLength(pdf));
      pdf += `${i+1} 0 obj\n${obj}\nendobj\n`;
    }
    const start = Buffer.byteLength(pdf);
    pdf += `xref\n0 ${objects.length+1}\n0000000000 65535 f \n${offsets.slice(1).map(o=>`${String(o).padStart(10,"0")} 00000 n \n`).join("")}trailer\n<< /Size ${objects.length+1} /Root 1 0 R >>\nstartxref\n${start}\n%%EOF\n`;
    return pdf;
  };
  await writeFile(`${root}/library/papers/reader.pdf`, fixturePdf(["A selectable fixture passage.", "A second page for saved clips."]));
  const librarySeed = spawnSync("submission_strategy/.venv/bin/python", ["-c", `
import sqlite3, sqlite_vec, sys
from pathlib import Path
root = Path(sys.argv[1])
assert str(root).startswith("/tmp/opencode/desktop-smoke.")
with sqlite3.connect(root / "library/rag/rag.db") as conn:
    conn.enable_load_extension(True); sqlite_vec.load(conn); conn.enable_load_extension(False)
    conn.executescript("""CREATE TABLE papers(paper_id TEXT PRIMARY KEY,title TEXT,authors TEXT,year INTEGER,doi TEXT,journal TEXT,abstract TEXT,source_pdf TEXT,summary TEXT,url TEXT,volume TEXT,issue TEXT,pages TEXT,publisher TEXT);
CREATE TABLE chunks(chunk_id TEXT PRIMARY KEY,paper_id TEXT,section_name TEXT,page_start INTEGER,page_end INTEGER,position INTEGER,text TEXT);
CREATE VIRTUAL TABLE chunks_vec USING vec0(chunk_id TEXT PRIMARY KEY,embedding FLOAT[1024]);
CREATE VIRTUAL TABLE chunks_fts USING fts5(chunk_id UNINDEXED,text,content='chunks',content_rowid='rowid');""")
    conn.execute("INSERT INTO papers(paper_id,title,authors,year,doi,journal,abstract,source_pdf,summary) VALUES(?,?,?,?,?,?,?,?,?)",("reader_fixture","Selectable fixture paper","A. Scientist",2024,"10.1234/fixture","Fixture journal","A synthetic abstract about bulk nanobubbles. " * 6,str(root / "library/papers/reader.pdf"),"Cached fixture summary."))
`, root], { encoding: "utf8" });
  assert.equal(librarySeed.status, 0, librarySeed.stderr);
  await click("Research & AI"); await click("Library");
  await wait(`document.querySelector(".library-title")?.textContent==="Selectable fixture paper"`);
  await click("+ New folder"); await fill('[aria-label="Folder name"]', "Selectable fixture"); await click("Create");
  await wait(`document.querySelector('nav[aria-label="Library folders"]')?.textContent.includes("Selectable fixture")`);
  const reading = (await get("/api/rag/library")).folders.find(f=>f.name==="Selectable fixture");
  await click("Review folders, titles & metadata");
  await wait(`document.querySelector('[aria-label="Metadata review preview"]')?.textContent.includes("Folder suggestions (1)")`);
  await click("Folder suggestions (1)");
  await wait(`document.querySelector('[aria-label="Metadata review preview"] details[open]')?.textContent.includes("reader_fixture")`);
  await click("Title repairs (0)");
  assert.equal((await get("/api/rag/library")).unfiled, 1, "Preview leaves the folder empty");
  await evaluate(`document.querySelector('[aria-label="Select papers on this page"]').click()`);
  await fill('[aria-label="Move selected papers to folder"]', reading.id);
  await click("Move selected");
  await until(()=>get("/api/rag/library").then(r=>r.papers[0].folder_id===reading.id),"bulk move persists");
  await wait(`document.querySelector('[aria-label="Metadata review preview"]')?.textContent.includes("Folder suggestions (0)")`);
  await click("Close review preview");
  await evaluate(`[...document.querySelectorAll('nav[aria-label="Library folders"] button')].find(b=>b.textContent.includes("Selectable fixture")).click()`);
  await wait(`document.querySelector(".library-title")?.textContent==="Selectable fixture paper"`);
  await click("Selectable fixture paper");
  await wait(`document.querySelector(".library-detail")?.textContent.includes("Cached fixture summary.")`);
  await shot("library-organiser-populated");
  await wait(`[...document.querySelectorAll("button")].some(b=>b.textContent==="Regenerate summary"&&!b.disabled)`);
  const callsBeforeSummary = generationRequests.length;
  await evaluate("window.confirm=()=>false");
  await click("Regenerate summary");
  assert.equal(generationRequests.length, callsBeforeSummary);
  await evaluate("window.confirm=()=>true");
  await click("Regenerate summary");
  await wait(`document.querySelector(".library-detail")?.textContent.includes("Generated fixture summary.")`);
  assert.equal(generationRequests.length, callsBeforeSummary + 1);
  assert.ok(generationRequests.at(-1).body.messages[1].content.includes("A synthetic abstract"));
  assert.equal((await get("/api/rag/paper?id=reader_fixture")).summary, "Generated fixture summary.");
  await fill('[aria-label="Paper folder"]', "");
  await wait(`document.querySelector(".library-empty")?.textContent.includes("This folder is empty.")`);
  await evaluate(`window.confirm=()=>true`);
  await click("Delete folder");
  await until(()=>get("/api/rag/library").then(r=>r.folders.length===0&&r.total_all===1),"delete folder preserves paper");
  await click("Read PDF");
  await wait(`location.pathname==="/research/paper/reader_fixture/view" && document.querySelector(".reader-page")?.style.visibility==="visible"`);
  await wait(`document.querySelector(".textLayer")?.textContent.includes("A selectable fixture passage.")`);
  await evaluate(`(() => {const node=document.querySelector(".textLayer span");const r=document.createRange();r.selectNodeContents(node);const s=getSelection();s.removeAllRanges();s.addRange(r);document.dispatchEvent(new Event("selectionchange"));})()`);
  await wait(`[...document.querySelectorAll("button")].some(b=>b.textContent==="Save highlight")`);
  await click("Save highlight"); await fill('[aria-label="Saved item note"]', "Evidence from the selected page.");
  await evaluate(`window.confirm=()=>false`);
  await click("Dashboard");
  assert.equal(await evaluate(`location.pathname`), "/research/paper/reader_fixture/view");
  assert.equal(await evaluate(`document.querySelector('[aria-label="Saved item note"]').value`), "Evidence from the selected page.");
  await evaluate(`window.confirm=()=>true`);
  await click("Save item");
  await wait(`document.body.textContent.includes("Highlight saved") && document.querySelector(".reader-item blockquote")?.textContent==="A selectable fixture passage."`);
  assert.equal((await get("/api/rag/clips?paper_id=reader_fixture"))[0].note, "Evidence from the selected page.");
  await fill('[aria-label="Clip manuscript"]', ms.id);
  await click("Attach"); await wait(`document.body.textContent.includes("Attached to manuscript")`);
  await click("To note"); await wait(`document.body.textContent.includes("Saved to notes")`);
  assert.ok((await get("/api/rag/notes")).some(n=>n.title.startsWith("Highlight from Selectable fixture paper")));
  await evaluate(`document.querySelector('[aria-label="Next PDF page"]').click()`);
  await wait(`document.querySelector(".textLayer")?.textContent.includes("A second page for saved clips.") && document.querySelector(".reader-page")?.style.visibility==="visible"`);
  await click("Clip figure");
  const box = await evaluate(`(() => { const r=document.querySelector(".reader-clip-overlay").getBoundingClientRect(); return {x:r.x+30,y:r.y+40}; })()`);
  await send("Input.dispatchMouseEvent", { type: "mouseMoved", x: box.x, y: box.y });
  await send("Input.dispatchMouseEvent", { type: "mousePressed", x: box.x, y: box.y, button: "left", clickCount: 1 });
  await send("Input.dispatchMouseEvent", { type: "mouseMoved", x: box.x+170, y: box.y+80, button: "left", buttons: 1 });
  await send("Input.dispatchMouseEvent", { type: "mouseReleased", x: box.x+170, y: box.y+80, button: "left", clickCount: 1 });
  await wait(`document.querySelector('.reader-draft img')`);
  await fill('[aria-label="Saved item note"]', "Selected fixture figure."); await click("Save item");
  await wait(`document.body.textContent.includes("Figure saved") && document.querySelector(".reader-item img")?.naturalWidth>0`);
  await shot("paper-reader-saved-items");
  assert.equal((await get("/api/rag/clips?paper_id=reader_fixture")).length, 2);
  await click("To note");
  await wait(`document.body.textContent.includes("Saved to notes")`);
  const figureNote = (await get("/api/rag/notes")).find(n=>n.title.startsWith("Figure from Selectable fixture paper"));
  assert.ok(figureNote);
  await send("Page.navigate", { url: `${base}/research/notes?note=${figureNote.id}` });
  await wait(`document.querySelector('input[aria-label="Note title"]')?.value.startsWith("Figure from Selectable fixture paper")`);
  assert.equal(await evaluate(`document.querySelector('textarea[aria-label="Note content"]').value.includes(${JSON.stringify(token)})`), false, "Never persist the launch token in notes");
  await click("Preview"); await wait(`document.querySelector('.prose img')?.naturalWidth>0`);
  await shot("figure-note-private-image");
  await send("Page.navigate", { url: `${base}/research/chat?session=dashboard-fixture-session` });
  await wait(`[...document.querySelectorAll("a")].some(a=>a.textContent==="Read PDF")`);
  await click("Read PDF");
  await wait(`location.search==="?page=2" && document.querySelector(".textLayer")?.textContent.includes("A second page for saved clips.")`);
  // Search uses only the fixture embedder and newly saved clip chunks.
  await click("Paper search");
  await fill('input[type="search"]', "selectable");
  await click("Search");
  await wait(`[...document.querySelectorAll("a")].some(a=>a.textContent==="Read PDF")`);
  await click("Read PDF");
  await wait(`location.pathname==="/research/paper/reader_fixture/view" && document.querySelector(".reader-page")?.style.visibility==="visible"`);
  // Search the current draft, not a stale tracker value. Linking a paper
  // must leave the draft, the saved claim and attached clips independent.
  const linksPath = "/api/rag/links/" + ms.id;
  const attachedPath = "/api/rag/clips?manuscript_id=" + ms.id;
  const attached = await get(attachedPath);
  assert.deepEqual(attached.map(c => c.type).sort(), ["figure", "highlight"]);
  const editorPath = "/manuscripts/" + ms.id + "/edit";
  await send("Page.navigate", { url: base + editorPath });
  await wait(`document.querySelector('[name="principal_claim"]')?.value === "Isolated test claim."`);
  await fill('[name="principal_claim"]', "Unsaved selectable claim");
  await click("Search from claim");
  await wait(`document.querySelector('[aria-label="Find papers"] article select')`);
  assert.ok(JSON.stringify(embeddingRequests.at(-1).input).includes("Unsaved selectable claim"));
  assert.equal(await evaluate(`document.querySelectorAll('[aria-label="Find papers"] article').length`), 1);
  await fill('[aria-label="Find papers"] article select', "supports");
  await click("Link paper");
  await wait(`document.querySelector('[aria-label="Linked papers"] article')?.textContent.includes("supports")`);
  await click("Add note");
  await fill('[aria-label="Linked papers"] textarea', "See Figure 1.");
  await wait(`document.querySelector('form .settings-button')?.disabled`);
  await click("Save note");
  await wait(`document.querySelector('[aria-label="Linked papers"] article')?.textContent.includes("See Figure 1.")`);
  assert.equal((await get(linksPath)).total, 1);
  assert.equal((await get("/api/rag/links/" + quickId)).total, 0);
  assert.equal((await get("/api/manuscripts/" + ms.id)).principal_claim, "Isolated test claim.");
  assert.equal(await evaluate(`document.querySelector('[name="principal_claim"]').value`), "Unsaved selectable claim");
  await shot("manuscript-linked-evidence");
  await evaluate("window.confirm=()=>false");
  await click("Read passage");
  assert.equal(await evaluate("location.pathname"), editorPath);
  await fill('[name="principal_claim"]', "Isolated test claim.");
  await click("Read passage");
  await wait(`location.pathname==="/research/paper/reader_fixture/view" && document.querySelector(".textLayer")`);
  await send("Page.navigate", { url: base + "/manuscripts" });
  await wait(`document.querySelector('a[href="/lab?ms=${ms.id}"]')`);
  await evaluate(`document.querySelector('a[href="/lab?ms=${ms.id}"]').click()`);
  await wait(`document.querySelector('[aria-label="Linked papers"] article')?.textContent.includes("See Figure 1.")`);
  await click("Find related papers");
  await wait(`document.querySelector('[aria-label="Find papers"] article select')`);
  assert.ok(JSON.stringify(embeddingRequests.at(-1).input).includes("Dashboard fixture manuscript Isolated test claim."));
  const embedsBeforeLocal = embeddingRequests.length;
  await evaluate(`document.querySelector('[aria-label="Find papers"] input[type=checkbox]').click()`);
  await fill('input[aria-label="Search indexed papers"]', "10.1234/fixture");
  await click("Search");
  await wait(`document.querySelector('[aria-label="Find papers"] article select')`);
  assert.equal(embeddingRequests.length, embedsBeforeLocal, "metadata search must stay local");
  await fill('[aria-label="Find papers"] article select', "supports");
  await wait(`document.querySelector('[aria-label="Find papers"] article button')?.disabled`);
  await shot("manuscript-evidence");
  await send("Emulation.setDeviceMetricsOverride", { width: 390, height: 844, deviceScaleFactor: 1, mobile: false });
  await wait(`document.querySelector('#app-content > div').scrollWidth <= innerWidth`);
  await shot("manuscript-evidence-mobile");
  await evaluate("window.confirm=()=>false");
  await click("Remove link");
  assert.equal((await get(linksPath)).total, 1);
  await evaluate("window.confirm=()=>true");
  await click("Remove link");
  await wait(`document.body.textContent.includes("No papers linked yet.")`);
  assert.equal((await get(linksPath)).total, 0);
  assert.deepEqual(await get(attachedPath), attached);
  await click("Link paper");
  await wait(`document.querySelector('[aria-label="Linked papers"] article')?.textContent.includes("supports")`);
  await send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 1000, deviceScaleFactor: 1, mobile: false });
  // Direct link and reload retain page, text layer, highlights and image.
  await send("Page.navigate", { url: `${base}/research/paper/reader_fixture/view?page=2` });
  await wait(`document.querySelector(".textLayer")?.textContent.includes("A second page for saved clips.") && document.querySelector(".reader-item img")?.naturalWidth>0`);
  await click("Review in split view");
  await wait(`location.pathname==="/review" && document.querySelectorAll(".review-pane-viewer").length===2 && document.querySelectorAll('.review-rendered-page[style*="visible"]').length>=2`);
  assert.equal(await evaluate(`document.querySelector('[aria-label="L pane page"]').value`), "1");
  await fill('[aria-label="R pane page"]', "2");
  await wait(`document.querySelector('[aria-label="R pane page"]').value==="2"`);
  assert.equal(await evaluate(`document.querySelector('[aria-label="L pane page"]').value`), "1", "Review panes have independent pages");
  await click("Match L");
  await wait(`document.querySelector('[aria-label="R pane page"]').value==="1"`);
  await click("Rectangle");
  const annotation = await evaluate(`(() => {const r=document.querySelector('[aria-label="L draw annotation page 1"]').getBoundingClientRect();return {x:r.x+30,y:r.y+40};})()`);
  await send("Input.dispatchMouseEvent", { type: "mouseMoved", x: annotation.x, y: annotation.y });
  await send("Input.dispatchMouseEvent", { type: "mousePressed", x: annotation.x, y: annotation.y, button: "left", clickCount: 1 });
  await send("Input.dispatchMouseEvent", { type: "mouseMoved", x: annotation.x+100, y: annotation.y+50, button: "left", buttons: 1 });
  await send("Input.dispatchMouseEvent", { type: "mouseReleased", x: annotation.x+100, y: annotation.y+50, button: "left", clickCount: 1 });
  await wait(`document.querySelector(".review-mark-card textarea")`);
  await fill(".review-mark-card textarea", "Figure caption: A review figure.");
  await wait(`document.querySelector(".review-figure-preview")?.width>0`);
  await until(() => get("/api/rag/review/paper/reader_fixture").then(r=>r.marks.length===1&&r.marks[0].note==="Figure caption: A review figure."), "review annotation autosave");
  await click("Select text");
  await evaluate(`document.querySelector('[aria-label="R pane page"]').focus()`);
  await fill('[aria-label="R pane page"]', "2");
  await click("Notebook");
  await click("+ Add note to current page (2)");
  await fill('[aria-label="Review note kind"]', "Major concern");
  await fill('[aria-label="Review note text"]', "Check the second-page figure trend.");
  await click("Save note");
  await until(() => get("/api/rag/review/paper/reader_fixture").then(r=>r.notes.length===1&&r.notes[0].page===2), "page-linked review note");
  await click("↶ Undo");
  await until(() => get("/api/rag/review/paper/reader_fixture").then(r=>r.notes.length===0), "undo persisted review note");
  await click("↷ Redo");
  await until(() => get("/api/rag/review/paper/reader_fixture").then(r=>r.notes.length===1), "redo persisted review note");
  await shot("paper-split-review");
  // A second writer must not be silently replaced by a stale browser snapshot.
  const authoritative = await get("/api/rag/review/paper/reader_fixture");
  const externalSave = await fetch(`${base}/api/rag/review/paper/reader_fixture/snapshot`, { method: "PUT",
    headers: { Authorization: `Bearer ${token}`, "Content-Type": "application/json" },
    body: JSON.stringify({ base_revision: authoritative.revision, marks: authoritative.marks,
      notes: [...authoritative.notes, { id: "external-review-note", page: 1, text: "Another window's note." }] }) });
  assert.equal(externalSave.status, 200);
  await click("Marks");
  await fill(".review-mark-card textarea", "A conflicting local change, kept for recovery.");
  await wait(`document.body.textContent.includes("This review changed in another window")`);
  assert.equal((await get("/api/rag/review/paper/reader_fixture")).notes.length, 2);
  await evaluate(`window.confirm=()=>false`);
  await click("Dashboard");
  assert.equal(await evaluate(`location.pathname`), "/review");
  assert.equal(await evaluate(`document.querySelector(".review-mark-card textarea").value`), "A conflicting local change, kept for recovery.");
  await shot("paper-review-save-conflict");
  await evaluate(`window.confirm=()=>true`);
  await click("Reload saved review");
  await wait(`document.querySelector(".review-mark-card textarea")?.value==="Figure caption: A review figure." && !document.body.textContent.includes("This review changed in another window")`);
  await click("Notebook");
  await wait(`document.body.textContent.includes("Another window's note.")`);
  await send("Page.reload");
  await wait(`document.querySelectorAll('.review-rendered-page[style*="visible"]').length>=2 && document.body.textContent.includes("Another window's note.")`);
  await click("Metadata"); await click("Edit paper metadata");
  await fill('[aria-label="Paper metadata journal"]', "Corrected fixture journal");
  await fill('[aria-label="Paper metadata year"]', "2025");
  await evaluate(`window.confirm=()=>false`);
  await click("Dashboard");
  assert.equal(await evaluate(`location.pathname`), "/review", "Unsaved metadata protects navigation");
  await evaluate(`window.confirm=()=>true`);
  const beforeMetadataEmbeddings = embeddingRequests.length;
  await click("Save paper metadata");
  await wait(`document.querySelector(".paper-metadata-editor").textContent.includes("Metadata saved")`);
  assert.equal(embeddingRequests.length, beforeMetadataEmbeddings, "Bibliographic edits do not require re-embedding");
  assert.equal((await get("/api/rag/paper?id=reader_fixture")).journal, "Corrected fixture journal");
  await fill('[aria-label="Paper metadata title"]', "Corrected fixture paper");
  assert.equal(await evaluate(`[...document.querySelectorAll("button")].find(e=>e.textContent==="Save paper metadata").disabled`), true);
  await evaluate(`document.querySelector('[aria-label="Confirm title embedding refresh"]').click()`);
  await click("Save paper metadata");
  await wait(`document.querySelector(".paper-metadata-editor").textContent.includes("Metadata saved") && document.querySelector("h1").textContent==="Corrected fixture paper"`);
  assert.ok(embeddingRequests.length > beforeMetadataEmbeddings);
  assert.ok(embeddingRequests.at(-1).input.every(text=>text.startsWith("[Corrected fixture paper — ")));
  assert.equal((await get("/api/rag/paper?id=reader_fixture")).paper_id, "reader_fixture");
  await shot("paper-review-metadata-correction");
  await send("Page.navigate", { url: base + "/research/upload" });
  await wait(`document.body.textContent.includes("1 of 1 summaries ready") && [...document.querySelectorAll("button")].some(b=>b.textContent==="Rebuild search index"&&!b.disabled)`);
  const beforeRebuild = embeddingRequests.length;
  await evaluate("window.confirm=()=>false");
  await click("Rebuild search index");
  assert.equal(embeddingRequests.length, beforeRebuild);
  await evaluate("window.confirm=()=>true");
  await click("Rebuild search index");
  await wait(`document.body.textContent.includes("Rebuilt vector and full-text search for 2 passages.")`);
  assert.ok(embeddingRequests.length > beforeRebuild);
  assert.equal((await get("/api/rag/clips?paper_id=reader_fixture")).length, 2);
  await evaluate(`[...document.querySelectorAll("button")].find(b=>b.textContent==="Rebuild search index").scrollIntoView({block:"end"})`);
  await shot("library-maintenance");
  await send("Page.navigate", { url: `${base}/research/graph` });
  await wait(`Array.from(document.querySelectorAll("button")).some(b=>b.textContent==="Refresh map"&&!b.disabled)`);
  await click("Refresh map");
  await wait(`document.body.textContent.includes("Map updated: 1 papers")`);
  await fill('[aria-label="Minimum papers per topic"]', "1");
  const topic = 'svg g[role="button"][aria-label="Bulk nanobubbles"]';
  await wait(`document.querySelector('${topic}')`);
  await evaluate(`document.querySelector('${topic}').dispatchEvent(new KeyboardEvent("keydown",{key:"Enter",bubbles:true}))`);
  await wait(`document.querySelector("a[href*='/research/paper/reader_fixture/view?page=1']")`);
  await shot("map-topic-inspection");
  await evaluate(`(() => {
    window.exports = {};
    const create = URL.createObjectURL.bind(URL);
    const blobs = new Map();
    URL.createObjectURL = blob => { const url=create(blob); blobs.set(url,blob); return url; };
    const click = HTMLAnchorElement.prototype.click;
    HTMLAnchorElement.prototype.click = async function() {
      if (!this.download) return click.call(this);
      window.exports[this.download] = await blobs.get(this.href).text();
    };
  })()`);
  await click("Export JSON");
  await wait(`window.exports["research-evidence.json"]`);
  assert.equal(await evaluate(`JSON.parse(window.exports["research-evidence.json"]).papers[0].paper_id`), "reader_fixture");
  await fill('[aria-label="From year"]', "2026");
  await wait(`document.body.textContent.includes("No papers in this view")`);
  await click("Export JSON");
  await wait(`JSON.parse(window.exports["research-evidence.json"]).papers.length===0`);
  await click("CSV");
  await wait(`window.exports["research-evidence.csv"]?.startsWith("paper_id,citation_key,title,source,relation,target,")`);
  await fill('[aria-label="From year"]', "2025");
  await wait(`document.querySelector("a[href*='/research/paper/reader_fixture/view?page=1']")`);
  const scopeUrl = await evaluate(`document.querySelector('a[href*="graph_node="]').href`);
  assert.equal(new URL(scopeUrl).searchParams.get("graph_year_from"), "2025");
  await evaluate(`document.querySelector("a[href*='/research/paper/reader_fixture/view?page=1']").click()`);
  await wait(`location.pathname==="/research/paper/reader_fixture/view" && document.querySelector(".reader-page")?.style.visibility==="visible"`);
  const beforeScoped = generationRequests.length;
  await send("Page.navigate", { url: scopeUrl });
  await wait(`document.body.textContent.includes("Graph scope: 1 library paper.") && document.querySelector('[aria-label="Agent"]').value==="evidence"`);
  assert.equal(await evaluate(`document.querySelector('[aria-label="Include web search"]').disabled && !document.querySelector('[aria-label="Include web search"]').checked`), true);
  assert.equal(generationRequests.length, beforeScoped, "Opening a graph link must not bill a model request");
  assert.ok(await evaluate(`document.querySelector("textarea").value.includes("Bulk nanobubbles")`));
  await evaluate(`(() => {
    const original=window.fetch;
    window.fetch=(path,init)=>{if(path==="/api/rag/query")window.scoped=JSON.parse(init.body);return original(path,init);};
  })()`);
  await click("Send");
  await wait(`document.body.textContent.includes("Cloud fixture Δ answer.") && ![...document.querySelectorAll("button")].some(b=>b.textContent==="Stop")`);
  const scoped = await evaluate("window.scoped");
  assert.deepEqual(scoped.selected_paper_ids, ["reader_fixture"]);
  assert.ok(scoped.library_only && !scoped.web_search && scoped.agent==="evidence");
  assert.equal(generationRequests.length, beforeScoped + 1);
  await shot("map-scoped-chat");
  const emptyScope = new URL(scopeUrl);
  emptyScope.searchParams.set("graph_year_from","2026");
  await send("Page.navigate", { url: emptyScope.href });
  await wait(`document.body.textContent.includes("No papers match this graph scope")`);
  assert.equal(await evaluate(`[...document.querySelectorAll("button")].find(b=>b.textContent==="Send").disabled`), true);
  assert.equal(await evaluate(`document.querySelector('[aria-label="Attach documents"]')===null`), true);
  await click("Clear scope");
  await evaluate(`(() => {
    const input = document.querySelector('[aria-label="Attach documents"]');
    const data = new DataTransfer();
    data.items.add(new File(["Only in the composer"], "draft.txt", {type:"text/plain"}));
    input.files = data.files;
    input.dispatchEvent(new Event("change",{bubbles:true}));
  })()`);
  await wait(`document.body.textContent.includes("Only in the composer")`);
  await evaluate(`document.querySelector("details summary").click()`);
  await click("Remove draft.txt");
  assert.equal(await evaluate(`document.querySelector('[aria-label="Include web search"]').checked`), false);
  const missingEvidence = await fetch(`${base}/api/rag/query`, { method: "POST", headers: { Authorization: `Bearer ${token}`, "Content-Type": "application/json" },
    body: JSON.stringify({ query: "Bulk nanobubbles", library_only: true, selected_paper_ids: ["deleted_paper"], web_search: false }) });
  assert.equal(missingEvidence.status, 409);
  assert.equal(generationRequests.length, beforeScoped + 1, "Missing scope must not trigger ungrounded inference");
  const writing = await post("/api/rag/projects", { title: "Writing audit" });
  const sections = `/api/rag/projects/${writing.id}/files`;
  await post(sections, {title: "Introduction", content: "First text."});
  await post(sections, {title: "Methods", content: "Other section."});
  await send("Page.navigate", { url: `${base}/write/${writing.id}` });
  const editor = 'document.querySelector(".manuscript-editor .CodeMirror")?.CodeMirror';
  const replaceDraft = async text => {
    await evaluate(`(() => {
      const cm = ${editor};
      cm.focus();
      cm.execCommand("selectAll");
      cm.replaceSelection(${JSON.stringify(text)}, "end", "+input");
    })()`);
  };
  await wait(`${editor}?.getValue()==="First text." && !${editor}.getOption("readOnly")`);
  // Delay the first acknowledgement while the author types another paragraph.
  await evaluate(`(() => {
    const original = window.fetch;
    window.fetch = async (path, options) => {
      const result = await original(path, options);
      if (options?.method==="PUT" && String(path).endsWith("/files/introduction")) {
        window.fetch = original;
        await new Promise(resolve=>window.releaseSave=resolve);
      }
      return result;
    };
    window.confirm=()=>false;
  })()`);
  await replaceDraft("Earlier draft.");
  await click("Save");
  await wait(`typeof window.releaseSave==="function"`);
  await replaceDraft("Newer draft with @reader_fixture.");
  await click("Dashboard");
  assert.equal(await evaluate(`location.pathname`), `/write/${writing.id}`);
  assert.equal(await evaluate(`document.querySelector('[aria-label="Export manuscript"]').disabled`), true);
  await evaluate(`window.releaseSave()`);
  await until(() => get(`${sections}/introduction`).then(v=>v.content==="Newer draft with @reader_fixture."), "autosave newer typing");
  await wait(`${editor}.getValue()==="Newer draft with @reader_fixture." && document.body.textContent.includes("Citations (1)")`);
  assert.equal((await get(`${sections}/methods`)).content, "Other section.");
  const externalSection = await fetch(`${base}${sections}/introduction`, { method: "PUT",
    headers: { Authorization: `Bearer ${token}`, "Content-Type": "application/json" },
    body: JSON.stringify({ content: "Saved by another editor." }) });
  assert.equal(externalSection.status, 200);
  await replaceDraft("Preserve my local draft.");
  await wait(`document.body.textContent.includes("Autosave paused")`);
  await evaluate(`[...document.querySelectorAll("button")].find(b=>b.textContent.startsWith("Methods")).click()`);
  assert.equal(await evaluate(`${editor}.getValue()`), "Preserve my local draft.");
  assert.equal((await get(`${sections}/introduction`)).content, "Saved by another editor.");
  await shot("writing-conflict");
  await evaluate(`window.confirm=()=>true`);
  await click("Reload saved section");
  await wait(`${editor}.getValue()==="Saved by another editor." && !${editor}.getOption("readOnly")`);
  await replaceDraft("Evidence @");
  await wait(`document.querySelector(".CodeMirror-hint-active")?.textContent.includes("reader_fixture")`);
  await send("Input.dispatchKeyEvent", { type:"rawKeyDown", key:"Enter", code:"Enter", windowsVirtualKeyCode:13 });
  await send("Input.dispatchKeyEvent", { type:"keyUp", key:"Enter", code:"Enter", windowsVirtualKeyCode:13 });
  await until(() => get(`${sections}/introduction`).then(v => v.content==="Evidence @reader_fixture"), "inline citation completion");
  await wait(`document.querySelector('.manuscript-preview a')?.textContent==='[1]' && document.querySelector('#ref-1')`);
  await shot("writing-inline-reference");
  await click("Move down");
  await until(() => get(`/api/rag/projects/${writing.id}`).then(v => v.files[0].slug === "methods"), "move section");
  await wait(`![...document.querySelectorAll("button")].find(b=>b.textContent==="Create manuscript").disabled`);
  await click("Create manuscript");
  await wait(`document.querySelector('a[href^="/recommend?ms="]')`);
  await wait(`[...document.querySelectorAll("button")].some(b=>b.textContent.trim()==="Update manuscript")`);
  const linkedId = (await get(`/api/rag/projects/${writing.id}`)).jfr_manuscript_id;
  assert.ok(linkedId);
  await click("Update manuscript");
  await wait(`document.body.textContent.includes("Linked manuscript updated.")`);
  assert.equal((await get(`/api/rag/projects/${writing.id}`)).jfr_manuscript_id, linkedId);
  await click("Published papers");
  await wait(`location.pathname==="/publications" && document.body.textContent.includes("No published papers yet")`);
  await click("Journals");
  await wait(`location.pathname==="/journals" && document.body.textContent.includes("Dashboard fixture journal")`);
  await send("Page.navigate", { url: `${base}/review?paper_id=reader_fixture` });
  await wait(`document.querySelector("h1")?.textContent==="Corrected fixture paper"`);
  await send("Page.reload");
  await wait(`document.querySelector("h1")?.textContent==="Corrected fixture paper" && document.querySelectorAll('.review-rendered-page[style*="visible"]').length>=2`);
  await send("Emulation.setDeviceMetricsOverride", { width: 390, height: 844, deviceScaleFactor: 1, mobile: false });
  assert.equal(await evaluate(`document.documentElement.scrollWidth<=innerWidth`), true);
  await shot("paper-review-mobile");
  await send("Page.navigate", { url: `${base}/research/paper/reader_fixture/view?page=2` });
  await wait(`document.querySelector(".textLayer")?.textContent.includes("A second page for saved clips.") && document.querySelector(".reader-item img")?.naturalWidth>0`);
  await send("Emulation.setDeviceMetricsOverride", { width: 390, height: 844, deviceScaleFactor: 1, mobile: false });
  assert.equal(await evaluate(`document.documentElement.scrollWidth<=innerWidth`), true);
  await shot("paper-reader-mobile");
  await click("Back to library");
  await wait(`document.querySelector(".library-title")`);
  assert.equal(await evaluate(`document.documentElement.scrollWidth<=innerWidth`), true);
  await shot("library-organiser-mobile");
  await fill('[aria-label="Search library"]', "NoSuchFixtureTitle");
  await wait(`document.querySelector(".library-empty")?.textContent==="No papers match your search."`);
  await shot("library-organiser-no-matches");
  await send("Page.navigate", { url: `${base}/research/paper/missing_fixture/view` });
  await wait(`document.body.textContent.includes("Failed to load PDF:") && [...document.querySelectorAll("button")].some(b=>b.textContent==="Retry PDF")`);
  await shot("paper-reader-missing-pdf");
  assert.ok(modelRequests.some(path=>path==="/v1/embeddings"),"Saved clips index through the local fake embedder only");
  await send("Page.navigate", { url: `${base}/plan?view=list&kind=experiment` });
  await wait(`document.querySelector('nav[aria-label="Lab navigation"] a[aria-current="page"]')?.textContent==="Experiments"`);
  await send("Emulation.setDeviceMetricsOverride", { width: 390, height: 844, deviceScaleFactor: 1, mobile: false });
  assert.equal(await evaluate(`document.documentElement.scrollWidth<=innerWidth`), true);
  await shot("mobile-top-navigation");
  await wait(`document.querySelector(".bench-tools-toggle")`);
  assert.equal(await evaluate(`document.querySelector(".bench-sidebar").getBoundingClientRect().width`), 0);
  await evaluate(`document.querySelector(".bench-tools-toggle").click()`);
  await wait(`document.querySelector('.bench-sidebar[role="dialog"]')`);
  assert.equal(await evaluate(`document.querySelector("#app-content").inert && document.querySelector(".bench-header").inert`), true);
  assert.equal(await evaluate(`(() => {const r=document.querySelector(".bench-sidebar").getBoundingClientRect();return r.left===0&&r.width<innerWidth;})()`), true);
  await shot("mobile-left-tools-open");
  await evaluate(`document.querySelector(".bench-navigation a:last-child").focus()`);
  await send("Input.dispatchKeyEvent", { type: "keyDown", key: "Tab", code: "Tab" });
  assert.equal(await evaluate(`document.activeElement===document.querySelector(".bench-tools-close")`), true);
  await send("Input.dispatchKeyEvent", { type: "keyDown", key: "Tab", code: "Tab", modifiers: 8 });
  assert.equal(await evaluate(`document.activeElement===document.querySelector(".bench-navigation a:last-child")`), true);
  await send("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", code: "Escape" });
  await wait(`!document.querySelector('.bench-sidebar[role="dialog"]') && document.activeElement===document.querySelector(".bench-tools-toggle")`);
  await evaluate(`document.querySelector(".bench-tools-toggle").click()`);
  await click("Tasks");
  await wait(`location.search.includes("kind=task") && !document.querySelector('.bench-sidebar[role="dialog"]') && !document.querySelector("#app-content").inert`);
  await send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 1000, deviceScaleFactor: 1, mobile: false });
  await checkSidebar("Lab");
  await click("Research & AI");
  await checkSidebar("Research & AI");
  await wait(`document.querySelector('[data-space-overview="research"]')?.textContent.includes("Recent conversations")`);
  await shot("research-top-categories-left-tools");
  await evaluate(`document.querySelector('a[href="/research/chat?agent=matrix"]').click()`);
  await wait(`document.querySelector('select[aria-label="Agent"]')?.value==="matrix"`);
  await click("Writing & Publishing");
  await click("Writing style");
  await wait(`document.body.textContent.includes("Add your first sample")`);
  await click("Add your first sample");
  await wait(`document.querySelector("main form textarea")`);
  await fill("main form input","Style fixture");
  await fill("main form textarea","Thus, the sample was stable. Thus, the sample stayed clear.");
  await click("Save sample");
  await wait(`document.body.textContent.includes("Moves in this sample") && document.body.textContent.includes("Inference")`);
  await shot("writing-style-sample");
  await click("Hide");
  await wait(`document.body.textContent.includes("Restore hidden (1)")`);
  assert.equal((await get("/api/rag/style/Style_fixture")).content,"Thus, the sample was stable. Thus, the sample stayed clear.");
  await click("Restore hidden (1)");
  await wait(`document.body.textContent.includes("Hidden sentences restored.")`);
  await click("Phrase bank (2 yours)");
  await wait(`document.querySelector('input[aria-label="Search phrases"]')`);
  await fill('input[aria-label="Search phrases"]',"Inference");
  await wait(`document.querySelector("article")?.textContent.includes("Style_fixture")`);
  await shot("writing-style-bank");
  await click("Style Writer ↗");
  await wait(`document.querySelector('select[aria-label="Agent"]')?.value==="writing"`);
  await click("Review writing samples");
  await wait(`document.querySelector("details pre")?.textContent.includes("Thus, the sample was stable.")`);
  assert.equal(await evaluate(`[...document.querySelectorAll("label")].find(e=>e.textContent.includes("Include these excerpts")).querySelector("input").checked`),false);
  await click("Manage samples");
  await wait(`document.querySelector('aside button.settings-choice strong') && document.querySelector('main aside button[aria-pressed="false"]')`);
  await evaluate(`document.querySelector('main aside button[aria-pressed="false"]').click()`);
  await wait(`document.body.textContent.includes("Delete sample")`);
  await evaluate("window.confirm=()=>true");
  await click("Delete sample");
  await wait(`document.body.textContent.includes("No samples yet")`);
  assert.deepEqual(await get("/api/rag/style"),[]);
  // A late stage should scroll into view on entry without widening the page.
  const revision = await post("/api/submissions", { manuscript_id: quickId, journal_id: journal.id,
    initial_state: "resubmitted", occurred_on: "2025-05-02" });
  await send("Emulation.setDeviceMetricsOverride", { width: 390, height: 844, deviceScaleFactor: 1, mobile: false });
  await send("Page.navigate", { url: base + "/submissions/" + revision.id });
  await wait(`(() => {
    const rail = document.querySelector('[aria-label="Publication path"]');
    const stage = rail?.querySelector('[aria-current="step"]');
    if (!stage?.textContent.includes("Revision submitted")) return false;
    const view = rail.getBoundingClientRect(), current = stage.getBoundingClientRect();
    return rail.scrollLeft > 0 && current.left >= view.left && current.right <= view.right && view.right <= innerWidth;
  })()`);
  await shot("revision-submitted-mobile");
  await evaluate(`document.querySelector('a[href="#timeline"]').focus()`);
  await paletteKey("Enter");
  await wait(`document.activeElement?.id === "timeline" && location.hash === "#timeline"`);
  assert.deepEqual(errors, []);
  assert.deepEqual(externalRequests, [], "Fonts, PDF.js worker and resources must be local");
  assert.ok(!log.includes("browser-fixture-key"), "Provider credentials must not appear in engine logs");
  let forbidden = false; try { await access(`${root}/forbidden`); forbidden = true; } catch {}
  assert.equal(forbidden, false, "legacy path overrides must be ignored");
  console.log(`PASS: map refresh, scoped exports, reader and evidence Chat handoffs, manuscript autosave during typing, notes and writing conflicts/recovery, publishing links, split review independent continuous panes/annotations/figure preview/page notes/autosave/undo-redo/conflict recovery/reload, metadata correction/title-vector refresh, retrieval inference probe, cloud settings/consent/chat, scout terms, library/reader/saved items, mobile navigation, plus dashboard/import/planner/notes/appearance/settings flows. Artifacts: ${root}`);
} catch (error) {
  try {
    await shot("failure");
    await writeFile(`${root}/failure.txt`, await evaluate(`document.body.innerText`));
  } catch {}
  console.error(`Failed browser artifacts: ${root}`);
  throw error;
} finally {
  ws?.close(); chrome?.kill("SIGTERM"); engine.kill("SIGTERM");
  modelServer.close();
  await mkdir(root, { recursive: true });
  await writeFile(`${root}/engine.log`, log);
}
