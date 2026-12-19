const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const template = name => fs.readFileSync(path.join(__dirname, "../submission_strategy/jfr/web/templates", name), "utf8");

function element() {
  return {
    style: {}, children: [],
    append(...items) { this.children.push(...items); },
    appendChild(child) { this.children.push(child); },
    replaceChildren() { this.children = []; },
    setAttribute(key, value) { this[key] = value; },
  };
}

function picker() {
  const base = template("base.html");
  const provider = element(), label = element(), dot = element(), list = element();
  dot.classList = { remove() {}, add(value) { dot.state = value; } };
  const nodes = { "generator-status": element(), "active-model-label": element() };
  const context = {
    document: {
      getElementById: id => nodes[id],
      querySelector: () => null,
      querySelectorAll: selector => selector === "[data-gen-label]" ? [label] : [provider],
      createElement: element,
    },
    LS: { get: () => null, set() {} },
    CustomEvent: class {}, window: { dispatchEvent() {} },
    fetch: async () => ({ ok: true, json: async () => context.data }),
  };
  vm.runInNewContext(base.slice(base.indexOf("  function setGeneratorProvider"), base.indexOf("  // ── Command palette")), context);
  nodes["dot-generator"] = dot;
  nodes["model-list"] = list;
  return { context, provider, label, dot, list };
}

test("status prefers the current provider fields and keeps placeholder text out of chat", async () => {
  const {context, provider, label, dot} = picker();
  context.data = { generator_provider: "LM Studio", generator_configured: true, gen_model_name: "model-a", ollama: false };
  await context.refreshStatus();
  assert.equal(dot.state, "ok");
  assert.equal(provider.textContent, "LM Studio");
  assert.equal(label.textContent, "LM Studio · model-a");
  assert.equal(context.getActiveModel(), "model-a");
  context.data = { generator_provider: "Ollama", generator_configured: false, gen_model_name: "(no model installed)", ollama: true, gen_model: true };
  await context.refreshStatus();
  assert.equal(dot.state, "err");
  assert.equal(context.getActiveModel(), "");
  assert.equal(label.textContent, "Ollama · Auto-selected");
  context.data = { generator_provider: "Ollama", gen_model_name: "legacy", ollama: true, gen_model: true };
  await context.refreshStatus();
  assert.equal(dot.state, "ok");
  assert.equal(context.getActiveModel(), "legacy");
});

test("picker uses provider names on failure and treats model names as plain text", async () => {
  const {context, provider, list} = picker();
  context.data = { provider_label: "Ollama", error: "offline" };
  await context.refreshModelDropdown();
  assert.match(list.children[0].textContent, /connection to Ollama/);
  context.data = { provider_label: "LM Studio", models: [{ name: "O'Brien <sample>" }] };
  await context.refreshModelDropdown();
  assert.equal(provider.textContent, "LM Studio");
  assert.equal(list.children[0].children[1].textContent, "O'Brien <sample>");
  list.children[0].onclick();
  assert.equal(context.getActiveModel(), "O'Brien <sample>");
});

test("writing project action follows the linked manuscript without changing the API path", () => {
  const writing = template("writing_workspace.html");
  const label = element(), badge = element();
  const context = { document: { getElementById: id => id === "push-jfr-label" ? label : badge } };
  vm.runInNewContext(writing.slice(writing.indexOf("function setJfrBadge"), writing.indexOf("function renderFilesPane")), context);
  context.setJfrBadge(null);
  assert.equal(label.textContent, "Create manuscript");
  context.setJfrBadge("ms-1");
  assert.equal(label.textContent, "Update manuscript");
  assert.equal(badge.textContent, "ms-1");
  assert.match(writing, /\/push-jfr/);
  assert.doesNotMatch(writing + template("writing_projects.html"), /\bJFR\b/);
});
