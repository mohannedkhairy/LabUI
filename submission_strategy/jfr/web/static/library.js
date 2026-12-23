const { el, api, toast, plural } = labui;
const byId = id => document.getElementById(id);
const report = error => toast(error.message, { kind: 'error' });
const state = { folder: '', page: 1, q: '', sort: 'title', data: null, selected: new Set(), paper: '' };
let loads = 0;

// ── List ──────────────────────────────────────────────────────────────────
async function load() {
  const version = ++loads;
  let data;
  try { data = await api('/api/rag/library?' + new URLSearchParams({ folder: state.folder, page: state.page, q: state.q, sort: state.sort })); }
  catch (error) { if (version === loads) report(error); return; }
  if (version !== loads) return;
  if (!data.papers.length && state.page > 1) { state.page = 1; return load(); }
  state.data = data;
  state.selected.clear();
  const choices = [{ id: '', name: 'All papers', count: data.total_all }, { id: 'unfiled', name: 'Unfiled', count: data.unfiled }, ...data.folders];
  byId('folderList').replaceChildren(...choices.map(f => {
    const b = el('button', { type: 'button', onclick: () => choose(f.id) }, el('span', { textContent: f.name }), el('small', { textContent: f.count }));
    b.dataset.folder = f.id;
    if (f.id === state.folder) b.setAttribute('aria-current', 'true');
    return b;
  }), ...(data.folders.some(f => f.id === state.folder) ? [el('button', { type: 'button', className: 'text-link library-new', textContent: 'Delete this folder', onclick: deleteFolder })] : []));
  byId('folderPick').replaceChildren(...choices.map(f => el('option', { value: f.id, textContent: `${f.name} (${f.count})`, selected: f.id === state.folder })), el('option', { value: '+', textContent: 'New folder…' }));
  byId('bulkFolder').replaceChildren(el('option', { value: '', textContent: 'Move to…' }), el('option', { value: 'unfiled', textContent: 'Unfiled' }),
    ...data.folders.map(f => el('option', { value: f.id, textContent: f.name })));

  const rows = data.papers.map(p => {
    const box = el('input', { type: 'checkbox', ariaLabel: 'Select ' + (p.title || p.paper_id), onclick: e => e.stopPropagation(),
      onchange: e => { e.target.checked ? state.selected.add(p.paper_id) : state.selected.delete(p.paper_id); selection(); } });
    const row = el('div', { className: 'library-row' + (p.paper_id === state.paper ? ' selected' : ''), onclick: () => open(p) }, box,
      el('div', {}, el('button', { type: 'button', textContent: p.title || p.paper_id }), el('p', { textContent: p.authors || 'Author not recorded' }),
        el('p', { textContent: [p.journal, p.note_count && plural(p.note_count, 'review note'), !p.has_pdf && 'no PDF'].filter(Boolean).join(' · ') })),
      el('time', { textContent: p.year || '' }));
    row.dataset.paper = p.paper_id;
    return row;
  });
  byId('paperRows').replaceChildren(...(rows.length ? rows : [empty(data)]));
  byId('pageInfo').textContent = data.total ? `${(data.page - 1) * data.page_size + 1}–${Math.min(data.page * data.page_size, data.total)} of ${data.total}` : '';
  byId('previous').disabled = data.page === 1;
  byId('next').disabled = data.page * data.page_size >= data.total;
  selection();
}
function empty(data) {
  const box = el('div', { className: 'empty-state' });
  if (data.total_all && state.q) box.append(el('p', { textContent: 'No paper matches this search.' }));
  else if (data.total_all) box.append(el('p', { textContent: 'This folder is empty. Select papers under All papers, then move them here.' }));
  else box.append(el('h3', { textContent: 'Your library is empty' }), el('p', { textContent: 'Upload PDFs. They are read, indexed and ready for search and chat after a few minutes.' }),
    el('a', { className: 'toolbar-btn btn-signal', href: '/research/upload', textContent: 'Add papers' }));
  return box;
}
function selection() {
  const count = state.selected.size;
  byId('bulkBar').hidden = !count;
  byId('bulkCount').textContent = plural(count, 'paper') + ' selected';
  byId('selectAll').checked = !!count && count === state.data.papers.length;
}
function choose(folder) { state.folder = folder; state.page = 1; load(); }

// ── One paper ─────────────────────────────────────────────────────────────
function open(paper) {
  state.paper = paper.paper_id;
  document.querySelectorAll('.library-row').forEach(r => r.classList.toggle('selected', r.dataset.paper === state.paper));
  const folder = el('select', { className: 'field', onchange: async e => {
    try { await move([paper.paper_id], e.target.value); toast('Moved', { kind: 'ok', seconds: 2 }); load(); } catch (error) { report(error); }
  } }, el('option', { value: '', textContent: 'Unfiled' }), ...state.data.folders.map(f => el('option', { value: f.id, textContent: f.name, selected: f.id === paper.folder_id })));
  const options = { head: el('label', { className: 'form-field' }, el('span', { textContent: 'Folder' }), folder), onChange: load, onRemoved: () => { state.paper = ''; byId('referenceDetails').replaceChildren(); load(); } };
  if (byId('referenceDetails').offsetParent) { labuiPaper.show(byId('referenceDetails'), paper.paper_id, options); byId('referenceDetails').scrollTop = 0; }
  else labuiPaper.open(paper.paper_id, options);
}
const move = (paper_ids, folder) => api('/api/rag/library/membership', { paper_ids, folder_id: folder && folder !== 'unfiled' ? folder : null }, 'PUT');

byId('selectAll').onchange = e => {
  state.selected = new Set(e.target.checked ? state.data.papers.map(p => p.paper_id) : []);
  document.querySelectorAll('.library-row input').forEach(c => { c.checked = e.target.checked; });
  selection();
};
byId('bulkClear').onclick = () => { byId('selectAll').checked = false; byId('selectAll').onchange({ target: byId('selectAll') }); };
byId('bulkFolder').onchange = async e => {
  const folder = e.target.value, name = e.target.selectedOptions[0].textContent;
  if (!folder) return;
  try { await move([...state.selected], folder); toast(`${plural(state.selected.size, 'paper')} moved to ${name}`, { kind: 'ok' }); load(); } catch (error) { report(error); }
};
byId('folderPick').onchange = async e => {
  if (e.target.value !== '+') return choose(e.target.value);
  const name = await labui.askText('Name of the folder', { title: 'New folder', confirm: 'Create' });
  try { if (name) choose((await api('/api/rag/library/folders', { name })).id); else load(); } catch (error) { report(error); load(); }
};
byId('librarySort').onchange = e => { state.sort = e.target.value; state.page = 1; load(); };
byId('previous').onclick = () => { state.page--; load(); };
byId('next').onclick = () => { state.page++; load(); };
let typing;
byId('librarySearch').oninput = e => { state.q = e.target.value; state.page = 1; clearTimeout(typing); typing = setTimeout(load, 250); };

// ── Folders ───────────────────────────────────────────────────────────────
byId('newFolder').onclick = () => { byId('folderForm').hidden = false; byId('folderName').focus(); };
byId('cancelFolder').onclick = () => { byId('folderForm').hidden = true; };
byId('folderForm').onsubmit = async e => {
  e.preventDefault();
  try { await api('/api/rag/library/folders', { name: byId('folderName').value }); e.target.reset(); e.target.hidden = true; load(); } catch (error) { report(error); }
};
async function deleteFolder() {
  if (!await labui.ask('Its papers stay in your library, under Unfiled.', { title: 'Delete this folder?', confirm: 'Delete folder', danger: true })) return;
  try { await api('/api/rag/library/folders/' + encodeURIComponent(state.folder), undefined, 'DELETE'); choose(''); } catch (error) { report(error); }
}

// ── Missing details, found on Crossref ────────────────────────────────────
function sheet(title, ...content) {
  byId('librarySheetTitle').textContent = title;
  byId('librarySheetBody').replaceChildren(...content);
  labui.openSheet(byId('librarySheet'));
}
async function gaps() {
  const banner = byId('gapsBanner');
  let job;
  try { job = await api('/api/rag/library/gaps'); } catch { return; }
  const button = (textContent, onclick, className = 'toolbar-btn') => el('button', { type: 'button', className, textContent, onclick });
  banner.hidden = !job.missing && !job.running && !job.found.length;
  if (banner.hidden) return;
  if (job.running) {
    banner.replaceChildren(el('span', { textContent: `Looking up missing details: ${job.done} of ${job.total}. ${plural(job.found.length, 'paper')} found.` }),
      button('Stop', () => api('/api/rag/library/gaps/stop', {}).then(gaps, report)));
    setTimeout(gaps, 2000);
  } else if (job.found.length) {
    banner.replaceChildren(el('span', { textContent: `${job.message ? job.message + ' ' : ''}Crossref has details for ${plural(job.found.length, 'paper')}.` }), button('Review them', () => review(job), 'toolbar-btn btn-signal'));
  } else {
    banner.replaceChildren(el('span', { textContent: job.done ? `${job.message || 'Crossref had no certain match for the remaining papers.'} You can edit each paper by hand.` :
      `${plural(job.missing, 'paper has', 'papers have')} no year, journal, DOI or author on record. References in your manuscripts need them.` }),
      job.done ? button('Hide', () => { banner.hidden = true; }) : button('Find them on Crossref', async () => {
        try { await api('/api/rag/library/gaps/find', {}); } catch (error) { report(error); } gaps();
      }));
  }
}
const FIELD = { title: 'Title', authors: 'Authors', year: 'Year', doi: 'DOI', journal: 'Journal', volume: 'Volume', issue: 'Issue', pages: 'Pages', publisher: 'Publisher', url: 'Link', abstract: 'Abstract' };
function review(job) {
  const list = el('div', {}, ...job.found.map(item => el('label', { className: 'library-finding' }, el('input', { type: 'checkbox', checked: true, value: item.paper_id }),
    el('span', {}, el('strong', { textContent: item.title }), el('small', { textContent: Object.entries(item.add).filter(([k]) => k !== 'url').map(([k, v]) => `${FIELD[k]}: ${k === 'abstract' ? 'yes' : v}`).join(' · ') })))));
  const save = el('button', { type: 'button', className: 'toolbar-btn btn-signal', textContent: 'Fill in the selected papers', onclick: async () => {
    save.disabled = true;
    try {
      const result = await api('/api/rag/library/gaps/apply', { paper_ids: [...list.querySelectorAll('input:checked')].map(i => i.value) });
      toast(`Details added to ${plural(result.saved, 'paper')}`, { kind: 'ok' });
      byId('librarySheet').close(); load(); gaps();
    } catch (error) { save.disabled = false; report(error); }
  } });
  sheet('Missing details', el('p', { className: 'help-text', textContent: 'The titles match. Only blank fields are filled in; what you already have stays as it is.' }), list, el('div', { className: 'sheet-foot' }, save));
}

// ── Library check: duplicates, damaged titles, folder ideas ────────────────
byId('checkLibrary').onclick = async () => {
  sheet('Library check', el('p', { className: 'help-text' }, el('span', { className: 'spinner' }), ' Comparing your papers…'));
  let data;
  try { data = await api('/api/rag/library/review-preview'); } catch (error) { byId('librarySheet').close(); return report(error); }
  sheet('Library check', el('p', { className: 'help-text', textContent: 'Nothing is changed here. Open a paper to edit it or to move one of two copies to the trash.' }),
    ...checkSections(data).map(({ label, hint, rows }) => el('details', { open: !!rows.length }, el('summary', { textContent: `${label} (${rows.length})` }),
      el('p', { className: 'help-text', textContent: rows.length ? hint : 'Nothing found.' }),
      ...rows.map(([first, ...rest]) => el('div', { className: 'library-finding' }, el('strong', { textContent: first }), ...rest.map(t => el('small', { textContent: t })))))));
};
// Plain text only: titles come from PDFs and may contain anything.
function checkSections(data) {
  const section = (label, hint, items, lines) => ({ label, hint, rows: items.map(item => lines(item).filter(Boolean)) });
  return [
    section('Possible duplicates', 'These papers share a DOI or nearly the same title.', data.duplicates || [], item => [item.candidates[0]?.title || 'Untitled',
      ...item.candidates.map(p => [p.paper_id, p.year || 'no year', p.doi || 'no DOI', plural(p.note_count, 'review note')].join(' · '))]),
    section('Titles to repair', 'Symbols in these titles were read wrongly from the PDF.', data.title_repairs || [], item => [item.current, item.suggested ? 'Suggested: ' + item.suggested : 'Compare it with the PDF',
      item.reason, item.source_paper_id && 'From ' + item.source_paper_id]),
    section('Folder ideas', 'Unfiled papers whose title matches one of your folders.', data.folder_suggestions || [], item => [item.title, 'Folder: ' + item.folder_name, 'Shared words: ' + item.matched_terms.join(', ')]),
    section('Details held by another copy', 'A second record of the same paper has a value that this one lacks.', data.enrichment || [], item => [item.title || item.paper_id,
      ...item.suggestions.map(s => `${FIELD[s.field] || s.field}: ${String(s.suggested).slice(0, 160)}`)]),
  ];
}

load();
gaps();
