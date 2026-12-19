const {test} = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

test("WebUI corresponding author suggestions follow byline order and preserve punctuation", () => {
  const html = fs.readFileSync(path.join(__dirname, "../submission_strategy/jfr/web/templates/_manuscript_details.html"), "utf8");
  const authors = {value:"Li, Mei\n\n Zoë ", addEventListener(name, fn) { this[name] = fn; }};
  const names = { replaceChildren(...items) { this.items = items; }};
  vm.runInNewContext(html.match(/<script>([\s\S]*?)<\/script>/)[1], {
    document:{querySelector:() => authors, getElementById:() => names},
    Option:class {constructor(label,value) { this.label=label; this.value=value; }},
  });
  assert.deepEqual(names.items.map(o => o.value), ["Li, Mei","Zoë"]);
  authors.value = "Zoë\nO'Neil & <Team>";
  authors.input();
  assert.deepEqual(names.items.map(o => o.label), ["Zoë","O'Neil & <Team>"]);
});
