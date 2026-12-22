const {test} = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const vm = require("node:vm");
const path = require("node:path");

const source = fs.readFileSync(path.join(__dirname, "../submission_strategy/jfr/web/static/jcr-import.js"), "utf8");
function load(overrides = {}) {
  const ctx = vm.createContext(overrides);
  vm.runInContext(source.replaceAll("export ", ""), ctx);
  return ctx;
}
const j = {id:"abc", name:"Journal, A", metadata_json:"{}", impact_factor:3.2,
  issn_print:"1111-2222", issn_electronic:"3333444x"};
const csv = '\uFEFF"Journal Citation Reports"\r\n"Journal name","ISSN","eISSN","2024 JIF","5 Year JIF"\r\n' +
  '"Journal, A",1111-2222,3333-444X,0.0,5.5\r\n"Second category",1111-2222,3333-444X,0,5.5\r\n';
const file = {text: async () => csv};

test("annual JIF only, normalized ISSNs, deduplicated categories and valid zero", () => {
  const {jcrChanges} = load();
  const {year, changes} = jcrChanges(csv, [j, {...j, metadata_json:'{"active":false}'},
    {...j, metadata_json:'{"jcr_year":2025}'}, {...j, issn_print:null, issn_electronic:null}]);
  assert.equal(year, 2024);
  assert.equal(changes.length, 1);
  assert.equal(changes[0].value, 0);
  assert.equal(jcrChanges(csv + "Conflicting,1111-2222,,2.4,8", [j]).changes.length, 0);
  assert.equal(jcrChanges(csv.replaceAll(",0.0,",",N/A,").replaceAll(",0,",",<0.1,"), [j]).changes.length, 0);
  assert.throws(() => jcrChanges(csv.replace("2024 JIF", "2024 JCI"), [j]), /year-labeled/);
});

test("confirmation precedes writes, using desktop authentication and revision protection", async () => {
  const requests = [];
  let confirm = false;
  const {importJcr} = load({
    window:{confirm: msg => {assert.match(msg, /Journal, A.*3\.2 → 0/); return confirm;}},
    fetch: async (url, options) => {
      requests.push({url, options});
      return {ok:true, json:async () => url === "/api/journals" ? [j] : {...j, revision:"live"}};
    },
  });
  assert.match(await importJcr(file,"token"), /canceled/);
  assert.equal(requests.length, 1);
  confirm = true;
  assert.match(await importJcr(file,"token"), /Updated 1 of 1/);
  assert.ok(requests.every(r => r.options.headers.Authorization === "Bearer token"));
  const write = requests.at(-1);
  assert.equal(write.url,"/api/journals/abc/edit");
  assert.equal(write.options.method,"PATCH");
  assert.deepEqual(JSON.parse(write.options.body), {base_revision:"live", jcr_year:2024, impact_factor:0});
});

test("concurrent manual edits after preview are preserved", async () => {
  let writes = 0;
  const {importJcr} = load({
    window:{confirm: () => true},
    fetch: async (url, options) => {
      if (options.method === "PATCH") writes++;
      return {ok:true, json:async () => url === "/api/journals" ? [j] : {...j, impact_factor:9}};
    },
  });
  assert.match(await importJcr(file), /Updated 0 of 1/);
  assert.equal(writes, 0);
});
