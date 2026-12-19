import { useEffect, useRef, type KeyboardEvent } from "react";
import { NAV, type Workspace } from "../navigation";
import type { FollowLink } from "../pages/DashboardPage";

// Main categories remain in the header; only the active category's tools live
// here. On small windows this becomes a left drawer, never another top tab row.
export default function WorkspaceSidebar({
  workspace, activeLabel, compact, open, follow, onClose,
}: {
  workspace: Workspace;
  activeLabel: string;
  compact: boolean;
  open: boolean;
  follow: FollowLink;
  onClose: () => void;
}) {
  const root = useRef<HTMLElement>(null);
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
    <aside id="workspace-tools" ref={root} className="bench-sidebar" hidden={compact && !open}
      role={compact && open ? "dialog" : undefined} aria-modal={compact && open ? true : undefined}
      aria-labelledby="workspace-tools-heading" onKeyDown={keyboard}>
      <div className="bench-sidebar-heading">
        <h2 id="workspace-tools-heading">{workspace}</h2>
        {compact && <button type="button" className="bench-tools-close" aria-label="Close workspace tools" onClick={onClose}>×</button>}
      </div>
      <nav aria-label={`${workspace} navigation`} className="bench-navigation">
        {NAV[workspace].map((item) => <a key={item.href} href={item.href} onClick={(e) => follow(e, item.href)}
          aria-current={activeLabel === item.label ? "page" : undefined}>{item.label}</a>)}
      </nav>
    </aside>
  </>;
}
