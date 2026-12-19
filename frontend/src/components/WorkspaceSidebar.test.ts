import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { NAV, WORKSPACES } from "../navigation";
import WorkspaceSidebar from "./WorkspaceSidebar";

describe("workspace tools on the left", () => {
  it("shows only the active category's tools and preserves labels, links and active state", () => {
    for (const workspace of WORKSPACES) {
      const html = renderToStaticMarkup(createElement(WorkspaceSidebar, {
        workspace, activeLabel: NAV[workspace][1].label, compact: false, open: false,
        follow: () => {}, onClose: () => {},
      }));
      expect(html).toContain('<aside id="workspace-tools" class="bench-sidebar module-sidebar"');
      expect(html).toContain('#flask-conical"');
      expect(html).not.toContain('hidden=""');
      expect(html).not.toContain('role="dialog"');
      const nav = html.split("<nav ")[1].split("</nav>")[0];
      expect(nav.match(/class="module-icon"[^>]*aria-hidden="true"/g)).toHaveLength(NAV[workspace].length);
      expect(nav).toContain('#home"');
      expect(html).toContain('#settings"');
      expect(html).toContain('#panel-left-close"');
      for (const item of NAV[workspace]) {
        expect(html).toContain(`href="${item.href.replaceAll("&", "&amp;")}"`);
        expect(html).toContain(item.label.replaceAll("&", "&amp;"));
      }
      expect(html.match(/aria-current="page"/g)?.length).toBe(1);
      for (const other of WORKSPACES.filter((w) => w !== workspace))
        for (const item of NAV[other]) expect(html).not.toContain(`href="${item.href.replaceAll("&", "&amp;")}"`);
    }
  });
  it("hides small-window tools until opened and gives the open drawer modal semantics", () => {
    const props = { workspace: "Lab" as const, activeLabel: "Tasks", compact: true,
      follow: () => {}, onClose: () => {} };
    const closed = renderToStaticMarkup(createElement(WorkspaceSidebar, { ...props, open: false }));
    expect(closed).toContain('hidden=""');
    expect(closed).not.toContain('aria-modal="true"');
    const open = renderToStaticMarkup(createElement(WorkspaceSidebar, { ...props, open: true }));
    expect(open).not.toContain('hidden=""');
    expect(open).toContain('role="dialog" aria-modal="true"');
    expect(open).toContain('aria-label="Close workspace tools"');
    expect(open).toContain('aria-label="Close workspace navigation" tabindex="-1"');
  });
});
