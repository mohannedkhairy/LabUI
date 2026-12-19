const {test} = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const path = require('node:path');
const web = path.join(__dirname, '../submission_strategy/jfr/web');
const moduleCode = fs.readFileSync(path.join(web, 'static/project-assistant.js'), 'utf8');
const tick = () => new Promise(resolve => setImmediate(resolve));

class Element {
  constructor(tag) { this.tag=tag; this.children=[]; this.value=''; this.textContent=''; }
  append(...nodes) { this.children.push(...nodes); }
  add(option) { this.append(option); }
  setAttribute(name,value) { this[name]=value; }
  replaceChildren() { this.children=[]; }
  showModal() { this.open=true; }
  close() { this.open=false; }
  remove() { this.removed=true; }
  all() { return [this,...this.children.flatMap(n=>n.all())]; }
  find(text) { return this.all().find(e=>e.textContent===text || e['aria-label']===text); }
}

function fixture() {
  const body = new Element('body');
  const requests=[];
  const data = {key:'writing:A', title:'<draft>', profile:{objectives:'',hypothesis:'',findings:'',questions:'',papers:[]},
    version:0, revision:'r0', section:'', sections:[{title:'Results',slug:'results'}], papers:[{id:'p',title:'paper'}],
    groups:{brief:'',manuscript:'My claim',draft:'<img src=x>',experiments:'Observed',discussion:'Prior answer'}};
  const context = {
    window:{ addEventListener(){}, removeEventListener(){}, confirm:()=>false },
    document:{ body, createElement:tag=>new Element(tag), createTextNode:t=>Object.assign(new Element('text'),{textContent:t}) },
    Option:class extends Element { constructor(title,value){ super('option'); this.textContent=title; this.value=value; } },
    fetch:async (url,options)=>{
      requests.push({url,options});
      let payload;
      if (options.method==='PUT') {
        const edit=JSON.parse(options.body);
        data.profile=edit.profile;
        data.groups.brief=edit.profile.objectives;
        data.revision='r1';
        payload={version:1};
      } else if(url.includes('/preview')) {
        data.section = new URL(url,'http://fixture').searchParams.get('section');
        payload=structuredClone(data);
      } else payload=[{key:data.key,title:data.title}];
      return {ok:true,json:async()=>payload};
    },
  };
  vm.createContext(context);
  vm.runInContext(moduleCode.replace('export function openProject','function openProject'),context);
  return {body,requests,data,open:context.openProject};
}

test('shared project review locks the selection and sends only checked groups after approval',async()=>{
  const {body,requests,open}=fixture();
  const result=open({token:'desktop',current:{key:'writing:A'},locked:true,question:'Compare',model:'Local'});
  await tick();
  assert.equal(body.find('Research project').disabled,true);
  assert.ok(body.find('<img src=x>'));
  assert.ok(!body.all().some(e=>e.tag==='img'));
  const scope=body.find('Draft section');
  scope.value='results'; scope.onchange();
  await tick();
  const experiments = body.all().find(e=>e.tag==='label' && e.find('Experiments and results')).children[0];
  experiments.checked=false;
  experiments.onchange();
  body.find('Send question').onclick();
  const choice=await result;
  assert.equal(choice.section,'results');
  assert.ok(choice.parts.includes('draft') && !choice.parts.includes('experiments'));
  assert.ok(choice.parts.includes('discussion'));
  assert.ok(requests.every(r=>r.options.headers.Authorization==='Bearer desktop' && !r.url.endsWith('/query')));
});

test('unsaved edits block project use and persisted fields refresh the revision',async()=>{
  const {body,requests,open}=fixture();
  const result=open({current:{key:'writing:A'},locked:false});
  await tick();
  const objective=body.all().find(e=>e.tag==='textarea');
  objective.value='Compare results'; objective.oninput();
  assert.equal(body.find('Use project').disabled,true);
  body.find('Cancel').onclick();
  assert.equal(body.children[0].open,true);
  await body.find('Save brief').onclick();
  const edit=JSON.parse(requests.find(r=>r.options.method==='PUT').options.body);
  assert.equal(edit.profile.objectives,'Compare results');
  assert.equal(edit.version,0);
  assert.equal(body.find('Use project').disabled,false);
  body.find('Use project').onclick();
  assert.equal((await result).revision,'r1');
});

test('cancel never authorizes a request and the web chat script parses',async()=>{
  const {body,open}=fixture();
  const choice=open({current:{key:'writing:A'},question:'Check this',locked:true});
  await tick(); body.find('Cancel').onclick();
  assert.equal(await choice,null);
  const page=fs.readFileSync(path.join(web,'templates/research_chat.html'),'utf8');
  new vm.Script(page.split('<script>').at(-1).split('</script>')[0]);
});

test('both clients keep explicit source choices and open previews through save and review', async () => {
  for (const token of [undefined, 'desktop']) {
    const {body, requests, data, open} = fixture();
    data.groups.discussion = '';
    const setup = open({token, current:{key:data.key}, locked:false});
    await tick();
    const dialog = body.children[0];
    const checkbox = (root, label) => root.all().find(n=>n.tag==='label' && n.find(label)).children[0];
    const experimentPreview = root => root.all().find(n=>n.tag==='details' && n.find('Observed'));
    checkbox(dialog,'Search project papers (1)').checked = false;
    experimentPreview(dialog).open = true;
    const suggested = dialog.find('Suggested question');
    suggested.value = suggested.children[1].value;
    const objective = dialog.all().find(n=>n.tag==='textarea');
    objective.value = 'Test retention';
    objective.oninput();
    await dialog.find('Save brief').onclick();
    assert.equal(checkbox(dialog,'Research brief').checked, true);
    assert.equal(checkbox(dialog,'Search project papers (1)').checked, false);
    assert.equal(experimentPreview(dialog).open, true);
    dialog.find('Use project').onclick();
    const current = await setup;
    assert.equal(current.starter, suggested.value);
    assert.deepEqual([...current.parts], ['brief','manuscript','draft','experiments']);
    data.groups.discussion = 'New discussion';
    const review = open({token, current, locked:true, question:current.starter, model:'Example model'});
    await tick();
    const confirmation = body.children[1];
    assert.equal(experimentPreview(confirmation).open, true);
    assert.equal(checkbox(confirmation,'Recent project discussions').checked, false);
    assert.equal(checkbox(confirmation,'Search project papers (1)').checked, false);
    confirmation.find('Send question').onclick();
    assert.deepEqual([...(await review).parts], [...current.parts]);
    assert.ok(requests.every(r=>r.url.startsWith('/api/rag/project-context')));
  }
});

test('WebUI refuses truncated or empty answers and accepts a complete stream', async () => {
  const page = fs.readFileSync(path.join(web, 'templates/research_chat.html'), 'utf8');
  const source = page.slice(page.indexOf('async function streamSSE('), page.indexOf('function addMessage('));
  let stream;
  const context = {TextDecoder, fetch:async()=>new Response(stream)};
  vm.runInNewContext(source, context);
  const replies = [];
  const run = () => context.streamSSE('/fixture', {}, {token:()=>{}, done:data=>replies.push(data.answer)});
  stream = 'event: token\ndata: {"text":"partial"}\n\n';
  await assert.rejects(run, /incomplete/);
  stream = 'event: done\ndata: {"answer":""}\n\n';
  await assert.rejects(run, /usable answer/);
  stream = 'event: done\r\ndata: {"answer":"Completed"}\r\n\r\n';
  await run();
  assert.deepEqual(replies, ['Completed']);
});
