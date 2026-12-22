(() => {
  const { el, api, toast, plural } = labui;
  const byId = id => document.getElementById(id);
  const report = error => toast(error.message, { kind: 'error' });
  const size = n => n < 1e6 ? Math.max(1, Math.round(n / 1e3)) + ' KB' : (n / 1e6).toFixed(1) + ' MB';
  const LIMIT = 200 * 1024 * 1024;
  let queue = [], running = false;   // {file, state: waiting|sending|done|failed, note, node, bar}

  // ── Choosing files ──────────────────────────────────────────────────────
  const zone = byId('dropzone');
  for (const type of ['dragover', 'dragleave', 'drop']) document.addEventListener(type, e => {
    if (![...(e.dataTransfer?.types || [])].includes('Files')) return;
    e.preventDefault();   // A PDF dropped beside the box must not replace the page.
    zone.classList.toggle('hover', type === 'dragover');
  });
  document.addEventListener('drop', async e => {
    const entries = [...(e.dataTransfer?.items || [])].map(i => i.webkitGetAsEntry?.()).filter(Boolean);
    const plain = [...(e.dataTransfer?.files || [])];
    if (!entries.length) { add(plain); return; }
    const files = [];
    for (const entry of entries) await walk(entry, files);
    add(files);
  });
  async function walk(entry, files) {
    if (entry.isFile) { try { files.push(await new Promise((yes, no) => entry.file(yes, no))); } catch {} return; }
    const reader = entry.createReader();
    let batch;
    do {
      batch = await new Promise(done => reader.readEntries(done, () => done([])));
      for (const child of batch) await walk(child, files);
    } while (batch.length);
  }
  for (const id of ['file-input', 'folder-input']) byId(id).onchange = e => { add([...e.target.files]); e.target.value = ''; };

  function add(files) {
    const pdfs = files.filter(f => /\.pdf$/i.test(f.name) || f.type === 'application/pdf').filter(f => !/^\._/.test(f.name));
    const known = new Set(queue.map(q => q.file.name + '|' + q.file.size));
    for (const file of pdfs) {
      if (known.has(file.name + '|' + file.size)) continue;
      queue.push({ file, state: file.size > LIMIT ? 'failed' : 'waiting', note: file.size > LIMIT ? 'Larger than 200 MB' : '' });
    }
    if (files.length && !pdfs.length) toast('Only PDF files can be added.', { kind: 'error' });
    paint();
    send();
  }

  // ── Uploading: files are sent one after another as soon as they are added ─
  function paint() {
    byId('uploads').hidden = !queue.length;
    byId('file-list').replaceChildren(...queue.map(q => {
      const mark = q.state === 'sending' ? el('span', { className: 'spinner' }) : el('i', { className: 'status-dot ' + ({ done: 'ok', failed: 'err' }[q.state] || '') });
      q.node = el('div', { className: 'up-file ' + q.state }, mark, el('strong', { textContent: q.file.name }), el('span', { className: 'help-text', textContent: size(q.file.size) }));
      if (q.state === 'sending') { q.bar = el('progress', { max: 1, value: 0, ariaLabel: 'Uploading ' + q.file.name }); q.node.append(q.bar); }
      if (q.note) q.node.append(el('small', { textContent: q.note }));
      return q.node;
    }));
    const count = state => queue.filter(q => q.state === state).length, failed = count('failed');
    byId('upload-counts').textContent = [`${count('done')} of ${queue.length} uploaded`, failed && failed + ' failed'].filter(Boolean).join(' · ');
    byId('upload-retry').hidden = !failed || running;
  }
  async function send() {
    if (running) return;
    running = true;
    let q, sent = 0;
    while ((q = queue.find(x => x.state === 'waiting'))) {
      q.state = 'sending'; q.note = ''; paint();
      try {
        const result = await post(q);
        if (!result?.ok) throw new Error(result?.error || 'The file was not accepted.');
        q.state = 'done'; sent++;
        if (result.saved_as && result.saved_as !== q.file.name) q.note = 'Saved as ' + result.saved_as;
      } catch (error) { q.state = 'failed'; q.note = error.message; }
      paint();
    }
    running = false;
    paint();
    if (sent) { toast(`${plural(sent, 'file')} uploaded. Indexing has started.`, { kind: 'ok' }); refresh(); }
  }
  function post(q) {
    return new Promise((done, fail) => {
      const request = new XMLHttpRequest(), form = new FormData();   // fetch() reports no upload progress
      form.append('files', q.file, q.file.name);
      request.open('POST', '/api/rag/papers/upload');
      request.upload.onprogress = e => { if (e.lengthComputable && q.bar) q.bar.value = e.loaded / e.total; };
      request.onload = () => {
        let data = null;
        try { data = JSON.parse(request.responseText); } catch {}
        if (request.status === 200 && data) done(data.results?.[0]);
        else fail(new Error(typeof data?.detail === 'string' ? data.detail : request.status === 401 ? 'You have been signed out.' : request.status === 413 ? 'The server does not accept a file of this size.' : `The upload failed (HTTP ${request.status}).`));
      };
      request.onerror = () => fail(new Error('The connection was interrupted.'));
      request.send(form);
    });
  }
  byId('upload-retry').onclick = () => { for (const q of queue) if (q.state === 'failed' && q.file.size <= LIMIT) q.state = 'waiting'; send(); };
  byId('upload-clear').onclick = () => { queue = queue.filter(q => q.state === 'waiting' || q.state === 'sending'); paint(); };
  addEventListener('beforeunload', e => { if (running) e.preventDefault(); });

  // ── Background work ─────────────────────────────────────────────────────
  const dot = (job, tone, busy) => { job.querySelector('.status-dot').className = 'status-dot ' + tone + (busy ? ' pulse' : ''); };
  async function index() {
    const job = byId('job-index'), s = await api('/api/rag/status'), i = s.ingest || {};
    job.querySelector('.state [data-text]').textContent = i.message || (s.papers ? 'Up to date' : 'No papers yet');
    job.querySelector('[data-counts]').textContent = `${plural(s.papers || 0, 'paper')} and ${plural(s.chunks || 0, 'passage')} can be searched.`;
    dot(job, i.running ? 'warn' : i.last_returncode ? 'err' : 'ok', i.running);
    job.querySelector('[data-start]').disabled = !!i.running;
    const move = s.embedding_migration, up = byId('embedding-upgrade');
    up.hidden = !move || move.phase === 'active';
    if (!up.hidden) {
      up.querySelector('p').textContent = move.phase === 'rolled_back' ? 'The new search index did not pass its checks. The previous one is in use.' : `Preparing search with ${move.model}: ${(move.done || 0).toLocaleString()} of ${(move.total || 0).toLocaleString()} passages. Search keeps working.`;
      Object.assign(up.querySelector('progress'), { max: Math.max(1, move.total || 1), value: move.done || 0 });
    }
    const bulk = i.bulk_import, box = byId('bulk-import');
    box.hidden = !bulk;
    if (bulk) {
      const c = bulk.counts || {}, bad = (c.invalid || 0) + (c.failed || 0);
      box.querySelector('p').textContent = `${bulk.message} ${c.indexed || 0} added, ${plural(c.duplicate || 0, 'duplicate')}, ${bad} not readable, of ${bulk.total}.`;
      Object.assign(box.querySelector('progress'), { max: Math.max(1, bulk.total || 1), value: bulk.phase === 'copying' ? bulk.processed : (c.indexed || 0) + (c.duplicate || 0) + bad });
    }
    return i.running;
  }
  async function summaries() {
    const job = byId('job-summary'), s = await api('/api/rag/summaries/build/status');
    const missing = s.missing || [], left = s.pending || 0;
    job.querySelector('[data-text]').textContent = s.running ? s.message : `${s.available || 0} of ${s.library_total || 0} papers have one` + (s.message && s.message !== 'Idle' ? `. Last run: ${s.message}` : '');
    dot(job, s.running ? 'warn' : s.failed ? 'err' : left ? '' : 'ok', s.running);
    const bar = job.querySelector('progress');
    bar.hidden = !s.running;
    Object.assign(bar, { max: Math.max(1, s.total || 1), value: s.done || 0 });
    job.querySelector('[data-start]').hidden = !!s.running;
    job.querySelector('[data-start]').disabled = !left;
    job.querySelector('[data-stop]').hidden = !s.running;
    job.querySelector('details').hidden = !missing.length;
    job.querySelector('ul').replaceChildren(...missing.map(p => el('li', { textContent: `${p.title || p.paper_id}: ${p.reason}` })));
    return s.running;
  }
  async function repair() {
    const job = byId('job-ocr');
    if (!job) return false;
    const s = await api('/api/rag/reprocess-garbled/status');
    job.querySelector('[data-text]').textContent = s.message === 'Idle' ? 'Not running' : s.message;
    dot(job, s.running ? 'warn' : s.last_returncode ? 'err' : '', s.running);
    job.querySelector('[data-start]').disabled = !!s.running;
    return s.running;
  }
  let timer;
  async function refresh() {
    clearTimeout(timer);
    const busy = await Promise.all([index(), summaries(), repair()].map(p => p.catch(() => false)));
    timer = setTimeout(refresh, document.hidden ? 30000 : busy.some(Boolean) || running ? 3000 : 12000);
  }
  const start = (id, path, button = '[data-start]') => {
    const b = byId(id)?.querySelector(button);
    if (b) b.onclick = async () => { b.disabled = true; try { await api(path, undefined, 'POST'); } catch (error) { report(error); } b.disabled = false; refresh(); };
  };
  start('job-index', '/api/rag/ingest/run');
  start('job-summary', '/api/rag/summaries/build');
  start('job-summary', '/api/rag/summaries/build/stop', '[data-stop]');
  start('job-ocr', '/api/rag/reprocess-garbled');
  document.addEventListener('visibilitychange', () => { if (!document.hidden) refresh(); });
  refresh();
})();
