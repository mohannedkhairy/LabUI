// Shared behaviour of every page: messages, requests, quick add and shortcuts.
(() => {
  const el = (tag, props = {}, ...children) => {
    const node = Object.assign(document.createElement(tag), props);
    node.append(...children);
    return node;
  };

  // ── Messages ─────────────────────────────────────────────────────────────
  let shelf;
  function toast(message, { kind = '', action, seconds } = {}) {
    if (!shelf) {
      shelf = el('div', { id: 'labui-toasts' });
      shelf.setAttribute('role', 'status');
      shelf.setAttribute('aria-live', 'polite');
      document.body.append(shelf);
    }
    const item = el('div', { className: 'labui-toast ' + kind }, el('span', { textContent: String(message) }));
    if (action) {
      const button = action.href ? el('a', { href: action.href }) : el('button', { type: 'button', onclick() { item.remove(); action.run(); } });
      button.textContent = action.label;
      item.append(button);
    }
    item.append(el('button', { type: 'button', textContent: '✕', ariaLabel: 'Dismiss', onclick: () => item.remove() }));
    shelf.append(item);
    while (shelf.children.length > 4) shelf.firstChild.remove();
    if (seconds !== 0) setTimeout(() => item.remove(), (seconds || (kind === 'error' ? 9 : 5)) * 1000);
    return item;
  }
  // Older pages report problems with alert(), which blocks the page.
  window.alert = message => { toast(message, { kind: 'error' }); };

  // ── Requests ─────────────────────────────────────────────────────────────
  // A session ends after 30 days or a password change. Say so once instead of
  // letting every panel fail with its own message; the open page is kept.
  const send = window.fetch;
  let signedOut = false;
  window.fetch = async (...args) => {
    const response = await send(...args);
    if (response.status === 401 && !signedOut && window.LABUI_HOSTED && new URL(response.url).origin === location.origin) {
      signedOut = true;
      toast('You have been signed out. Copy any unsaved text before you sign in again.', {
        kind: 'error', seconds: 0,
        action: { label: 'Sign in', href: '/login?next=' + encodeURIComponent(location.pathname + location.search) } });
    }
    return response;
  };
  async function api(path, body, method = body === undefined ? 'GET' : 'POST') {
    const response = await fetch(path, body === undefined ? { method } :
      { method, headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
    const text = await response.text();
    let data = null;
    try { data = text ? JSON.parse(text) : null; } catch {}
    if (!response.ok) {
      const detail = data?.detail ?? data?.error;
      const error = new Error(Array.isArray(detail) ? detail.map(d => d.msg).join(' ') :
        typeof detail === 'string' ? detail : detail?.message || `The request failed (HTTP ${response.status}).`);
      error.status = response.status;
      error.detail = detail;
      throw error;
    }
    return data;
  }

  // ── Dialogs ──────────────────────────────────────────────────────────────
  function openSheet(dialog) {
    if (!dialog.open) dialog.showModal();
    return dialog;
  }
  document.addEventListener('click', e => {
    if (e.target.matches?.('dialog.sheet')) {   // the backdrop belongs to the dialog element
      const box = e.target.getBoundingClientRect();
      if (e.clientX < box.left || e.clientX > box.right || e.clientY < box.top || e.clientY > box.bottom) e.target.close();
    }
    const close = e.target.closest?.('[data-close]');
    if (close) close.closest('dialog')?.close();
  });
  function ask(message, { title = 'Are you sure?', confirm = 'Continue', cancel = 'Cancel', danger = false } = {}) {
    return new Promise(resolve => {
      const yes = el('button', { type: 'button', className: 'toolbar-btn ' + (danger ? 'btn-danger' : 'btn-signal'), textContent: confirm });
      const no = el('button', { type: 'button', className: 'toolbar-btn', textContent: cancel });
      const dialog = el('dialog', { className: 'sheet' },
        el('div', { className: 'sheet-head' }, el('h2', { textContent: title })),
        el('div', { className: 'sheet-body' }, el('p', { className: 'help-text', textContent: message, style: 'white-space:pre-line' }),
          el('div', { className: 'sheet-foot' }, no, yes)));
      let answer = false;
      yes.onclick = () => { answer = true; dialog.close(); };
      no.onclick = () => dialog.close();
      dialog.onclose = () => { dialog.remove(); resolve(answer); };
      document.body.append(dialog);
      openSheet(dialog);
      (danger ? no : yes).focus();
    });
  }

  // Ask for a line or a passage of text. Resolves to null when cancelled.
  function askText(message, { title, value = '', placeholder = '', confirm = 'Save', multiline = false, optional = false } = {}) {
    return new Promise(resolve => {
      const input = el(multiline ? 'textarea' : 'input', { className: 'field', value, placeholder, ariaLabel: title, ...(multiline ? { rows: 6 } : { autocomplete: 'off' }) });
      const form = el('form', { className: 'sheet-body' }, ...(message ? [el('p', { className: 'help-text', textContent: message })] : []), input,
        el('div', { className: 'sheet-foot' }, el('button', { type: 'button', className: 'toolbar-btn', textContent: 'Cancel', onclick: () => dialog.close() }),
          el('button', { type: 'submit', className: 'toolbar-btn btn-signal', textContent: confirm })));
      const dialog = el('dialog', { className: 'sheet' }, el('div', { className: 'sheet-head' }, el('h2', { textContent: title })), form);
      let answer = null;
      form.onsubmit = e => { e.preventDefault(); if (!input.value.trim() && !optional) return input.focus(); answer = input.value.trim(); dialog.close(); };
      dialog.onclose = () => { dialog.remove(); resolve(answer); };
      document.body.append(dialog);
      openSheet(dialog);
      input.focus();
      if (!multiline) input.select();
    });
  }

  // ── Quick add ────────────────────────────────────────────────────────────
  const add = document.getElementById('quick-add');
  const day = offset => { const d = new Date(); d.setDate(d.getDate() + offset); return new Date(d - d.getTimezoneOffset() * 60000).toISOString().slice(0, 10); };
  function setKind(kind) {
    add.dataset.kind = kind;
    add.querySelectorAll('[data-kind-choice]').forEach(b => { b.classList.toggle('on', b.dataset.kindChoice === kind); b.setAttribute('aria-pressed', b.dataset.kindChoice === kind); });
    add.querySelectorAll('[data-for]').forEach(n => { n.hidden = !n.dataset.for.split(' ').includes(kind); });
    add.querySelector('[name=title]').placeholder = { task: 'What needs doing?', experiment: 'What will you test?', note: 'Title of the note' }[kind];
  }
  function quickAdd(kind = 'task') {
    if (!add) return;
    setKind(kind);
    openSheet(add);
    add.querySelector('[name=title]').focus();
  }
  if (add) {
    add.querySelectorAll('[data-kind-choice]').forEach(b => { b.onclick = () => setKind(b.dataset.kindChoice); });
    add.querySelectorAll('[data-day]').forEach(b => { b.onclick = () => { add.querySelector('[name=date]').value = b.dataset.day === '' ? '' : day(Number(b.dataset.day)); }; });
    add.querySelector('form').onsubmit = async e => {
      e.preventDefault();
      const form = e.target, kind = add.dataset.kind, title = form.title.value.trim(), text = form.text.value.trim();
      if (!title) return;
      const save = form.querySelector('[type=submit]');
      save.disabled = true;
      try {
        let href;
        if (kind === 'note') {
          const note = await api('/api/rag/notes', { title, content: text });
          href = '/research/notes?open=' + encodeURIComponent(note.id);
        } else if (kind === 'task') {
          const task = await api('/api/tasks', { title, description_md: text || null, due_date: form.date.value || null, status: 'todo', priority: form.priority.value });
          href = '/plan?open=task:' + encodeURIComponent(task.id);
        } else {
          const experiment = await api('/api/experiments', { name: title, objective: text || null, scheduled_for: form.date.value || null, status: 'planned' });
          href = '/plan?open=experiment:' + encodeURIComponent(experiment.id);
        }
        form.reset();
        add.close();
        toast({ task: 'Task added', experiment: 'Experiment added', note: 'Note saved' }[kind], { kind: 'ok', action: { label: 'Open', href } });
        window.dispatchEvent(new CustomEvent('labui-added', { detail: { kind } }));
      } catch (error) { toast('Could not save: ' + error.message, { kind: 'error' }); }
      finally { save.disabled = false; }
    };
  }

  // ── Keyboard shortcuts ───────────────────────────────────────────────────
  const GO = { d: '/dashboard', p: '/plan', c: '/research/chat', l: '/library', n: '/research/notes', w: '/write', m: '/manuscripts', s: '/settings' };
  let leader = 0;
  document.addEventListener('keydown', e => {
    if (e.defaultPrevented || e.ctrlKey || e.metaKey || e.altKey || e.repeat) return;
    if (e.target.closest?.('input, textarea, select, [contenteditable=true], .CodeMirror') || document.querySelector('dialog[open], #cmdk.open')) return;
    const key = e.key.toLowerCase();
    if (leader && Date.now() - leader < 1200 && GO[key]) { leader = 0; e.preventDefault(); location.href = GO[key]; return; }
    leader = 0;
    if (key === 'g') leader = Date.now();
    else if (key === '/') { e.preventDefault(); window.cmdkOpen(); }
    else if (key === 'q') { e.preventDefault(); quickAdd(); }
    else if (e.key === '?') { const help = document.getElementById('shortcut-help'); if (help) { e.preventDefault(); openSheet(help); } }
  });

  const plural = (n, one, many = one + 's') => `${Number(n || 0).toLocaleString()} ${Number(n) === 1 ? one : many}`;
  window.labui = { toast, api, ask, askText, quickAdd, openSheet, plural, el };
})();
