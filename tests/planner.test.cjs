const {test} = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const page = fs.readFileSync(path.join(__dirname, '../submission_strategy/jfr/web/templates/planner.html'), 'utf8');
const script = page.split('<script>')[1].split('</script>')[0]
  .replace('{{ manuscripts | tojson }}', JSON.stringify([{id:'m',title:'<Draft>'}]))
  .replace('{{ experiment_statuses | tojson }}', JSON.stringify(['planned','done']));

async function boot(open) {
  const calls = [], elements = {};
  const location = new URL('http://fixture/plan?view=list');
  location.searchParams.set('open',open);
  const get = id => elements[id] ??= {
    classList:new Set(), style:{}, querySelectorAll:()=>[], addEventListener(){},
    setAttribute(k,v){this[k]=v;},
  };
  get('pl-body').classList.toggle=()=>{};
  let synced;
  const context = vm.createContext({ innerWidth: 1200, labui:{plural:(n,word)=>`${n} ${word}`},
    URL, URLSearchParams, location, history:{replaceState(_state,_title,url){synced=url;}},
    document:{body:{appendChild(){}}, getElementById:get, querySelectorAll:()=>[], addEventListener(){}},
    window:{}, fetch:async url => {
      calls.push(url);
      const data = {
        '/api/plan/items':{items:[{kind:'experiment',id:'x',status:'planned',title:'Trial',manuscript_title:'<Draft>'}]},
        '/api/tasks/t%3A1%26a':{title:'Due task',status:'todo',priority:'normal'},
        '/api/experiments/x':{name:'Trial',manuscript_id:'m',status:'planned'},
        '/api/tasks?experiment_id=x':[],
      }[url];
      return {ok:!!data,json:async()=>data};
    },
  });
  await vm.runInContext(script,context);
  return {get,calls,synced};
}

test('WebUI Planner opens a saved experiment with its selected manuscript and linked tasks',async()=>{
  const {get,calls,synced}=await boot('experiment:x');
  assert.deepEqual(calls,['/api/plan/items','/api/experiments/x','/api/tasks?experiment_id=x']);
  assert.equal(synced.searchParams.get('open'),'experiment:x');
  assert.equal(get('pl-drawer')['aria-hidden'],'false');
  assert.equal(get('dw-title').value,'Trial');
  assert.match(get('dw-body').innerHTML,/value="m" selected>&lt;Draft&gt;/);
  assert.match(get('pl-main').innerHTML,/Manuscript · &lt;Draft&gt;/);
});

test('WebUI Planner opens encoded task IDs and ignores malformed links',async()=>{
  const {get,calls,synced}=await boot('task:t:1&a');
  assert.deepEqual(calls,['/api/plan/items','/api/tasks/t%3A1%26a']);
  assert.equal(get('dw-title').value,'Due task');
  assert.equal(synced.searchParams.get('open'),'task:t:1&a');
  for (const link of ['unknown:t','experiment:','task:  ','task']) {
    const bad=await boot(link);
    assert.deepEqual(bad.calls,['/api/plan/items']);
    assert.equal(bad.synced.searchParams.get('open'),null);
    assert.equal(bad.get('pl-drawer').classList.has('open'),false);
  }
});
