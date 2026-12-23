// Settings → usage, backup and this device.
(() => {
  const { el, api, toast, ask, plural } = labui;
  const byId = id => document.getElementById(id);
  const size = b => b < 1e6 ? Math.max(1, Math.round(b / 1e3)) + ' KB' : b < 1e9 ? (b / 1e6).toFixed(1) + ' MB' : (b / 1e9).toFixed(2) + ' GB';
  const whole = n => n.toLocaleString();
  const JOB = { chat: 'Chat and writing', background: 'Background work', embedding: 'Paper search', rerank: 'Search ranking' };

  // ── Usage ───────────────────────────────────────────────────────────────
  async function usage(days = 30) {
    const root = byId('ai-usage');
    if (!root) return;
    let data;
    try { data = await api('/api/settings/ai/usage?days=' + days); }
    catch (error) { root.replaceChildren(el('p', { className: 'ai-help', textContent: error.message })); return; }
    const range = el('select', { className: 'field', ariaLabel: 'Period' }, ...[[7, 'Last 7 days'], [30, 'Last 30 days'], [90, 'Last 90 days']].map(([v, t]) => el('option', { value: v, textContent: t, selected: v === days })));
    range.onchange = () => usage(Number(range.value));
    if (!data.models.length) { root.replaceChildren(el('div', { className: 'usage-head' }, el('span', { textContent: 'No AI requests in this period.' }), range)); return; }
    const sum = key => data.models.reduce((n, m) => n + (m[key] || 0), 0);
    const figure = (value, label) => el('div', {}, el('strong', { textContent: value }), el('span', { textContent: label }));
    const costs = data.models.filter(m => m.cost != null);
    const known = new Map(data.daily.map(d => [d.day, d]));
    const list = Array.from({ length: days }, (_, i) => {   // days without requests count too
      const d = new Date(data.since + 'T12:00'); d.setDate(d.getDate() + i);
      const day = [d.getFullYear(), String(d.getMonth() + 1).padStart(2, '0'), String(d.getDate()).padStart(2, '0')].join('-');
      return { date: d, ...(known.get(day) || { requests: 0, input: 0, output: 0 }) };
    });
    const top = Math.max(...list.map(d => d.input + d.output), 1);
    const label = d => d.toLocaleDateString(undefined, { day: 'numeric', month: 'short' });
    const detail = el('output', { textContent: 'Tokens per day' });
    const bars = el('div', { className: 'usage-days', role: 'group', ariaLabel: 'Tokens per day' }, ...list.map(d => {
      const total = d.input + d.output, text = `${label(d.date)}: ${whole(total)} tokens, ${plural(d.requests, 'request')}`;
      const show = () => { detail.textContent = text; }, hide = () => { detail.textContent = 'Tokens per day'; };
      const bar = el('i', { className: total ? '' : 'none' });
      bar.style.height = (total ? Math.max(3, total / top * 100) : 1) + '%';
      return el('button', { type: 'button', ariaLabel: text, onmouseenter: show, onfocus: show, onclick: show, onmouseleave: hide, onblur: hide }, bar);
    }));
    const cell = (text, number) => el('td', { className: number ? 'n' : '', textContent: text });
    const rows = data.models.map(m => el('tr', {}, el('td', {}, m.model, el('small', { textContent: `${m.provider} · ${JOB[m.job] || m.job}` })),
      cell(whole(m.requests), true), cell(whole(m.input), true), cell(whole(m.output), true), ...(costs.length ? [cell(m.cost == null ? '–' : '$' + m.cost.toFixed(m.cost < 1 ? 4 : 2), true)] : [])));
    root.replaceChildren(
      el('div', { className: 'usage-head' }, figure(whole(sum('requests')), sum('requests') === 1 ? 'request' : 'requests'), figure(whole(sum('input')), 'tokens sent'), figure(whole(sum('output')), 'tokens written'),
        ...(costs.length ? [figure('$' + sum('cost').toFixed(2), costs.length < data.models.length ? 'reported by some models' : 'reported cost')] : []), range),
      bars, el('div', { className: 'usage-axis' }, el('span', { textContent: label(list[0].date) }), detail, el('span', { textContent: 'Today' })),
      el('div', { className: 'usage-table' }, el('table', {}, el('thead', {}, el('tr', {}, el('th', { textContent: 'Model' }), ...['Requests', 'Sent', 'Written', ...(costs.length ? ['Cost'] : [])].map(t => el('th', { className: 'n', textContent: t })))), el('tbody', {}, ...rows))));
  }
  usage();

  // ── Backup ──────────────────────────────────────────────────────────────
  async function info() {
    if (!byId('backup')) return;
    try {
      const d = await api('/api/backup/info');
      byId('backup-size').textContent = `Records: ${size(d.records_bytes)}. PDFs: ${size(d.papers_bytes)}. Free space on the server: ${size(d.free_bytes)}.`;
      byId('backup-copies').replaceChildren(...(d.safety_copies.length ? [el('h3', { textContent: 'Copies made before a restore' }), ...d.safety_copies.map(c => {
        const [, y, m, day, h, min] = c.name.match(/(\d{4})(\d\d)(\d\d)-(\d\d)(\d\d)/);
        return el('p', { className: 'ai-help' }, el('a', { className: 'text-link', href: '/api/backup/safety/' + c.name, textContent: `${y}-${m}-${day} ${h}:${min}` }), ` · ${size(c.bytes)}, without PDFs`);
      })] : []));
    } catch (error) { byId('backup-size').textContent = error.message; }
  }
  info();
  if (byId('backup')) {
    const input = byId('backup-file'), choose = byId('backup-choose'), bar = byId('backup-progress');
    choose.onclick = () => input.click();
    input.onchange = async () => {
      const file = input.files[0];
      input.value = '';
      if (!file || !await ask(`${file.name} (${size(file.size)}) will replace the present records. Close other LabUI windows first, so that they do not save old text over it.`, { title: 'Restore this backup?', confirm: 'Restore', danger: true })) return;
      choose.disabled = true; bar.hidden = false; bar.value = 0;
      const request = new XMLHttpRequest(), form = new FormData();   // fetch() reports no upload progress
      form.append('file', file);
      const end = message => { choose.disabled = false; bar.hidden = true; toast(message, { kind: 'error' }); };
      request.upload.onprogress = e => { if (e.lengthComputable) bar.value = e.loaded / e.total; };
      request.upload.onload = () => { bar.removeAttribute('value'); choose.textContent = 'Restoring…'; };
      request.onerror = () => { choose.textContent = 'Choose a backup file'; end('The upload was interrupted. Nothing was changed.'); };
      request.onload = () => {
        choose.textContent = 'Choose a backup file';
        let data = {};
        try { data = JSON.parse(request.responseText); } catch {}
        if (request.status !== 200) { end(typeof data.detail === 'string' ? data.detail : `The restore failed (HTTP ${request.status}).`); return; }
        choose.disabled = false; bar.hidden = true;
        toast(`Restored ${plural(data.files, 'file')}.`, { kind: 'ok', seconds: 0, action: { label: 'Reload', run: () => location.reload() } });
        info();
      };
      request.open('POST', '/api/backup/restore');
      request.send(form);
    };
  }

  // ── Install ─────────────────────────────────────────────────────────────
  addEventListener('beforeinstallprompt', event => {
    event.preventDefault();
    const button = byId('install');
    if (!button) return;
    button.hidden = false;
    button.onclick = async () => { await event.prompt(); button.hidden = true; };
  });
})();
