// The week ahead, grouped by the reader's own calendar.
(async () => {
  const { el, api, toast } = labui;
  const iso = d => new Date(d - d.getTimezoneOffset() * 60000).toISOString().slice(0, 10);
  const now = new Date(), today = iso(now), tomorrow = iso(new Date(now.getFullYear(), now.getMonth(), now.getDate() + 1));
  let items;
  try { items = (await api('/api/dashboard/agenda?today=' + today)).items; } catch { return; }
  if (!items.length) return;
  const short = day => new Date(day + 'T12:00').toLocaleDateString(undefined, { weekday: 'short', day: 'numeric', month: 'short' });
  const KIND = { task: 'Task', experiment: 'Experiment', equipment: 'Equipment' };

  function row(item, showDay) {
    const line = el('div', { className: 'agenda-item ' + item.kind });
    if (item.kind === 'task') line.append(el('button', { type: 'button', ariaLabel: 'Mark done: ' + item.title, title: 'Mark done', onclick: () => finish(line, item) }));
    else line.append(el('i', { ariaHidden: 'true' }));
    const about = [item.kind !== 'task' && KIND[item.kind], item.note, showDay && item.date && short(item.date)].filter(Boolean).join(' · ');
    line.append(el('a', { href: item.href }, item.title, ...(about ? [el('small', { textContent: about })] : [])));
    return line;
  }
  async function finish(line, item) {
    const set = status => api('/api/tasks/' + encodeURIComponent(item.id) + '/status', { status }, 'PATCH');
    const done = line.classList.toggle('done');
    try {
      await set(done ? 'done' : 'todo');
      if (done) toast('Done: ' + item.title, { action: { label: 'Undo', run: () => finish(line, item) } });
    } catch (error) { line.classList.toggle('done', !done); toast(error.message, { kind: 'error' }); }
  }
  const groups = [
    ['Overdue', i => !i.running && i.date && i.date < today, true, 'late'],
    ['Today', i => !i.running && i.date === today],
    ['Running now', i => i.running, true],
    ['Tomorrow', i => i.date === tomorrow],
    ['Next days', i => i.date > tomorrow, true],
    ['High priority, no date', i => !i.date],
  ];
  const used = new Set();
  document.getElementById('agenda-days').replaceChildren(...groups.flatMap(([name, test, showDay, tone]) => {
    const own = items.filter(i => !used.has(i) && test(i));
    own.forEach(i => used.add(i));
    if (!own.length) return [];
    const more = own.length > 6 ? [el('a', { className: 'text-link', href: '/plan?view=list', textContent: `${own.length - 6} more` })] : [];
    return [el('div', {}, el('h3', { className: tone || '', textContent: name }), ...own.slice(0, 6).map(i => row(i, showDay)), ...more)];
  }));
  document.getElementById('agenda').hidden = false;
})();
