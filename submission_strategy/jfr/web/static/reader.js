// Paper reader: one page at a time, with highlights and figure clips.
pdfjsLib.GlobalWorkerOptions.workerSrc = '/static/vendor/pdfjs/pdf.worker.min.js';
const { api, ask, askText, toast, el } = labui;
const $ = id => document.getElementById(id);
const viewer = $('viewer'), canvas = $('pdfCanvas'), textLayer = $('textLayer'), overlay = $('clipOverlay'), box = $('selRect'), hlBtn = $('hlBtn');
const outputScale = window.devicePixelRatio || 1;
const manuscripts = {};
let paperTitle = PAPER_ID, pdf = null, pageNum = 1, scale = null, mode = 'text', drawing = false, wanted = null, pendingText = '', clips = [];

$('rawPdf').href = '/api/rag/pdf?id=' + encodeURIComponent(PAPER_ID);
api('/api/rag/paper?id=' + encodeURIComponent(PAPER_ID)).then(paper => {
  paperTitle = paper.title || PAPER_ID;
  $('page-title').textContent = paperTitle;
  document.title = paperTitle + ' — LabUI';
}).catch(() => {});

(async () => {
  try {
    pdf = await pdfjsLib.getDocument($('rawPdf').href).promise;
    $('pageCount').textContent = pdf.numPages;
    $('loadMsg').hidden = true;
    let place = parseInt(new URLSearchParams(location.search).get('page'), 10);
    try { place ||= Number(JSON.parse(localStorage.getItem('labui-reading') || '{}')[PAPER_ID]); } catch {}
    await render(place || 1);
  } catch (error) {
    $('loadMsg').textContent = 'The PDF could not be opened: ' + error.message;
  }
})();

// ── Pages ───────────────────────────────────────────────────────────────────
async function render(number) {
  if (!pdf) return;
  pageNum = Math.min(Math.max(1, number), pdf.numPages);
  $('pageNum').value = pageNum;
  if (drawing) { wanted = pageNum; return; }   // the latest request is drawn after this one
  drawing = true;
  try {
    const page = await pdf.getPage(pageNum);
    const fit = (viewer.clientWidth - 2 * parseFloat(getComputedStyle(viewer).paddingLeft)) / page.getViewport({ scale: 1 }).width;
    const shown = scale || Math.min(fit, 1.6);
    $('zoomLabel').textContent = scale ? Math.round(scale * 100) + '%' : 'Fit';
    const viewport = page.getViewport({ scale: shown });
    canvas.width = Math.floor(viewport.width * outputScale);
    canvas.height = Math.floor(viewport.height * outputScale);
    for (const node of [canvas, textLayer]) { node.style.width = viewport.width + 'px'; node.style.height = viewport.height + 'px'; }
    $('pageWrap').style.width = viewport.width + 'px';
    textLayer.replaceChildren();
    textLayer.style.setProperty('--scale-factor', shown);
    await page.render({ canvasContext: canvas.getContext('2d'), viewport, transform: outputScale === 1 ? null : [outputScale, 0, 0, outputScale, 0, 0] }).promise;
    render.scale = shown;
    try { await pdfjsLib.renderTextLayer({ textContentSource: await page.getTextContent(), container: textLayer, viewport, textDivs: [] }).promise; }
    catch {}   // a scanned page has no text to select
  } finally { drawing = false; }
  if (wanted !== null) { const next = wanted; wanted = null; return render(next); }
  try {
    const places = JSON.parse(localStorage.getItem('labui-reading') || '{}');
    delete places[PAPER_ID]; places[PAPER_ID] = pageNum;
    localStorage.setItem('labui-reading', JSON.stringify(Object.fromEntries(Object.entries(places).slice(-200))));
  } catch {}
}
function turn(by) { const next = pageNum + by; if (!pdf || next < 1 || next > pdf.numPages) return; hideHl(); viewer.scrollTop = 0; render(next); }
const prevPage = () => turn(-1), nextPage = () => turn(1);
function zoom(by) { scale = Math.min(3, Math.max(.4, (scale || render.scale || 1) + by * .15)); render(pageNum); }
function fitWidth() { scale = null; render(pageNum); }
$('pageNum').onchange = e => { const n = parseInt(e.target.value, 10); if (n) { viewer.scrollTop = 0; render(n); } else e.target.value = pageNum; };
$('pageNum').onfocus = e => e.target.select();
let resized;
addEventListener('resize', () => { if (scale) return; clearTimeout(resized); resized = setTimeout(() => viewer.clientWidth && render(pageNum), 200); });
document.addEventListener('keydown', e => {
  if (e.target.closest('input, textarea, select') || document.querySelector('dialog[open]') || e.ctrlKey || e.metaKey || e.altKey) return;
  if (e.key === 'ArrowRight' || e.key === 'PageDown') { e.preventDefault(); nextPage(); }
  if (e.key === 'ArrowLeft' || e.key === 'PageUp') { e.preventDefault(); prevPage(); }
});

function setMode(next) {
  mode = next;
  overlay.classList.toggle('active', mode === 'clip');
  textLayer.style.pointerEvents = mode === 'text' ? 'auto' : 'none';
  for (const [id, name] of [['modeText', 'text'], ['modeClip', 'clip']]) { $(id).classList.toggle('on', mode === name); $(id).setAttribute('aria-pressed', mode === name); }
  hideHl();
}
setMode('text');

document.querySelectorAll('.reader-tabs button').forEach(button => button.onclick = () => {
  const items = button.dataset.pane === 'items';
  $('reader').classList.toggle('items', items);
  document.querySelectorAll('.reader-tabs button').forEach(b => b.classList.toggle('on', b === button));
  if (!items) render(pageNum);
});

// ── Highlights ──────────────────────────────────────────────────────────────
document.addEventListener('selectionchange', () => {
  if (mode !== 'text' || document.querySelector('dialog[open]')) return;
  const selection = getSelection(), text = selection?.toString().trim();
  if (!text || !textLayer.contains(selection.anchorNode)) return hideHl();
  pendingText = text;
  const place = selection.getRangeAt(0).getBoundingClientRect();
  hlBtn.style.display = 'inline-flex';
  hlBtn.style.left = Math.max(8, Math.min(place.left, innerWidth - 150)) + 'px';
  hlBtn.style.top = Math.max(8, Math.min(place.bottom + 8, innerHeight - 110)) + 'px';
});
hlBtn.onpointerdown = e => e.preventDefault();   // the press must not clear the selection
function hideHl() { hlBtn.style.display = 'none'; pendingText = ''; }
async function saveHighlight() {
  const text = pendingText;
  if (!text) return;
  hideHl();
  const note = await askText('“' + (text.length > 220 ? text.slice(0, 220) + '…' : text) + '”', { title: 'Save highlight', placeholder: 'A note, if you want one', optional: true });
  if (note === null) return;
  await saveClip({ type: 'highlight', text, note });
  getSelection().removeAllRanges();
}

// ── Figure clips ────────────────────────────────────────────────────────────
let start = null;
const point = e => { const r = overlay.getBoundingClientRect(); return [Math.min(Math.max(0, e.clientX - r.left), r.width), Math.min(Math.max(0, e.clientY - r.top), r.height)]; };
const area = e => { const [x, y] = point(e); return [Math.min(start[0], x), Math.min(start[1], y), Math.abs(x - start[0]), Math.abs(y - start[1])]; };
overlay.onpointerdown = e => { start = point(e); overlay.setPointerCapture(e.pointerId); };
overlay.onpointermove = e => {
  if (!start) return;
  const [x, y, w, h] = area(e);
  Object.assign(box.style, { display: 'block', left: x + 'px', top: y + 'px', width: w + 'px', height: h + 'px' });
};
overlay.onpointercancel = () => { start = null; box.style.display = 'none'; };
overlay.onpointerup = async e => {
  if (!start) return;
  const rect = area(e), page = pageNum;
  start = null;
  if (rect[2] < 8 || rect[3] < 8) { box.style.display = 'none'; return; }
  const out = el('canvas', { width: Math.round(rect[2] * outputScale), height: Math.round(rect[3] * outputScale) });
  out.getContext('2d').drawImage(canvas, ...rect.map(v => v * outputScale), 0, 0, out.width, out.height);
  const note = await askText('', { title: 'Save figure', placeholder: 'A caption, if you want one', optional: true });
  box.style.display = 'none';
  if (note !== null) await saveClip({ type: 'figure', page, rect, note, image_b64: out.toDataURL('image/png') });
};

// ── Saved items ─────────────────────────────────────────────────────────────
async function saveClip(clip) {
  try {
    await api('/api/rag/clips', { paper_id: PAPER_ID, page: pageNum, ...clip, ...($('msSelect').value ? { manuscript_id: $('msSelect').value } : {}) });
    toast(clip.type === 'figure' ? 'Figure saved' : 'Highlight saved', { kind: 'ok' });
    await loadClips();
  } catch (error) { toast('Could not save: ' + error.message, { kind: 'error' }); }
}

function clipCard(clip) {
  const button = (label, run) => el('button', { type: 'button', className: 'toolbar-btn', textContent: label, onclick: run });
  return el('article', { className: 'clip' },
    el('div', { className: 'clip-head' },
      el('button', { type: 'button', className: 'text-link', textContent: 'Page ' + clip.page, onclick() { document.querySelector('[data-pane=page]').click(); render(clip.page); } }),
      el('button', { type: 'button', className: 'icon-btn', textContent: '✕', ariaLabel: 'Delete this item', onclick: () => deleteClip(clip) })),
    clip.type === 'figure' ? el('img', { src: `/api/rag/clips/${clip.clip_id}/image`, alt: clip.note || 'Figure from page ' + clip.page, loading: 'lazy' })
      : el('blockquote', { textContent: clip.text || '' }),
    ...(clip.note ? [el('p', { className: 'clip-note', textContent: clip.note })] : []),
    ...(manuscripts[clip.manuscript_id] ? [el('p', { className: 'clip-note', textContent: 'Attached to ' + manuscripts[clip.manuscript_id] })] : []),
    el('div', { className: 'clip-tools' }, button('Make a note', () => toNote(clip)), button(clip.manuscript_id ? 'Attach elsewhere' : 'Attach', () => attach(clip))));
}
async function loadClips() {
  try { clips = await api('/api/rag/clips?paper_id=' + encodeURIComponent(PAPER_ID)); }
  catch (error) { $('clipList').replaceChildren(el('p', { className: 'help-text', textContent: 'Saved items could not be loaded: ' + error.message })); return; }
  $('clipCount').textContent = $('clipCount2').textContent = clips.length || '';
  $('clipList').replaceChildren(...(clips.length ? clips.map(clipCard) : [el('p', { className: 'chat-hint help-text', style: 'padding:20px 2px', textContent: 'Nothing saved from this paper yet.' })]));
}
api('/api/manuscripts').then(list => list.forEach(m => {
  manuscripts[m.id] = m.title || m.id;
  $('msSelect').append(el('option', { value: m.id, textContent: manuscripts[m.id] }));
})).catch(() => {}).finally(loadClips);

async function attach(clip) {
  const id = $('msSelect').value;
  if (!id) return toast('Choose a manuscript under “Attach to” first.', { kind: 'error' });
  try { await api('/api/rag/clips/' + clip.clip_id, { manuscript_id: id }, 'PATCH'); toast('Attached to ' + manuscripts[id], { kind: 'ok' }); loadClips(); }
  catch (error) { toast('Could not attach: ' + error.message, { kind: 'error' }); }
}
async function toNote(clip) {
  const figure = clip.type === 'figure';
  const content = `From [${paperTitle.replace(/[\[\]]/g, '')}](/research/paper/${encodeURIComponent(PAPER_ID)}/view?page=${clip.page}), page ${clip.page}.\n\n` +
    (figure ? `![${(clip.note || 'figure').replace(/[\[\]]/g, '')}](/api/rag/clips/${clip.clip_id}/image)` : '> ' + (clip.text || '').replace(/\n/g, '\n> ')) +
    (clip.note ? '\n\n' + clip.note : '');
  try {
    const note = await api('/api/rag/notes', { title: (figure ? 'Figure from ' : 'Highlight from ') + paperTitle, content, agent: 'clip' });
    toast('Saved to notes', { kind: 'ok', action: { label: 'Open', href: '/research/notes?open=' + encodeURIComponent(note.id) } });
  } catch (error) { toast('Could not save the note: ' + error.message, { kind: 'error' }); }
}
async function deleteClip(clip) {
  if (!await ask('It is also removed from the manuscript that it is attached to.', { title: 'Delete this saved item?', confirm: 'Delete', danger: true })) return;
  try { await api('/api/rag/clips/' + clip.clip_id, undefined, 'DELETE'); loadClips(); }
  catch (error) { toast('Could not delete: ' + error.message, { kind: 'error' }); }
}
