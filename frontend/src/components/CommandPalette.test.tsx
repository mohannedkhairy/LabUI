import { QueryClient, QueryClientProvider, QueryObserver } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import { NAV, resolveRoute } from "../navigation";
import CommandPalette, { commands, recordOptions, recordSearchPath } from "./CommandPalette";

afterEach(() => vi.unstubAllGlobals());

describe("global command palette", () => {
  it("lists all workspace tools, names overviews and resolves all navigation commands", () => {
    const all = commands("", true);
    const destinations = all.flatMap(c => "href" in c ? [c.href] : []);
    for (const item of Object.values(NAV).flat()) expect(destinations).toContain(item.href);
    for (const href of destinations) expect(resolveRoute(href).page, href).not.toBe("missing");
    expect(commands("overview", true).map(c => c.label)).toEqual([
      "Lab overview", "Research & AI overview", "Writing & Publishing overview",
    ]);
    expect(resolveRoute("/equipment/eq_1")).toEqual({ workspace: "Lab", page: "equipment", label: "Equipment inventory" });
    expect(commands("phrase bank", false)[0]).toMatchObject({ href: "/research/style?tab=phrases" });
    expect(commands("manuscript evidence", false)[0]).toMatchObject({ href: "/lab" });
    for (const href of ["/lab", "/lab?ms=study", "/lab?ms_id=study"])
      expect(resolveRoute(href)).toEqual({ page:"evidence", workspace:"Research & AI", label:"Manuscript evidence" });
  });

  it("only offers creation actions when writable and searches appearance descriptions", () => {
    expect(commands("new ", false).filter(c => c.tag === "action")).toHaveLength(0);
    expect(commands("new ", true).filter(c => c.tag === "action").map(c => c.label)).toEqual(["New writing project", "New task", "New experiment"]);
    expect(commands("", true).some(c => c.tag === "look")).toBe(false);
    expect(commands("MOSS GREEN", false)[0]).toMatchObject({ change: { palette: "sage" } });
    expect(commands("fonts:", true)).toHaveLength(6);
    expect(commands("theme:", true)).toHaveLength(6);
    expect(commands("background:", true)).toHaveLength(3);
    expect(commands("mode:", true)).toHaveLength(3);
  });

  it("validates and encodes literal queries and uses the current workspace", () => {
    for (const q of [" ", " a ", "🔥", "a".repeat(121)]) expect(recordSearchPath(q, "Lab")).toBeNull();
    expect(recordSearchPath("  50%_ &  ", "Writing & Publishing")).toBe("/workspaces/search?q=50%25_+%26&limit=12&workspace=writing");
    expect(recordSearchPath("test", "Research & AI")).toContain("workspace=research");
  });

  it("cancels old requests on the next keystroke and ignores late responses", async () => {
    vi.stubGlobal("window", { __LABUI__: { token: "fixture" } });
    let finish!: (r: Response) => void;
    const fetch = vi.fn().mockReturnValueOnce(new Promise<Response>(resolve => { finish = resolve; }))
      .mockResolvedValueOnce(new Response(JSON.stringify({ items: [{ label: "New result" }] })));
    vi.stubGlobal("fetch", fetch);
    const client = new QueryClient();
    const a = recordSearchPath("old", "Lab"), b = recordSearchPath("new", "Lab");
    const observer = new QueryObserver(client, recordOptions(a, null));
    const stop = observer.subscribe(() => {});
    expect(fetch).not.toHaveBeenCalled();
    observer.setOptions(recordOptions(a, a));
    expect(fetch.mock.calls[0][1].headers.Authorization).toBe("Bearer fixture");
    observer.setOptions(recordOptions(b, a));
    expect(fetch.mock.calls[0][1].signal.aborted).toBe(true);
    expect(observer.getCurrentResult().data).toBeUndefined();
    observer.setOptions(recordOptions(b, b));
    await vi.waitFor(() => expect(observer.getCurrentResult().data?.items[0].label).toBe("New result"));
    finish(new Response(JSON.stringify({ items: [{ label: "Late result" }] })));
    await new Promise(resolve => setTimeout(resolve, 5));
    expect(observer.getCurrentResult().data?.items[0].label).toBe("New result");
    stop();
    client.clear();
  });

  it("associates the focused search field with the selected option", () => {
    const client = new QueryClient();
    const html = renderToStaticMarkup(<QueryClientProvider client={client}>
      <CommandPalette workspace="Lab" close={() => {}} navigate={() => {}} />
    </QueryClientProvider>);
    expect(html).toContain('aria-activedescendant="cmdk-0"');
    expect(html).toContain('id="cmdk-0" role="option" aria-selected="true"');
    expect(html).toContain('id="cmdk-list" role="listbox"');
    expect(html).not.toContain("New experiment");
    client.clear();
  });
});
