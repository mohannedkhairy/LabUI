// Export menu and earlier versions of the writing workspace.
(() => {
  const { api, ask, toast, el, openSheet, plural } = labui;
  const base = '/api/rag/projects/' + encodeURIComponent(PROJECT_ID);
  const when = seconds => new Date(seconds * 1000).toLocaleString(undefined, { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });
  const REASON = { ai: 'Before an AI revision', restore: 'Before a restore', deleted: 'Deleted section', conflict: 'From another device' };

  // ── Export ──────────────────────────────────────────────────────────────
  const menus = document.querySelectorAll('details.menu');
  document.addEventListener('click', e => menus.forEach(m => { if (!m.contains(e.target) || e.target.closest('.menu-body > button')) m.open = false; }));
  document.addEventListener('keydown', e => { if (e.key === 'Escape') menus.forEach(m => { m.open = false; }); });

  window.exportAs = async format => {
    // The export reads the saved files, so the open section is saved first.
    if (!await saveCurrent(true)) return toast('The section could not be saved, so nothing was exported.', { kind: 'error' });
    const lines = format === 'docx' && document.getElementById('export-lines').checked ? '&line_numbers=true' : '';
    const url = `${base}/export?format=${format}${lines}`;
    if (format === 'print') return void window.open(url, '_blank');
    try {
      const response = await fetch(url);
      if (!response.ok) throw new Error((await response.json().catch(() => ({}))).detail || 'HTTP ' + response.status);
      const link = el('a', { href: URL.createObjectURL(await response.blob()),
        download: (response.headers.get('content-disposition')?.match(/filename="([^"]+)"/) || [])[1] || 'manuscript' });
      link.click();
      setTimeout(() => URL.revokeObjectURL(link.href), 60000);
    } catch (error) { toast('Export failed: ' + error.message, { kind: 'error' }); }
  };

  // ── Comparison ──────────────────────────────────────────────────────────
  // Longest common subsequence over words. A pair of texts that is too large to
  // compare word by word is compared by paragraph.
  function compare(before, after) {
    const words = text => text.match(/\s+|[^\s]+/g) || [];
    let a = words(before), b = words(after), start = 0, end = 0;
    if (a.length * b.length > 9e6) { a = before.split(/(?<=\n)/); b = after.split(/(?<=\n)/); }
    while (start < a.length && start < b.length && a[start] === b[start]) start++;
    while (end < a.length - start && end < b.length - start && a[a.length - 1 - end] === b[b.length - 1 - end]) end++;
    const x = a.slice(start, a.length - end), y = b.slice(start, b.length - end), out = [];
    const push = (kind, text) => { const last = out[out.length - 1]; if (last && last[0] === kind) last[1] += text; else if (text) out.push([kind, text]); };
    push('same', a.slice(0, start).join(''));
    if (x.length * y.length > 9e6) { push('del', x.join('')); push('ins', y.join('')); }
    else {
      const width = y.length + 1, table = new Uint32Array((x.length + 1) * width);
      for (let i = x.length - 1; i >= 0; i--) for (let j = y.length - 1; j >= 0; j--)
        table[i * width + j] = x[i] === y[j] ? table[(i + 1) * width + j + 1] + 1 : Math.max(table[(i + 1) * width + j], table[i * width + j + 1]);
      for (let i = 0, j = 0; i < x.length || j < y.length;) {
        if (i < x.length && j < y.length && x[i] === y[j]) { push('same', x[i]); i++; j++; }
        else if (j >= y.length || (i < x.length && table[(i + 1) * width + j] >= table[i * width + j + 1])) push('del', x[i++]);
        else push('ins', y[j++]);
      }
    }
    push('same', a.slice(a.length - end).join(''));
    return out;
  }
  window.compareTexts = compare;

  // ── Versions ────────────────────────────────────────────────────────────
  const sheet = document.getElementById('versions'), list = sheet.querySelector('.versions-list'), text = sheet.querySelector('.versions-text');
  const note = document.getElementById('versions-note'), restore = document.getElementById('versions-restore'), marks = document.getElementById('versions-marks');
  let shown = null, deleted = false;

  function paint() {
    if (!shown) return;
    if (deleted || !marks.checked) text.textContent = shown.content;
    else text.replaceChildren(...compare(shown.content, cm.getValue()).map(([kind, part]) => kind === 'same' ? part : el(kind, { textContent: part })));
  }
  marks.onchange = paint;

  async function show(version, button, isDeleted) {
    list.querySelectorAll('button').forEach(b => b.classList.toggle('on', b === button));
    try { shown = await api(`${base}/versions/${version.id}`); }
    catch (error) { return toast(error.message, { kind: 'error' }); }
    deleted = isDeleted;
    marks.parentElement.hidden = deleted;
    restore.disabled = false;
    restore.textContent = deleted ? 'Restore this section' : 'Use this version';
    note.textContent = deleted ? '' : 'Struck text was removed since. Underlined text was added.';
    paint();
    text.scrollTop = 0;
  }

  window.openVersions = async () => {
    if (currentFile && !await saveCurrent(true)) return;
    shown = null; restore.disabled = true; note.textContent = ''; marks.parentElement.hidden = true;
    let data = { versions: [], deleted: [] };
    try { data = await api(`${base}/files/${encodeURIComponent(currentFile || 'none')}/versions`); }
    catch (error) { return toast(error.message, { kind: 'error' }); }
    const row = (version, isDeleted) => {
      const button = el('button', { type: 'button' }, el('span', { textContent: isDeleted ? version.title : when(version.created_at) }),
        el('small', { textContent: [plural(version.words, 'word'), isDeleted ? 'deleted ' + when(version.created_at) : REASON[version.reason]].filter(Boolean).join(' · ') }));
      button.onclick = () => show(version, button, isDeleted);
      return button;
    };
    list.replaceChildren(...data.versions.map(v => row(v, false)),
      ...(data.deleted.length ? [el('h3', { textContent: 'Deleted sections' }), ...data.deleted.map(v => row(v, true))] : []));
    document.getElementById('versions-title').textContent = currentFile ? 'Versions of ' + fileTitle(currentFile) : 'Versions';
    text.textContent = list.children.length ? 'Choose a version to see what changed.'
      : 'No earlier versions yet. LabUI keeps one about every ten minutes while you write, and before each AI revision.';
    openSheet(sheet);
    if (data.versions.length) list.querySelector('button').click();
  };

  restore.onclick = async () => {
    restore.disabled = true;
    try {
      const file = await api(`${base}/versions/${shown.id}/restore`, {});
      sheet.close();
      currentFile = null; fileData = null; dirty = false;
      await loadProject();
      await selectFile(file.slug);
      toast(deleted ? 'Section restored' : 'Version restored. The text it replaced is in the list too.', { kind: 'ok' });
    } catch (error) { restore.disabled = false; toast('Could not restore: ' + error.message, { kind: 'error' }); }
  };

  addEventListener('beforeunload', e => { if (dirty || saving) { e.preventDefault(); saveCurrent(true); } });
})();
