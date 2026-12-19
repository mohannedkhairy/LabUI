(() => {
  const collapse = document.getElementById('sidebar-collapse');
  if (collapse) {
    const root = document.documentElement;
    const sync = () => {
      const collapsed = root.classList.contains('sidebar-collapsed');
      collapse.setAttribute('aria-expanded', String(!collapsed));
      collapse.title = collapsed ? 'Open sidebar' : 'Collapse sidebar';
      collapse.setAttribute('aria-label', collapse.title);
    };
    sync();
    collapse.addEventListener('click', () => {
      const collapsed = root.classList.toggle('sidebar-collapsed');
      sync();
      try { localStorage.setItem('labui-sidebar-collapsed', String(collapsed)); } catch {}
    });
  }
})();
