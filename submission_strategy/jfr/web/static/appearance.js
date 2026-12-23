/* Appearance: mode, theme, font set, background, corners, navigation colour and density.
   The choices live in this browser; _appearance.html applies them before first paint. */
const LS = {
  get(k) { try { return localStorage.getItem(k); } catch (e) { return null; } },
  set(k, v) { try { v == null ? localStorage.removeItem(k) : localStorage.setItem(k, v); } catch (e) {} },
};
const LOOK_DEFAULTS = { mode: 'system', bg: 'plain', corners: 'theme', nav: 'theme', density: 'roomy' };
const LOOK_KEYS = { mode: 'labui-theme', palette: 'labui-look', font: 'labui-type' };
const lookKey = (kind) => LOOK_KEYS[kind] || 'labui-look-' + kind;

function appearanceState() {
  const root = document.documentElement, A = window.LABUI_APPEARANCE;
  const state = { mode: LS.get('labui-theme') || 'system', palette: root.getAttribute('data-palette') || A.defaults.palette,
    font: root.getAttribute('data-font') || A.defaults.font };
  for (const kind of ['bg', 'corners', 'nav', 'density']) state[kind] = root.getAttribute('data-' + kind) || LOOK_DEFAULTS[kind];
  return state;
}
function withTransition(fn) {
  if (document.startViewTransition && !matchMedia('(prefers-reduced-motion: reduce)').matches) {
    // A second choice made during the fade skips the first fade; both choices still apply.
    const t = document.startViewTransition(fn);
    for (const step of [t.ready, t.finished]) step.catch(() => {});
  } else fn();
}
function setAppearance(kind, value) {
  const root = document.documentElement, A = window.LABUI_APPEARANCE;
  if ((kind === 'palette' && !A.palettes[value]) || (kind === 'font' && !A.fonts[value])) return;
  const usual = { ...LOOK_DEFAULTS, ...A.defaults }[kind];
  // Kept at once: the transition below runs a frame later, and leaving the page in between must not lose the choice.
  LS.set(lookKey(kind), value === usual ? null : value);
  withTransition(() => {
    if (kind === 'mode') {
      const dark = value === 'system' ? matchMedia('(prefers-color-scheme: dark)').matches : value === 'dark';
      root.classList.toggle('dark', dark);
      window.dispatchEvent(new CustomEvent('labui-theme-changed', { detail: { theme: dark ? 'dark' : 'light' } }));
    } else if (kind !== 'font' && value === usual) root.removeAttribute('data-' + kind);
    else root.setAttribute('data-' + kind, value);
    markAppearance();
  });
  window.dispatchEvent(new CustomEvent('labui-appearance-changed', { detail: { kind, value } }));
}
function resetAppearance() {
  for (const [kind, value] of Object.entries({ ...LOOK_DEFAULTS, ...window.LABUI_APPEARANCE.defaults })) setAppearance(kind, value);
}
function markAppearance() {
  const state = appearanceState();
  document.querySelectorAll('[data-look]').forEach((b) => {
    const on = state[b.dataset.look] === b.dataset.value;
    b.classList.toggle('on', on);
    b.setAttribute('aria-pressed', on);
  });
  // The browser's own bar takes the colour of the edge it touches: the navigation on phones, the page elsewhere.
  const css = getComputedStyle(document.documentElement), meta = document.querySelector('meta[name="theme-color"]');
  if (meta) meta.content = css.getPropertyValue(matchMedia('(max-width: 767px)').matches ? '--nav' : '--ground').trim();
}
document.addEventListener('click', (e) => {
  const b = e.target.closest('[data-look]');
  if (b) setAppearance(b.dataset.look, b.dataset.value);
  else if (e.target.closest('[data-look-reset]')) resetAppearance();
});
function toggleTheme() {
  setAppearance('mode', document.documentElement.classList.contains('dark') ? 'light' : 'dark');
}
matchMedia('(prefers-color-scheme: dark)').addEventListener('change', (e) => {
  if (LS.get('labui-theme')) return;
  document.documentElement.classList.toggle('dark', e.matches);
  markAppearance();
});
markAppearance();
