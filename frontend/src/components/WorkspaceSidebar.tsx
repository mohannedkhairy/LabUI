import { useEffect, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { NAV, type Workspace } from "../navigation";
import type { FollowLink } from "../pages/DashboardPage";
import ModuleIcon from "./ModuleIcon";

// Main categories remain in the header; only the active category's tools live
// here. On small windows this becomes a left drawer, never another top tab row.
export default function WorkspaceSidebar({
  workspace, activeLabel, compact, open, follow, onClose, status,
}: {
  workspace: Workspace | "Dashboard";
  status?: ReactNode;
  activeLabel: string;
  compact: boolean;
  open: boolean;
  follow: FollowLink;
  onClose: () => void;
}) {
  const root = useRef<HTMLElement>(null);
  const items = workspace === "Dashboard" ? [{ label: "Dashboard", href: "/" }] : NAV[workspace];
  const [collapsed, setCollapsed] = useState(() => {
    try { return localStorage.getItem("labui-sidebar-collapsed") === "true"; } catch { return false; }
  });
  const rail = !compact && collapsed;
  const toggleLabel = rail ? "Open sidebar" : "Collapse sidebar";
  function toggleSidebar() {
    setCollapsed(!collapsed);
    try { localStorage.setItem("labui-sidebar-collapsed", String(!collapsed)); } catch { /* Session only. */ }
  }
  useEffect(() => {
    if (compact && open) {
      const active = root.current?.querySelector<HTMLElement>('a[aria-current="page"]');
      (active ?? root.current?.querySelector<HTMLElement>("a"))?.focus();
    }
  }, [compact, open, workspace]);
  function keyboard(event: KeyboardEvent<HTMLElement>) {
    if (!compact || !open) return;
    if (event.key === "Escape") { event.preventDefault(); onClose(); return; }
    if (event.key !== "Tab") return;
    const controls = root.current?.querySelectorAll<HTMLElement>("button, a[href]");
    if (!controls?.length) return;
    const first = controls[0], last = controls[controls.length - 1];
    if (event.shiftKey && document.activeElement === first) { event.preventDefault(); last.focus(); }
    else if (!event.shiftKey && document.activeElement === last) { event.preventDefault(); first.focus(); }
  }
  return <>
    {compact && open && <button className="bench-tools-backdrop" aria-label="Close workspace navigation" tabIndex={-1} onClick={onClose} />}
    <aside id="workspace-tools" ref={root} className="bench-sidebar module-sidebar" data-collapsed={rail} hidden={compact && !open}
      role={compact && open ? "dialog" : undefined} aria-modal={compact && open ? true : undefined}
      aria-labelledby="workspace-tools-heading" onKeyDown={keyboard}>
      <div className="bench-brand">
        {compact && <button type="button" className="bench-tools-close" aria-label="Close workspace tools" onClick={onClose}><ModuleIcon name="Collapse sidebar" /></button>}
        <a className="module-brand" href="/" onClick={e => follow(e, "/")} aria-label="LabUI home" title="LabUI">
          <span className="module-brand-mark"><ModuleIcon name="LabUI" size={18} /></span>
          {!rail && <span>LabUI<small>Research Workbench</small></span>}
        </a>
      </div>
      <h2 id="workspace-tools-heading" className={rail ? "sr-only" : "module-group"}>{workspace}</h2>
      <nav id="workspace-links" aria-label={`${workspace} navigation`} className="bench-navigation module-list">
        {items.map((item) => <a className="module-row" key={item.href} href={item.href} onClick={(e) => follow(e, item.href)}
          title={rail ? item.label : undefined} aria-current={activeLabel === item.label ? "page" : undefined}>
          <ModuleIcon name={item.href} /><span className={rail ? "sr-only" : undefined}>{item.label}</span>
        </a>)}
      </nav>
      {!compact && <div className="bench-sidebar-footer module-footer">
        <a className="module-row" href="/settings" title="Settings" onClick={e => follow(e, "/settings")}>
          <ModuleIcon name="/settings" /><span className={rail ? "sr-only" : undefined}>Settings</span>
        </a>
        {status && <div className="module-status">{status}</div>}
        <button className="module-row module-collapse" type="button" title={toggleLabel} aria-label={toggleLabel} aria-controls="workspace-links"
          aria-expanded={!rail} onClick={toggleSidebar}><ModuleIcon name={toggleLabel} />{!rail && "Collapse"}</button>
      </div>}
    </aside>
  </>;
}
