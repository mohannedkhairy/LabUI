// Dependency-free Chromium DevTools smoke test. Launch a dedicated headless
// Chromium with --remote-debugging-port=44994, then run:
// ENGINE_URL=http://127.0.0.1:44993 node tests-parity/ui-smoke.mjs
// The fixture needs at least one equipment item and one active submission.
import { mkdir, writeFile } from "node:fs/promises";
import assert from "node:assert/strict";

const base = process.env.ENGINE_URL ?? "http://127.0.0.1:44993";
const cdp = process.env.CDP_URL ?? "http://127.0.0.1:44994";
const out = process.env.UI_SMOKE_OUT ?? "/tmp/opencode/labui-ui-smoke";
await mkdir(out, { recursive: true });
const target = await (await fetch(`${cdp}/json/new?about:blank`, { method: "PUT" })).json();
const ws = new WebSocket(target.webSocketDebuggerUrl);
await new Promise((resolve, reject) => { ws.onopen = resolve; ws.onerror = reject; });
let nextId = 0;
const pending = new Map();
const errors = [];
ws.onmessage = ({ data }) => {
  const msg = JSON.parse(data);
  if (msg.id) {
    const p = pending.get(msg.id);
    pending.delete(msg.id);
    if (msg.error) p?.reject(new Error(JSON.stringify(msg.error)));
    else p?.resolve(msg.result);
  } else if (msg.method === "Runtime.exceptionThrown") {
    errors.push(msg.params.exceptionDetails.exception?.description ?? msg.params.exceptionDetails.text);
  }
};
function send(method, params = {}) {
  const id = ++nextId;
  return new Promise((resolve, reject) => { pending.set(id, { resolve, reject }); ws.send(JSON.stringify({ id, method, params })); });
}
async function evaluate(expression) {
  const r = await send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
  if (r.exceptionDetails) throw new Error(JSON.stringify(r.exceptionDetails));
  return r.result.value;
}
async function wait(expression) {
  await evaluate(`new Promise((resolve,reject) => {
    const until=performance.now()+15000;
    function tick() {
      if (document.body && (${expression})) resolve(true);
      else if(performance.now()>until) reject(new Error("UI condition timed out: "+${JSON.stringify(expression)}));
      else requestAnimationFrame(tick);
    } tick();
  })`);
}
async function click(label) {
  const ok = await evaluate(`(() => {
     const b=[...document.querySelectorAll("button,a")].find(b=>b.textContent.trim()===${JSON.stringify(label)});
    if(!b||b.matches(":disabled"))return false;
    b.click();return true;
  })()`);
  assert.equal(ok, true, `enabled button "${label}"`);
}
async function shot(name) {
  const { data } = await send("Page.captureScreenshot", { format: "png" });
  await writeFile(`${out}/${name}.png`, Buffer.from(data, "base64"));
}
try {
  await send("Runtime.enable"); await send("Page.enable");
  await send("Emulation.setDeviceMetricsOverride", { width: 1440, height: 1000, deviceScaleFactor: 1, mobile: false });
  if (process.env.ENGINE_TOKEN) {
    await send("Page.addScriptToEvaluateOnNewDocument", { source: `window.__LABUI__={token:${JSON.stringify(process.env.ENGINE_TOKEN)}};` });
  }
  await send("Page.navigate", { url: base });
  await wait(`document.body.textContent.includes("Engine ready")`);
  await click("Lab");
  await wait(`document.body.textContent.includes("Lab planner")`);
   await click("Equipment inventory");
  await wait(`document.querySelector("h1") && document.body.textContent.includes("Equipment inventory") && document.body.textContent.includes("Read-only mode")`);
  assert.equal(await evaluate(`[...document.querySelectorAll("button")].find(b=>b.textContent.trim()==="Add equipment").matches(":disabled")`), true);
  await wait(`[...document.querySelectorAll("button")].some(b=>b.querySelector("h2"))`);
  await shot("equipment-list");
  await evaluate(`[...document.querySelectorAll("button")].find(b=>b.querySelector("h2")).click()`);
  await wait(`document.body.textContent.includes("About this equipment")`);
  assert.equal(await evaluate(`[...document.querySelectorAll("button")].find(b=>b.textContent.trim()==="Edit equipment").matches(":disabled")`), true);
  await shot("equipment-detail");
   await click("Writing & Publishing");
   await click("Submissions");
  await wait(`[...document.querySelectorAll("button")].some(b=>b.textContent.includes("updated "))`);
  await evaluate(`[...document.querySelectorAll("button")].find(b=>b.textContent.includes("updated ")).click()`);
  await wait(`document.body.textContent.includes("Reviewer comments")`);
  assert.equal(await evaluate(`[...document.querySelectorAll("button")].find(b=>b.textContent.trim()==="Save timeline dates").matches(":disabled")`), true);
  assert.equal(await evaluate(`[...document.querySelectorAll("button")].find(b=>b.textContent.trim()==="Add comment").matches(":disabled")`), true);
  await shot("submission-detail");
  await click("Research & AI");
   await click("Publication scout");
  await wait(`document.body.textContent.includes("Current publication week") && document.body.textContent.includes("Only exact publication days")`);
  assert.equal(await evaluate(`[...document.querySelectorAll("button")].find(b=>b.textContent.trim()==="Scan now"||b.textContent.trim()==="Scanning…").matches(":disabled")`), true);
  await shot("scout");
  await click("Lab");
   await click("Lab display ↗");
  await wait(`document.body.textContent.includes("From the evidence")`);
  await shot("display");
  await click("Exit display");
  await click("Settings");
  await wait(`document.body.textContent.includes("not server-mode browsers")`);
  await send("Page.navigate", { url: `${base}/display` });
  await wait(`document.body.textContent.includes("From the evidence")`);
  assert.equal(await evaluate(`!!document.querySelector("aside")`), false);
  await shot("display-direct-route");
  assert.deepEqual(errors, []);
  console.log("UI smoke passed: equipment, submission, scout, display, settings; read-only controls; no runtime errors.");
} finally {
  ws.close();
  await fetch(`${cdp}/json/close/${target.id}`);
}
