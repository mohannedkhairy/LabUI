// Paper details, summary and metadata correction, shared by chat, search and the library.
(() => {
  const { el, api, toast } = window.labui;
  const doc = id => '/research/paper/' + encodeURIComponent(id) + '/view';
  const button = (text, onclick, className = 'toolbar-btn') => el('button', { type: 'button', className, textContent: text, onclick });
  const link = (text, href, className = 'toolbar-btn') => el('a', { className, textContent: text, href });
  const failed = error => toast(error.message, { kind: 'error' });

  function reference(paper) {
    return [paper.journal, paper.volume, paper.pages && 'pp. ' + paper.pages, paper.year].filter(Boolean).join(' · ');
  }

  // ── Details ────────────────────────────────────────────────────────────
  // `head` keeps the library's own controls (folder) next to the shared content.
  async function show(root, id, { onChange, onRemoved, head } = {}) {
    root.dataset.paper = id;
    const current = () => root.dataset.paper === id;
    root.replaceChildren(el('p', { className: 'help-text', textContent: 'Loading…' }));
    let paper;
    try { paper = await api('/api/rag/paper?id=' + encodeURIComponent(id)); }
    catch (error) { if (current()) root.replaceChildren(el('p', { className: 'help-text', textContent: error.message })); return; }
    if (!current()) return;

    const again = () => { show(root, id, { onChange, onRemoved, head }); onChange?.(id); };
    const actions = el('div', { className: 'paper-actions' });
    if (paper.pdf_available) actions.append(link('Read PDF', doc(id), 'toolbar-btn btn-signal'), link('Review & annotate', '/review?paper_id=' + encodeURIComponent(id)));
    actions.append(link('Ask about it', '/research/chat?paper_id=' + encodeURIComponent(id)), button('Edit details', () => edit(root, id, again)), button('Move to trash', () => remove(id, paper, onRemoved), 'toolbar-btn btn-danger'));
    const facts = el('p', { className: 'help-text' }, reference(paper) || 'No journal or year recorded.');
    if (paper.doi) {
      const doi = el('a', { textContent: 'doi:' + paper.doi, href: 'https://doi.org/' + encodeURI(paper.doi), target: '_blank', rel: 'noopener noreferrer', className: 'paper-doi' });
      facts.append(el('br'), doi);
    }
    const summary = el('div', { className: 'md-body paper-text' });
    const parts = [el('h2', { className: 'paper-title', textContent: paper.title || id }), el('p', { className: 'paper-authors', textContent: paper.authors || 'Author not recorded' }), facts, actions];
    if (head) parts.push(head);
    parts.push(el('h3', { className: 'eyebrow', textContent: 'Summary' }), summary);
    if (paper.abstract) parts.push(el('h3', { className: 'eyebrow', textContent: 'Abstract' }), el('p', { className: 'paper-text', textContent: paper.abstract }));
    if (paper.sections?.length) {
      const list = el('ul', { className: 'paper-sections' });
      for (const s of paper.sections) {
        const row = el('li', {}, el('span', { textContent: s.name || 'Text' }));
        if (s.page_start) row.append(paper.pdf_available ? link('p. ' + s.page_start, doc(id) + '?page=' + s.page_start, 'paper-doi') : el('span', { textContent: 'p. ' + s.page_start }));
        list.append(row);
      }
      parts.push(el('details', {}, el('summary', { textContent: labui.plural(paper.sections.length, 'section') }), list));
    }
    root.replaceChildren(...parts);
    showSummary(summary, id, paper.summary);
  }

  async function remove(id, paper, onRemoved) {
    if (!await labui.ask('Its PDF, clips and index entries go with it. You can restore it from Paper trash on the search page.',
      { title: 'Move this paper to the trash?', confirm: 'Move to trash', danger: true })) return;
    const url = '/api/rag/trash/papers/' + encodeURIComponent(id);
    try { await api(url, undefined, 'POST'); } catch (error) { failed(error); return; }
    document.getElementById('paper-sheet').close();
    onRemoved?.(id);
    toast('Moved to the trash: ' + (paper.title || id), { seconds: 12, action: { label: 'Undo', run: async () => {
      try { await api(url + '/restore', undefined, 'POST'); toast('Restored', { kind: 'ok' }); onRemoved?.(id); } catch (error) { failed(error); }
    } } });
  }

  function showSummary(root, id, text) {
    if (text) {
      root.innerHTML = renderMarkdown(text);
      root.append(button('Write it again', () => write(true), 'text-link'));
      return;
    }
    root.replaceChildren(el('p', { className: 'help-text', textContent: 'No summary yet.' }), button('Write a summary', () => write(false)));
    async function write(force) {
      root.replaceChildren(el('p', { className: 'help-text' }, el('span', { className: 'spinner' }), ' Reading the paper. This can take a minute.'));
      try {
        const data = await api('/api/rag/paper/summarize?id=' + encodeURIComponent(id) + (force ? '&force=true' : ''), undefined, 'POST');
        showSummary(root, id, data.summary);
      } catch (error) { failed(error); showSummary(root, id, text); }
    }
  }

  // ── Editing ────────────────────────────────────────────────────────────
  const FIELDS = [['title', 'Title', 'area'], ['authors', 'Authors, separated by semicolons', 'area'], ['year', 'Year', 'number'],
    ['journal', 'Journal'], ['volume', 'Volume'], ['issue', 'Issue'], ['pages', 'Pages'], ['doi', 'DOI'], ['publisher', 'Publisher'],
    ['url', 'Web address'], ['abstract', 'Abstract', 'area']];

  async function edit(root, id, done) {
    let paper;
    try { paper = await api('/api/rag/paper/' + encodeURIComponent(id) + '/metadata'); } catch (error) { failed(error); return; }
    const form = el('form', { className: 'paper-form', autocomplete: 'off' });
    for (const [name, label, kind] of FIELDS) {
      const input = kind === 'area' ? el('textarea', { rows: name === 'abstract' ? 6 : 2 }) : el('input', { type: 'text', inputMode: kind === 'number' ? 'numeric' : 'text' });
      Object.assign(input, { name, className: 'field', value: paper[name] ?? '', required: name === 'title' });
      const row = el('label', { className: 'form-field' }, el('span', { textContent: label }), input);
      if (kind === 'area' || name === 'journal' || name === 'url') row.classList.add('full');
      form.append(row);
    }
    const matches = el('div', { className: 'paper-matches full' });
    const find = button('Look up on Crossref', lookup);
    const save = el('button', { type: 'submit', className: 'toolbar-btn btn-signal', textContent: 'Save details' });
    const query = el('input', { type: 'search', className: 'field', placeholder: 'DOI or title. Leave blank to use this paper’s own.', ariaLabel: 'DOI or title to look up' });
    query.onkeydown = e => { if (e.key === 'Enter') { e.preventDefault(); lookup(); } };
    form.prepend(el('div', { className: 'paper-lookup full' }, query, find), matches);
    form.append(el('p', { className: 'help-text full', textContent: 'Your corrections are kept when papers are indexed again. The citation key does not change.' }),
      el('div', { className: 'sheet-foot full' }, button('Cancel', done), save));
    root.replaceChildren(el('h2', { className: 'paper-title', textContent: 'Edit details' }), form);

    async function lookup() {
      find.disabled = true;
      matches.replaceChildren(el('p', { className: 'help-text', textContent: 'Searching Crossref…' }));
      try {
        const data = await api('/api/rag/paper/' + encodeURIComponent(id) + '/metadata/lookup?q=' + encodeURIComponent(query.value.trim()));
        matches.replaceChildren(...(data.matches.length ? data.matches.map(match) : [el('p', { className: 'help-text', textContent: 'Crossref has no matching record.' })]));
      } catch (error) { matches.replaceChildren(el('p', { className: 'help-text', textContent: error.message })); }
      finally { find.disabled = false; }
    }
    function match(record) {
      const use = button('Use this', () => {
        for (const [name] of FIELDS) if (record[name]) form.elements[name].value = record[name];
        matches.replaceChildren(el('p', { className: 'help-text', textContent: 'Filled in below. Check the details, then save.' }));
      });
      return el('div', { className: 'paper-match' }, el('div', {}, el('strong', { textContent: record.title }),
        el('span', { className: 'help-text', textContent: [record.authors.split('; ').slice(0, 3).join('; '), reference(record), record.exact ? 'title matches' : 'title differs'].filter(Boolean).join(' · ') })), use);
    }
    form.onsubmit = async e => {
      e.preventDefault();
      const body = { base_revision: paper.metadata_revision };
      for (const [name] of FIELDS) body[name] = form.elements[name].value.trim();
      if (body.year && !/^\d{4}$/.test(body.year)) { toast('Enter the year as four digits.', { kind: 'error' }); return; }
      body.year = body.year ? Number(body.year) : null;
      save.disabled = true;
      try {
        const result = await api('/api/rag/paper/' + encodeURIComponent(id) + '/metadata', body, 'PUT');
        toast(result.message, { kind: 'ok' });
        done();
      } catch (error) { failed(error); save.disabled = false; }
    };
  }

  function open(id, options) {
    const dialog = document.getElementById('paper-sheet');
    show(document.getElementById('paper-sheet-body'), id, options);
    labui.openSheet(dialog);
    dialog.scrollTop = 0;
  }
  window.labuiPaper = { open, show, reference };
})();
