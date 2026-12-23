const { el, api, toast } = labui;
const byId = id => document.getElementById(id);
const page = byId('notes');
const report = error => toast(error.message, { kind: 'error' });
let notes = [], folders = [], note = null;   // note: {id, title, body, folder, experiment, modified}
let editing = false, dirty = false, saving = null, timer = 0;
let open = new Set();
try { open = new Set(JSON.parse(localStorage.getItem('labui-notes-expanded')) || []); } catch {}

// ── List ──────────────────────────────────────────────────────────────────
let listed = 0;
async function load() {
  const mine = ++listed, q = byId('note-search').value.trim();
  try {
    const [n, f] = await Promise.all([api('/api/rag/notes?q=' + encodeURIComponent(q)), api('/api/rag/notes/folders')]);
    if (mine !== listed) return;
    notes = n; folders = f;
  } catch (error) { report(error); return; }
  render();
}
function render() {
  const q = byId('note-search').value.trim(), root = byId('sidebar-body');
  const known = new Set(folders.map(f => f.id)), parts = [];
  for (const f of folders) {
    const inside = notes.filter(n => n.folder === f.id);
    if (q && !inside.length) continue;
    const shown = q || open.has(f.id);
    const toggle = el('button', { type: 'button', onclick: () => { open.has(f.id) ? open.delete(f.id) : open.add(f.id); localStorage.setItem('labui-notes-expanded', JSON.stringify([...open])); render(); } }, el('span', { textContent: f.name }), el('small', { textContent: inside.length }));
    toggle.setAttribute('aria-expanded', String(!!shown));
    const tool = (label, sign, run) => el('button', { type: 'button', className: 'icon-btn', title: label, ariaLabel: label, textContent: sign, onclick: run });
    parts.push(el('div', { className: 'notes-folder' }, toggle, tool('New note in ' + f.name, '+', () => newNote(f.id)), tool('Rename ' + f.name, '✎', () => renameFolder(f)), tool('Delete ' + f.name, '✕', () => deleteFolder(f))));
    if (shown) parts.push(...(inside.length ? inside.map(row) : [el('p', { className: 'notes-hint', textContent: 'Empty' })]));
  }
  const loose = notes.filter(n => !known.has(n.folder));
  if (loose.length && folders.length) parts.push(el('div', { className: 'notes-folder' }, el('span', { className: 'eyebrow', style: 'padding:6px 9px', textContent: 'Unfiled' })));
  parts.push(...loose.map(row));
  if (!notes.length) parts.push(el('p', { className: 'notes-hint', textContent: q ? 'No note has these words.' : 'Your notes are listed here.' }));
  root.replaceChildren(...parts);
}
function row(n) {
  const when = new Date(n.modified * 1000);
  const b = el('button', { type: 'button', className: 'note-row', onclick: () => openNote(n.id) }, el('strong', { textContent: n.title }),
    el('span', { className: 'clamp-2', textContent: n.preview }), el('time', { textContent: when.toLocaleDateString(undefined, { day: 'numeric', month: 'short', year: when.getFullYear() === new Date().getFullYear() ? undefined : 'numeric' }) + (n.experiment ? ' · experiment' : '') }));
  if (n.id === note?.id) b.setAttribute('aria-current', 'true');
  return b;
}
let typing;
byId('note-search').oninput = () => { clearTimeout(typing); typing = setTimeout(load, 220); };

// ── Folders ───────────────────────────────────────────────────────────────
function askName(title, value = '') {
  return new Promise(resolve => {
    const input = el('input', { className: 'field', value, maxLength: 60, required: true, ariaLabel: 'Folder name' });
    const form = el('form', { className: 'sheet-body' }, input, el('div', { className: 'sheet-foot' }, el('button', { type: 'button', className: 'toolbar-btn', textContent: 'Cancel', onclick: () => dialog.close() }), el('button', { className: 'toolbar-btn btn-signal', textContent: 'Save' })));
    const dialog = el('dialog', { className: 'sheet' }, el('div', { className: 'sheet-head' }, el('h2', { textContent: title })), form);
    let name = null;
    form.onsubmit = e => { e.preventDefault(); name = input.value.trim(); dialog.close(); };
    dialog.onclose = () => { dialog.remove(); resolve(name); };
    document.body.append(dialog);
    labui.openSheet(dialog);
    input.select();
  });
}
async function newFolder() {
  const name = await askName('New folder');
  if (!name) return;
  try { const f = await api('/api/rag/notes/folders', { name }); open.add(f.id); await load(); fillFolders(); } catch (error) { report(error); }
}
async function renameFolder(f) {
  const name = await askName('Rename folder', f.name);
  if (!name || name === f.name) return;
  try { await api('/api/rag/notes/folders/' + encodeURIComponent(f.id), { name }, 'PUT'); await load(); fillFolders(); } catch (error) { report(error); }
}
async function deleteFolder(f) {
  if (!await labui.ask('Its notes are kept, under Unfiled.', { title: `Delete “${f.name}”?`, confirm: 'Delete folder', danger: true })) return;
  try {
    await save();
    await api('/api/rag/notes/folders/' + encodeURIComponent(f.id), undefined, 'DELETE');
    if (note?.folder === f.id) await openNote(note.id, true); 
    await load(); fillFolders();
  } catch (error) { report(error); }
}
function fillFolders() {
  byId('folder-select').replaceChildren(el('option', { value: '', textContent: 'Unfiled' }), ...folders.map(f => el('option', { value: f.id, textContent: f.name })));
  byId('folder-select').value = note?.folder || '';
}
byId('folder-select').onchange = async e => {
  note.folder = e.target.value || null;
  if (!note.id) return;
  try {
    await save();
    await api('/api/rag/notes/' + encodeURIComponent(note.id) + '/folder', { folder: note.folder }, 'PATCH');
    note.modified = (await api('/api/rag/notes/' + encodeURIComponent(note.id))).modified;
    load();
  } catch (error) { report(error); }
};

// ── One note ──────────────────────────────────────────────────────────────
function parse(raw) {
  const front = raw.match(/^---\n([\s\S]*?)\n---\n?([\s\S]*)$/), meta = {};
  if (front) for (const line of front[1].split('\n')) { const at = line.indexOf(':'); if (at > 0) meta[line.slice(0, at).trim()] = line.slice(at + 1).trim().replace(/^["']|["']$/g, ''); }
  let body = (front ? front[2] : raw).replace(/^\s*\n/, '');
  // Files repeat the title as a heading, so that they read well elsewhere.
  const heading = body.match(/^#\s+(.+?)(?:\n|$)/);
  if (heading && (!meta.title || heading[1].trim() === meta.title)) { meta.title ||= heading[1].trim(); body = body.slice(heading[0].length).replace(/^\s*\n/, ''); }
  return { meta, body };
}
async function openNote(id, still = false) {
  if (!still && !await leave()) return;
  let data;
  try { data = await api('/api/rag/notes/' + encodeURIComponent(id)); }
  catch (error) { toast(error.status === 404 ? 'This note no longer exists.' : error.message, { kind: 'error' }); return; }
  const { meta, body } = parse(data.content);
  note = { id, title: meta.title || id, body, folder: meta.folder || null, experiment: meta.experiment, agent: meta.agent, modified: data.modified };
  history.replaceState(null, '', '/research/notes?open=' + encodeURIComponent(id));
  read();
}
function show(part) {
  for (const id of ['note-empty', 'note-read', 'note-edit']) byId(id).hidden = id !== part;
  byId('note-bar').hidden = part === 'note-empty';
  page.classList.toggle('reading', part !== 'note-empty');
  byId('note-body').scrollTop = 0;
  render();
}
function read() {
  editing = false;
  byId('reader-title').textContent = note.title;
  const meta = byId('reader-meta');
  meta.textContent = 'Last changed ' + new Date(note.modified * 1000).toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' });
  if (note.experiment) meta.append(' · ', el('a', { className: 'text-link', href: '/plan?open=experiment:' + encodeURIComponent(note.experiment), textContent: 'Notes of an experiment; edits are saved there too' }));
  const html = renderMarkdown(note.body || '*This note is empty.*');
  byId('reader-content').innerHTML = window.renderMentionsHtml ? renderMentionsHtml(html) : html;
  byId('note-mode').textContent = 'Edit';
  status('');
  fillFolders();
  show('note-read');
}
function edit() {
  editing = true;
  byId('edit-title').value = note.id ? note.title : '';
  byId('edit-content').value = note.body;
  byId('note-mode').textContent = 'Done';
  status(note.id ? 'Changes are saved as you write' : 'Saved once you start writing');
  fillFolders();
  show('note-edit');
  window.attachMentions?.(byId('edit-content'));
  (note.id ? byId('edit-content') : byId('edit-title')).focus();
}
async function newNote(folder = null) {
  if (!await leave()) return;
  note = { id: null, title: '', body: '', folder, modified: Date.now() / 1000 };
  history.replaceState(null, '', '/research/notes');
  edit();
}
async function closeNote() {
  if (!await leave()) return;
  note = null;
  history.replaceState(null, '', '/research/notes');
  show('note-empty');
}
const status = (text, problem = false) => { const s = byId('note-status'); s.textContent = text; s.classList.toggle('problem', problem); };

// ── Saving ────────────────────────────────────────────────────────────────
for (const id of ['edit-title', 'edit-content']) byId(id).addEventListener('input', () => {
  dirty = true;
  status('Not saved yet');
  clearTimeout(timer);
  timer = setTimeout(() => save().catch(() => {}), 1200);
});
// One save at a time, each with the text of that moment.
async function save() {
  clearTimeout(timer);
  while (saving) await saving.catch(() => {});
  if (!dirty) return;
  const mine = note, title = byId('edit-title').value.trim() || 'Untitled', content = byId('edit-content').value;
  if (!mine.id && title === 'Untitled' && !content.trim()) { dirty = false; return; }
  dirty = false;
  status('Saving…');
  saving = (async () => {
    if (mine.id) {
      const result = await api('/api/rag/notes/' + encodeURIComponent(mine.id), { title, content, base_modified: mine.modified }, 'PUT');
      mine.modified = result.modified;
    } else {
      const made = await api('/api/rag/notes', { title, content, agent: '', folder: mine.folder });
      mine.id = made.id;
      mine.modified = (await api('/api/rag/notes/' + encodeURIComponent(made.id))).modified;
      if (note === mine) history.replaceState(null, '', '/research/notes?open=' + encodeURIComponent(made.id));
    }
    mine.title = title; mine.body = content;
    if (note === mine && !dirty) status('Saved');
    load();
  })();
  try { await saving; }
  catch (error) { dirty = true; status(error.status === 409 ? 'Changed elsewhere. Copy your text, then reload.' : 'Not saved: ' + error.message, true); throw error; }
  finally { saving = null; }
}
async function leave() {
  if (!editing || (!dirty && !saving)) return true;
  try { await save(); return true; }
  catch { return labui.ask('Your last changes to this note could not be saved. They are lost if you go on.', { title: 'Leave without saving?', confirm: 'Leave', danger: true }).then(yes => { if (yes) dirty = false; return yes; }); }
}
addEventListener('beforeunload', e => { if (dirty || saving) { e.preventDefault(); save().catch(() => {}); } });
document.addEventListener('keydown', e => { if (editing && (e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's') { e.preventDefault(); save().catch(() => {}); } });

byId('note-mode').onclick = async () => {
  if (!editing) { edit(); return; }
  try { await save(); } catch { return; }
  if (note.id) read(); else closeNote();
};
byId('note-delete').onclick = async () => {
  clearTimeout(timer);
  dirty = false;
  while (saving) await saving.catch(() => {});
  const gone = note;
  if (gone.id) {
    try { await api('/api/rag/notes/' + encodeURIComponent(gone.id), undefined, 'DELETE'); } catch (error) { report(error); return; }
    toast('Note deleted: ' + gone.title, { seconds: 12, action: { label: 'Undo', run: async () => {
      try { await api('/api/rag/notes/' + encodeURIComponent(gone.id) + '/restore', undefined, 'POST'); await load(); openNote(gone.id); } catch (error) { report(error); }
    } } });
  }
  editing = false;
  await closeNote();
  load();
};

// ── Reading preferences, kept in this browser ─────────────────────────────
function look() {
  const width = localStorage.getItem('labui-notes-width') || 'comfort', saved = localStorage.getItem('labui-notes-face');
  const face = ['serif', 'mono'].includes(saved) ? saved : { 'new-york': 'serif', charter: 'serif', 'sf-mono': 'mono' }[saved] || 'app';
  page.dataset.width = width; page.dataset.face = face;
  document.querySelectorAll('#width-buttons button').forEach(b => b.classList.toggle('on', b.dataset.w === width));
  document.querySelectorAll('#face-buttons button').forEach(b => b.classList.toggle('on', b.dataset.f === face));
}
document.querySelector('.notes-look').addEventListener('click', e => {
  const b = e.target.closest('[data-w], [data-f]');
  if (!b) return;
  localStorage.setItem(b.dataset.w ? 'labui-notes-width' : 'labui-notes-face', b.dataset.w || b.dataset.f);
  look();
});
document.addEventListener('click', e => { if (!e.target.closest('.notes-look')) document.querySelector('.notes-look').open = false; });

window.addEventListener('labui-added', e => { if (e.detail.kind === 'note') load(); });
look();
load().then(() => {
  const params = new URLSearchParams(location.search), id = params.get('open') || params.get('note');
  if (id) openNote(id);
});
