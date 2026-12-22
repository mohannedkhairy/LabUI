/* Settings → AI providers and models. Keys are sent once and never read back. */
(() => {
  const ROLES = [
    ['chat', 'Chat and writing', 'Answers questions, drafts and revises text.', 'Off'],
    ['background', 'Background work', 'Paper summaries, research memory and findings. A cheaper model is usually enough.', 'Same as chat'],
    ['embedding', 'Paper search', 'An embedding model finds passages by meaning. Without one, search matches keywords.', 'Keywords only'],
    ['rerank', 'Search ranking', 'Optional. A reranking model puts the most relevant passages first.', 'Off'],
  ];
  const KIND = { chat: 'chat', background: 'chat', embedding: 'embedding', rerank: 'rerank' };
  const cards = document.getElementById('ai-providers');
  const form = document.getElementById('ai-roles');
  const status = document.getElementById('ai-status');
  let state, dirty = false;

  function el(tag, props = {}, ...children) {
    const node = Object.assign(document.createElement(tag), props);
    node.append(...children.filter(child => child != null));
    return node;
  }
  function say(message, error = false) {
    status.textContent = message;
    status.dataset.error = String(error);
  }
  async function call(path, method = 'GET', body) {
    let response;
    try {
      response = await fetch('/api/settings/ai' + path, {
        method, headers: body ? { 'Content-Type': 'application/json' } : {},
        body: body ? JSON.stringify(body) : undefined,
      });
    } catch { throw new Error('LabUI could not be reached. Check your connection and try again.'); }
    const data = await response.json().catch(() => ({}));
    if (response.ok) return data;
    const error = new Error(typeof data.detail === 'string' ? data.detail
      : response.status === 403 ? 'LabUI refused the request. Open LabUI at its own HTTPS address and try again.' : 'The change was not saved. Check the fields and try again.');
    error.detail = data.detail;
    throw error;
  }
  async function busy(button, label, action) {
    const text = button.textContent;
    button.disabled = true;
    button.textContent = label;
    say('');
    try { await action(); } catch (error) { say(error.message, true); }
    button.disabled = false;
    button.textContent = text;
  }
  function changed(data, message) {
    state = data;
    dirty = false;
    renderProviders();
    renderRoles();
    say(message);
    if (window.refreshStatus) window.refreshStatus();
  }

  function providerCard(provider) {
    const connected = Boolean(provider.key_source);
    const key = el('input', { className: 'field', type: 'password', autocomplete: 'off', spellcheck: false,
      placeholder: connected ? 'Saved. Enter a new key to replace it' : 'Paste your API key' });
    let base = null, baseField = null;
    if (provider.base_url_editable) {
      const regions = Object.entries(provider.endpoints);
      base = el('input', { className: 'field', type: 'url', value: provider.base_url, placeholder: 'https://api.example.com/v1' });
      const parts = [el('label', {}, 'API address', base)];
      if (regions.length) {
        const region = el('select', { className: 'field' },
          ...regions.map(([name, url]) => el('option', { value: url, textContent: name })),
          el('option', { value: '', textContent: 'Workspace address' }));
        region.value = regions.some(([, url]) => url === provider.base_url) ? provider.base_url : '';
        parts[0].hidden = region.value !== '';
        region.onchange = () => {
          parts[0].hidden = region.value !== '';
          base.value = region.value;
          if (!region.value) base.focus();
        };
        parts.unshift(el('label', {}, 'Region of the key', region));
      }
      baseField = el('div', { className: 'space-y-2' }, ...parts);
    }
    const save = el('button', { type: 'submit', className: 'toolbar-btn btn-signal', textContent: connected ? 'Save' : 'Connect' });
    const remove = provider.key_source === 'saved'
      ? el('button', { type: 'button', className: 'toolbar-btn', textContent: 'Remove key' }) : null;
    if (remove) remove.onclick = async () => {
      if (!await labui.ask('Tasks that use it will stop.', { title: `Remove the ${provider.label} key?`, confirm: 'Remove key', danger: true })) return;
      busy(remove, 'Removing…', async () => changed(await call('/providers/' + provider.id, 'DELETE'), `${provider.label} key removed.`));
    };
    const card = el('form', { className: 'tile ai-card' },
      el('header', {}, el('h3', { textContent: provider.label }),
        el('span', { className: 'chip' + (connected ? ' chip-success' : ''), textContent: connected ? 'Key saved' : 'Not connected' })),
      el('p', { className: 'ai-help', textContent: provider.about }),
      provider.key_source === 'environment'
        ? el('p', { className: 'ai-help', textContent: `Using ${provider.environment_variable} from the server. A key saved here takes its place.` }) : null,
      baseField, el('label', {}, 'API key', key),
      el('div', { className: 'ai-actions' }, save, remove,
        provider.keys_url ? el('a', { href: provider.keys_url, target: '_blank', rel: 'noopener noreferrer', textContent: 'Get a key ↗' }) : null));
    card.onsubmit = event => {
      event.preventDefault();
      busy(save, 'Saving…', async () => {
        const data = await call('/providers/' + provider.id, 'PUT', { api_key: key.value, base_url: base ? base.value : '' });
        key.value = '';
        changed(data, `${provider.label} saved. Check the models below, then use Test.`);
      });
    };
    return card;
  }
  function renderProviders() {
    const order = [...state.providers].sort((a, b) => Boolean(b.key_source) - Boolean(a.key_source));   // connected accounts first
    cards.replaceChildren(...order.map(providerCard));
  }

  function renderRoles() {
    const connected = state.providers.filter(provider => provider.key_source);
    form.hidden = false;
    const fields = {};
    const automatic = el('input', { type: 'checkbox', checked: state.automatic });
    const rowsOf = ROLES.map(([name, title, help, none]) => {
      const kind = KIND[name], chosen = state.roles[name];
      const able = state.providers.filter(p => p.supports.includes(kind) && (p.key_source || p.id === chosen.provider));
      const provider = el('select', { className: 'field' }, el('option', { value: '', textContent: none }),
        ...able.map(p => el('option', { value: p.id, textContent: p.label + (p.key_source ? '' : ' (no key)') })));
      provider.value = chosen.provider;
      const list = el('datalist', { id: 'ai-models-' + name });
      const model = el('input', { className: 'field', value: chosen.model, placeholder: 'Model ID', autocomplete: 'off', spellcheck: false });
      model.setAttribute('list', list.id);
      const test = el('button', { type: 'button', className: 'toolbar-btn', textContent: 'Test' });
      let request = 0;
      const suggest = async () => {
        const id = provider.value, current = ++request;
        model.disabled = !id;
        test.disabled = !state.ready[name] || (name === 'background' && !id);
        const info = state.providers.find(p => p.id === id);
        const show = names => list.replaceChildren(...[...new Set(names)].map(value => el('option', { value })));
        show(info ? info.suggestions[kind] : []);
        if (!info || !info.key_source) return;
        try {
          const found = (await call(`/providers/${id}/models?kind=${kind}`)).models;
          if (current === request) show([...info.suggestions[kind].filter(m => found.includes(m)), ...found]);
        } catch { /* The suggestions stay, and any model ID can be typed. */ }
      };
      provider.onchange = () => {
        const info = state.providers.find(p => p.id === provider.value);
        model.value = info ? info.suggestions[kind][0] || '' : '';
        suggest();
      };
      test.onclick = () => {
        if (dirty) { say('Save the models first, then test them.', true); return; }
        busy(test, 'Testing…', async () => say((await call('/test/' + name, 'POST')).message));
      };
      fields[name] = { provider, model };
      suggest();
      provider.setAttribute('aria-label', title + ' provider');
      model.setAttribute('aria-label', title + ' model');
      return el('div', { className: 'ai-role' },
        el('div', {}, el('h3', { textContent: title }), el('p', { className: 'ai-help', textContent: help })),
        el('label', {}, 'Provider', provider), el('label', {}, 'Model', model, list), test);
    });
    const save = el('button', { type: 'submit', className: 'toolbar-btn btn-signal', textContent: 'Save models', disabled: !connected.length });
    form.replaceChildren(...rowsOf, el('div', { className: 'ai-role-foot' },
      el('label', {}, automatic, el('span', { textContent: 'Summarize new papers and save findings from chats automatically. This uses the background model and adds to your provider bill.' })), save));
    form.oninput = () => { dirty = true; };
    form.onsubmit = event => {
      event.preventDefault();
      busy(save, 'Saving…', async () => {
        const body = { automatic: automatic.checked, roles: Object.fromEntries(Object.entries(fields)
          .map(([name, f]) => [name, { provider: f.provider.value, model: f.provider.value ? f.model.value.trim() : '' }])) };
        let data;
        try { data = await call('/roles', 'PUT', body); } catch (error) {
          if (!error.detail || error.detail.code !== 'replace_vectors') throw error;
          const count = error.detail.passages.toLocaleString();
          if (!await labui.ask(`A different search model has to read your library again: ${count} passages, charged by the provider. Keyword search works meanwhile.`, { title: 'Change the search model?', confirm: 'Change it' })) {
            say('Nothing was changed.');
            return;
          }
          data = await call('/roles', 'PUT', { ...body, replace_vectors: true });
        }
        changed(data, 'Models saved.');
      });
    };
  }

  call('').then(data => { state = data; renderProviders(); renderRoles(); })
    .catch(error => { cards.replaceChildren(); say(error.message, true); });
})();
