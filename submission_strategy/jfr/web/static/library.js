const el=id=>document.getElementById(id);
const escapeLibrary=s=>String(s??'').replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
let libraryState={folder:'',page:1,q:'',data:null,selected:new Set(),paper:null},loadVersion=0;
async function libraryRequest(path,options){const r=await fetch('/api/rag/library'+path,options);if(!r.ok){let msg='Request failed ('+r.status+')';try{msg=(await r.json()).detail||msg;}catch(_){}throw Error(msg);}if (options?.method && !el('reviewPreviewPanel').hidden) loadReviewPreview();
return r.json();}
function reportLibrary(e){el('libraryError').textContent=e.message;}
async function loadLibrary(){const version=++loadVersion;el('libraryError').textContent='';try{const data=await libraryRequest('?'+new URLSearchParams({folder:libraryState.folder,page:libraryState.page,q:libraryState.q}));if(version!==loadVersion)return;libraryState.data=data;libraryState.selected.clear();el('selectAll').checked=false;el('bulkMove').disabled=true;
 const choices=[{id:'',name:'All papers',count:data.total_all},{id:'unfiled',name:'Unfiled',count:data.unfiled},...data.folders];
 el('folderList').innerHTML=choices.map(f=>`<button class="library-folder ${f.id===libraryState.folder?'active':''}" data-folder="${escapeLibrary(f.id)}"><span>${escapeLibrary(f.name)}</span><span class="library-count">${f.count}</span></button>`).join('');
 el('folderTitle').textContent=choices.find(f=>f.id===libraryState.folder)?.name||'Folder';el('paperCount').textContent='('+data.total+')';el('deleteFolder').hidden=!data.folders.some(f=>f.id===libraryState.folder);
 el('bulkFolder').innerHTML='<option value="">Move selected…</option><option value="unfiled">Unfiled</option>'+data.folders.map(f=>`<option value="${escapeLibrary(f.id)}">${escapeLibrary(f.name)}</option>`).join('');
 el('paperRows').innerHTML=data.papers.map(p=>`<tr data-paper="${escapeLibrary(p.paper_id)}" class="${libraryState.paper?.paper_id===p.paper_id?'selected':''}"><td><input type="checkbox" data-check="${escapeLibrary(p.paper_id)}" aria-label="Select ${escapeLibrary(p.title||p.paper_id)}"></td><td><button class="library-title" data-open="${escapeLibrary(p.paper_id)}">${escapeLibrary(p.title||p.paper_id)}</button><div class="library-secondary">${escapeLibrary(p.authors||'Author not available')}</div><div class="library-secondary">${escapeLibrary(p.journal||'')}${p.note_count?' · '+p.note_count+' review notes':''}</div></td><td>${escapeLibrary(p.year||'—')}</td></tr>`).join('');
 el('listEmpty').hidden=!!data.papers.length;el('listEmpty').textContent=libraryState.q?'No papers match your search.':data.total_all?'This folder is empty. Select papers in All papers and move them here.':'Your library is empty. Add PDFs using Add papers; they appear here once indexed.';
 el('pageInfo').textContent=data.total?((data.page-1)*data.page_size+1)+'–'+Math.min(data.page*data.page_size,data.total)+' of '+data.total:'0 papers';el('previous').disabled=data.page===1;el('next').disabled=data.page*data.page_size>=data.total;
 if(libraryState.paper){const updated=data.papers.find(p=>p.paper_id===libraryState.paper.paper_id);if(updated)libraryState.paper=updated;showReference();}
 }catch(e){if(version===loadVersion)reportLibrary(e);}}
function showReference(){const p=libraryState.paper;if(!p)return;const pid=encodeURIComponent(p.paper_id);el('referenceDetails').innerHTML=`<h2>${escapeLibrary(p.title||p.paper_id)}</h2><p>${escapeLibrary(p.authors||'Author not available')}</p><div class="library-secondary">${escapeLibrary(p.journal||'')} ${escapeLibrary(p.year||'')}</div><div style="display:flex;gap:8px;flex-wrap:wrap;margin-top:18px">${p.has_pdf?`<a class="library-action" href="/research/paper/${pid}/view">Read PDF</a><a class="library-action" href="/review?paper_id=${pid}">Review paper</a>`:'<span class="library-secondary">No PDF linked</span>'}</div>${p.doi?`<label>DOI</label><a class="library-secondary" href="https://doi.org/${encodeURIComponent(p.doi)}" target="_blank" rel="noopener noreferrer">${escapeLibrary(p.doi)}</a>`:''}<label>Folder</label><select id="referenceFolder" class="library-field" aria-label="Paper folder"><option value="">Unfiled</option>${libraryState.data.folders.map(f=>`<option value="${escapeLibrary(f.id)}" ${p.folder_id===f.id?'selected':''}>${escapeLibrary(f.name)}</option>`).join('')}</select><label>Summary</label><div id="referenceSummary"><p>Loading summary…</p></div><label>Abstract</label><p>${escapeLibrary(p.abstract||'No abstract available for this paper.')}</p>`;el('referenceFolder').onchange=async e=>{try{await movePapers([p.paper_id],e.target.value);libraryState.paper.folder_id=e.target.value||null;await loadLibrary();}catch(err){reportLibrary(err);showReference();}};loadReferenceSummary(p.paper_id);}
function movePapers(paper_ids,folder_id){return libraryRequest('/membership',{method:'PUT',headers:{'Content-Type':'application/json'},body:JSON.stringify({paper_ids,folder_id:folder_id||null})});}
el('folderList').onclick=e=>{const b=e.target.closest('[data-folder]');if(!b)return;libraryState.folder=b.dataset.folder;libraryState.page=1;loadLibrary();};
el('paperRows').onclick=e=>{const b=e.target.closest('[data-open]');if(!b)return;libraryState.paper=libraryState.data.papers.find(p=>p.paper_id===b.dataset.open);document.querySelectorAll('[data-paper]').forEach(r=>r.classList.toggle('selected',r.dataset.paper===b.dataset.open));showReference();};
el('paperRows').onchange=e=>{const id=e.target.dataset.check;if(!id)return;e.target.checked?libraryState.selected.add(id):libraryState.selected.delete(id);el('bulkMove').disabled=!libraryState.selected.size;el('selectAll').checked=libraryState.selected.size===libraryState.data.papers.length;};
el('selectAll').onchange=e=>{libraryState.selected=new Set(e.target.checked?libraryState.data.papers.map(p=>p.paper_id):[]);document.querySelectorAll('[data-check]').forEach(c=>c.checked=e.target.checked);el('bulkMove').disabled=!libraryState.selected.size;};
el('bulkMove').onclick=async()=>{const folder=el('bulkFolder').value;if(!folder){reportLibrary(Error('Choose a destination folder.'));return;}try{await movePapers([...libraryState.selected],folder==='unfiled'?null:folder);await loadLibrary();}catch(e){reportLibrary(e);}};
el('newFolder').onclick=()=>{el('folderForm').hidden=false;el('folderName').focus();};el('cancelFolder').onclick=()=>el('folderForm').hidden=true;
el('folderForm').onsubmit=async e=>{e.preventDefault();try{await libraryRequest('/folders',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({name:el('folderName').value})});el('folderName').value='';el('folderForm').hidden=true;await loadLibrary();}catch(err){reportLibrary(err);}};
el('deleteFolder').onclick=async()=>{if(!confirm('Delete this folder? Papers will remain in your library as Unfiled.'))return;try{await libraryRequest('/folders/'+encodeURIComponent(libraryState.folder),{method:'DELETE'});libraryState.folder='';libraryState.page=1;await loadLibrary();}catch(e){reportLibrary(e);}};
let searchTimer;el('librarySearch').oninput=e=>{libraryState.q=e.target.value;libraryState.page=1;clearTimeout(searchTimer);searchTimer=setTimeout(loadLibrary,250);};el('previous').onclick=()=>{libraryState.page--;loadLibrary();};el('next').onclick=()=>{libraryState.page++;loadLibrary();};loadLibrary();

async function loadReferenceSummary(paperId, generate=false) {
 const target=el('referenceSummary');if(!target)return;
 target.textContent=generate?'Generating summary…':'Loading summary…';
 try {
  const path=generate?'/paper/summarize':'/paper';
  const response=await fetch('/api/rag'+path+'?id='+encodeURIComponent(paperId),generate?{method:'POST'}:undefined);
  const data=await response.json();
  if(!response.ok)throw Error(data.detail||'Summary request failed');
  if(libraryState.paper?.paper_id!==paperId||el('referenceSummary')!==target)return;
  target.replaceChildren();
  const text=document.createElement('p');text.textContent=data.summary||'No summary generated yet.';target.appendChild(text);
  if(!data.summary){const button=document.createElement('button');button.className='library-action';button.textContent='Generate summary';button.onclick=()=>loadReferenceSummary(paperId,true);target.appendChild(button);}
 }catch(error){if(libraryState.paper?.paper_id===paperId&&el('referenceSummary')===target){target.textContent=error.message;const retry=document.createElement('button');retry.className='library-action';retry.textContent='Retry summary';retry.onclick=()=>loadReferenceSummary(paperId,true);target.appendChild(retry);}}
}

function showOrganizationPreview(body, data) {
 function section(label, description, items, lines) {
  const details=document.createElement('details');
  const summary=document.createElement('summary');
  summary.textContent=label+' ('+items.length+')';
  details.appendChild(summary);
  const hint=document.createElement('p'); hint.className='library-secondary';
  hint.textContent=description; details.appendChild(hint);
  for(const item of items){
   const block=document.createElement('div'); block.className='pub-notice';
   for(const text of lines(item)){
    const line=document.createElement('div'); line.textContent=text; block.appendChild(line);
   }
   details.appendChild(block);
  }
  body.appendChild(details);
 }
 section('Folder suggestions','Only unfiled papers whose titles match one existing folder are shown.',
  data.folder_suggestions, item=>[item.folder_name+' · '+item.title, item.paper_id+' · Title terms matched — '+item.matched_terms.join(', ')]);
 section('Title repairs','Check Braille symbols and replacement characters against the original PDF.',
  data.title_repairs, item=>[item.paper_id+' · '+item.current, item.suggested?'Suggested title — '+item.suggested:'Manual review needed',
   item.reason+(item.source_paper_id?' Source paper '+item.source_paper_id:'')]);
}

let previewVersion=0;
async function loadReviewPreview() {
 const version=++previewVersion;
 const panel=el('reviewPreviewPanel'), body=el('reviewPreviewBody');
 panel.hidden=false; body.textContent='Building local preview…';
 try {
  const data=await libraryRequest('/review-preview');
  if(version!==previewVersion)return;
  body.replaceChildren();
  const note=document.createElement('p');note.className='settings-muted';note.textContent=data.note||'Preview only.';body.appendChild(note);
  showOrganizationPreview(body,data);
  const heading=document.createElement('h3');heading.textContent='Duplicate candidates ('+data.duplicates.length+')';body.appendChild(heading);
  if(!data.duplicates.length){const empty=document.createElement('p');empty.textContent='No duplicate candidates found.';body.appendChild(empty);}
  for(const item of data.duplicates){
   const block=document.createElement('div');block.className='pub-notice';block.style.marginBottom='8px';
   const title=document.createElement('strong');title.textContent=(item.match==='doi'?'DOI match':'Title match')+' · score '+item.score+(item.title_verified?' · titles verified':' · titles differ')+(item.doi_verified?' · DOI verified':'')+(item.year_conflict?' · year conflict':'');block.appendChild(title);
   for(const paper of item.candidates){
    const line=document.createElement('div');line.className='library-secondary';
    line.textContent=paper.paper_id+' · '+(paper.title||'Untitled')+' · '+(paper.year||'year unknown')+' · '+(paper.doi||'no DOI')+' · '+(paper.abstract_present?'abstract present':'no abstract')+' · '+paper.note_count+' review note(s)';
    block.appendChild(line);
   }
   const rec=document.createElement('p');rec.className='library-secondary';rec.textContent=item.recommendation;block.appendChild(rec);
   body.appendChild(block);
  }
  const enrichHeading=document.createElement('h3');enrichHeading.textContent='Metadata enrichment suggestions ('+data.enrichment.length+')';body.appendChild(enrichHeading);
  if(!data.enrichment.length){const empty=document.createElement('p');empty.textContent='No local enrichment suggestions found.';body.appendChild(empty);}
  for(const item of data.enrichment){
   const block=document.createElement('div');block.className='pub-notice';block.style.marginBottom='8px';
   const title=document.createElement('strong');title.textContent=item.paper_id+' · '+(item.title||'Untitled');block.appendChild(title);
   for(const suggestion of item.suggestions){
    const line=document.createElement('div');line.className='library-secondary';
    const current=suggestion.current==null||suggestion.current===''?'blank':String(suggestion.current);
    const shown=suggestion.field==='abstract'?suggestion.suggested.slice(0,240)+(suggestion.suggested.length>240?'…':''):String(suggestion.suggested);
    line.textContent=suggestion.field+': '+current+' → '+shown+' (from '+suggestion.source_paper_id+') · '+suggestion.reason+(suggestion.title_verified?' · title verified':'')+(suggestion.doi_verified?' · DOI verified':'');
    block.appendChild(line);
   }
   body.appendChild(block);
  }
  const footer=document.createElement('p');footer.className='settings-muted';footer.textContent='External lookups: '+(data.external_lookups?'enabled':'none')+'. Records modified: '+(data.records_modified?'yes':'no')+'. Apply any change separately after reviewing the source record and keeping distinct versions.';body.appendChild(footer);
 } catch(error) { if(version===previewVersion)body.textContent=error.message; }
}
el('reviewPreviewToggle').onclick=()=>loadReviewPreview();
el('closeReviewPreview').onclick=()=>{el('reviewPreviewPanel').hidden=true;};
