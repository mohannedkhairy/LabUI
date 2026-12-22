const {test} = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const path = require('node:path');
const read = file => fs.readFileSync(path.join(__dirname, '../submission_strategy/jfr/web', file), 'utf8');
const tick = () => new Promise(resolve => setImmediate(resolve));
const event = () => ({preventDefault() {this.defaultPrevented = true;}});
const response = (data, status=200) => ({ok:status < 400, status, json:async () => data});

class Element {
  constructor(tag) { this.tag=tag; this.children=[]; this.value=''; this.listeners={}; }
  append(...nodes) { this.children.push(...nodes); }
  add(option) { this.append(option); }
  setAttribute(key, value) { this[key]=value; }
  addEventListener(key, action) { this.listeners[key]=action; }
  removeEventListener(key, action) { assert.equal(this.listeners[key],action); delete this.listeners[key]; }
  showModal() { this.open=true; }
  close() { this.open=false; }
  remove() { this.removed=true; }
  focus() { this.focused=true; }
  all() { return [this,...this.children.flatMap(node => node.all())]; }
  find(label) { return this.all().find(e => [e.textContent,e.name,e.tag].includes(label)); }
}

async function fixture(token) {
  const body = new Element('body');
  const window = new Element('window');
  window.confirm=()=>false;
  const entry={id:'test & 1', name:'<Title>', publisher:'ACS', publisher_family:'acs',
    inactive:true, issn_print:'1234-5678', issn_electronic:null, impact_factor:3.2,
    access_model:'hybrid', abstract_format:'flat', revision:'r1'};
  const requests=[];
  const context = vm.createContext({
    document:{body,createElement:tag => new Element(tag)}, window,
    Option:class extends Element { constructor(text,value) { super('option'); this.textContent=text; this.value=value; } },
    fetch:async (url,options) => {
      requests.push({url,...options});
      if (options.method === 'GET') return response({...entry});
      const {base_revision,...patch}=JSON.parse(options.body);
      if (base_revision !== entry.revision) return response({detail:'Changed in another window.'},409);
      return response({...entry,...patch,revision:'r2'});
    },
  });
  vm.runInContext(read('static/journal-editor.js').replace('export function', 'function'),context);
  const result = context.editJournal(entry.id,token);
  await tick();
  const dialog=body.find('dialog');
  const form=dialog.find('form');
  const change=(key,value) => {form.find(key).value=value; form.oninput();};
  return {entry, window, context, requests, dialog, form, change, result};
}

test('desktop journal editor submits only changed details with the current revision', async () => {
  const {entry,window,requests,dialog,form,change,result}=await fixture('test-token');
  assert.ok(form.find(entry.id+' · Inactive'));
  assert.equal(form.find('name').value, '<Title>');
  assert.equal(form.find('Save changes').disabled,true);
  change('name',' New title ');
  change('impact_factor','0');
  change('issn_electronic','9876543x');
  change('issn_print','');
  assert.equal(form.find('Save changes').disabled,false);
  await form.onsubmit(event());
  assert.equal((await result).name,'New title');
  assert.ok(dialog.removed);
  assert.deepEqual(window.listeners,{});
  assert.equal(requests.length,2);
  assert.equal(requests[1].method,'PATCH');
  for (const r of requests) {
    assert.equal(r.url,'/api/journals/test%20%26%201/edit');
    assert.equal(r.headers.Authorization,'Bearer test-token');
    assert.equal(r.cache,'no-store');
  }
  assert.deepEqual(JSON.parse(requests[1].body),{base_revision:'r1',name:'New title',
    impact_factor:0,issn_electronic:'9876543x',issn_print:null});
});

test('stale WebUI draft survives failed save, Escape, navigation and declined reload', async () => {
  const {entry,window,requests,dialog,form,change,result}=await fixture();
  assert.equal(requests[0].headers.Authorization,undefined);
  entry.revision='other';
  entry.name='Concurrent edit';
  change('name','Unsaved edit');
  await form.onsubmit(event());
  assert.ok(form.find('Changed in another window.'));
  assert.equal(form.find('Reload latest').hidden,false);
  dialog.oncancel(event());
  for (const name of ['labui:before-navigate','beforeunload']) {
    const e=event();
    window.listeners[name](e);
    assert.ok(e.defaultPrevented);
  }
  await form.find('Reload latest').onclick();
  assert.ok(dialog.open);
  assert.equal(form.find('name').value,'Unsaved edit');
  assert.equal(requests.length,2);
  window.confirm=()=>true;
  await form.find('Reload latest').onclick();
  assert.equal(form.find('name').value,'Concurrent edit');
  assert.equal(form.find('Save changes').disabled,true);
  change('impact_factor','');
  await form.onsubmit(event());
  assert.equal((await result).impact_factor,null);
  assert.deepEqual(JSON.parse(requests.at(-1).body),{base_revision:'other',impact_factor:null});
});

test('cancel and repeat submit are blocked while a save is pending, failure keeps draft', async () => {
  const {context,window,dialog,form,change,result}=await fixture();
  change('publisher','Society');
  let complete, calls=0;
  context.fetch=()=>new Promise(resolve => {calls++; complete=resolve;});
  const pending=form.onsubmit(event());
  await form.onsubmit(event());
  assert.equal(calls,1);
  assert.equal(form.find('fieldset').disabled,true);
  window.confirm=()=>true;
  dialog.oncancel(event());
  assert.ok(dialog.open);
  complete(response({detail:'Writes disabled.'},409));
  await pending;
  assert.equal(form.find('publisher').value,'Society');
  assert.ok(form.find('Writes disabled.'));
  form.find('Cancel').onclick();
  assert.equal(await result,null);
  assert.deepEqual(window.listeners,{});
});

test('trash displays literal names, retains conflicts and restores the encoded journal ID', async () => {
  const panel=new Element('details'), items=new Element('div');
  const requests=[], alerts=[];
  let reloads=0;
  const source=read('templates/_trash.html').split('<script>')[1].split('</script>')[0]
    .replace('{{ trash_url|tojson }}','"/api/trash/journals"');
  vm.runInNewContext(source,{
    document:{getElementById:id => id==='trash'?panel:items,createElement:tag => new Element(tag)},
    alert:message => alerts.push(message), location:{reload:()=>reloads++},
    fetch:async (url,options) => {
      requests.push([url,options.method]);
      if (requests.length===1) return response([{id:'old & 1',name:'<Journal>',article_count:5}]);
      if (requests.length===2) return response({detail:'Article already exists.'},409);
      return response({ok:true});
    },
  });
  panel.open=true;
  panel.listeners.toggle();
  await tick();
  assert.ok(items.find('<Journal> (old & 1) · Articles 5'));
  const restore=items.find('Restore');
  await restore.onclick();
  assert.equal(restore.disabled,false);
  assert.deepEqual(alerts,['Article already exists.']);
  assert.equal(reloads,0);
  await restore.onclick();
  assert.deepEqual(requests[2],['/api/trash/journals/old%20%26%201/restore','POST']);
  assert.equal(reloads,1);
});

test('WebUI targets one corpus and refreshes table rows without replacing drafts', async () => {
  const page=read('templates/journals.html');
  const script=page.split('<script>')[1].split('</script>')[0].replace('{{ corpus_status | tojson }}','{}');
  const module=page.split('<script type="module">')[1].split('</script>')[0].replace(/import .*?;/g,'');
  const requests=[], fields={}, refresh=new Element('button'), next=new Element('button');
  const rows={querySelectorAll:s=>s==='[data-refresh]'?[refresh]:[next]};
  const get=id=>fields[id] ??= Object.assign(new Element(id),{style:{},classList:{add(){},remove(){}}});
  get('refresh-issues').querySelector = get;
  get('ul').replaceChildren = (...nodes) => {get('ul').children = nodes;};
  const table=get('journal-table');
  let updates=0, poll;
  const context=vm.createContext({
    document:{
      createElement:tag=>new Element(tag), getElementById:get, activeElement:{dataset:{}}, querySelectorAll:s=>s==='[data-refresh]'?[refresh]:[],
      querySelector:s=>{assert.equal(s,'#journal-table tbody');return {replaceWith:r=>{assert.equal(r,rows);updates++;}};},
    },
    DOMParser:class {parseFromString(){return {querySelector:()=>rows};}},
    setInterval:fn=>{poll=fn;return 1;},clearInterval:()=>{poll=null;},
    fetch:async(url,init)=>{
      requests.push([url,init?.method]);
      if(url==='/journals') return {ok:true,text:async()=>'<table></table>'};
      return url.includes('/run?')?response({status:{running:true}}):response({
        running:false, errors:[{journal:'J & K',phase:'JCR',message:'IF unchanged'}]});
    },
    editJournal:async id=>id==='save'?{id}:null,
  });
  vm.runInContext(script,context);
  vm.runInContext(module,context);
  get('m-name').value='Pending manual entry';
  await context.refreshCorpus('J & K');
  assert.equal(refresh.disabled,true);
  assert.deepEqual(requests[0],['/api/corpus/refresh/run?journal_id=J%20%26%20K','POST']);
  await poll();
  await tick();
  assert.equal(poll,null);
  assert.equal(get('refresh-issues').hidden,false);
  assert.equal(get('ul').children[0].textContent,'J & K · JCR · IF unchanged');
  assert.equal(refresh.disabled,false);
  assert.equal(updates,1);
  const click=id=>table.listeners.click({target:{closest:()=>({dataset:{editJournal:id}})}});
  await click('cancel');
  assert.equal(updates,1);
  await click('save');
  assert.equal(updates,2);
  assert.equal(get('m-name').value,'Pending manual entry');
});
