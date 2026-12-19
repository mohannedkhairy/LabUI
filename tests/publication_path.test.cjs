const {test} = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const template = file => fs.readFileSync(path.join(__dirname, "../submission_strategy/jfr/web/templates", file), "utf8");
const script = template("submission_detail.html").split("{% block scripts %}<script>")[1].split("</script>")[0];

function render(width, current) {
  const stage = {getBoundingClientRect: () => ({left:610, width:80})};
  const rail = {
    clientWidth:width, scrollWidth:980, scrollLeft:25, getBoundingClientRect:() => ({left:10}),
    querySelector:s => current && s === '[data-status="current"]' ? stage : null,
  };
  const editor = {open:false, querySelector:s => s === "summary" && {focus() { editor.focused = true; }}};
  const link = {addEventListener(name, fn) { this[name] = fn; }};
  const location = {hash:""};
  const history = {pushState(_state, _title, hash) { location.hash = hash; link.pushes = (link.pushes || 0) + 1; }};
  const timeline = {scrollIntoView() { editor.scrolled = true; }};
  const elements = {timeline, "publication-path-scroll":rail, "path-edit-dates":link};
  vm.runInNewContext(script, {location, history, document:{
    getElementById:id => elements[id],
    querySelector:s => s === "#timeline .pub-date-editor" ? editor : null,
  }});
  return {rail, editor, link};
}

test("the path centers the current stage only in a narrow viewport", () => {
  assert.equal(render(320, true).rail.scrollLeft, 505);
  assert.equal(render(1024, true).rail.scrollLeft, 25);
  assert.equal(render(320, false).rail.scrollLeft, 25);
});

test("the caption opens and focuses the timeline date editor, including on repeated clicks", () => {
  assert.match(template("_publication_path.html"), /id="path-edit-dates" href="#timeline"/);
  const {editor, link} = render(320, true);
  assert.equal(editor.open, false);
  link.click({ctrlKey:true});
  assert.equal(editor.open, false);
  let prevented = 0;
  const event = {preventDefault() { prevented++; }};
  link.click(event);
  assert.equal(editor.open, true);
  assert.equal(editor.focused, true);
  assert.equal(editor.scrolled, true);
  editor.focused = false;
  link.click(event);
  assert.equal(prevented, 2);
  assert.equal(link.pushes, 1);
  assert.equal(editor.focused, true);
  assert.equal(editor.open, true);
});
