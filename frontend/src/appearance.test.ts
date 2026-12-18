import { afterEach, describe, expect, it, vi } from "vitest";
import { defaultAppearance, fonts, palettes, parseAppearance, setAppearance } from "./appearance";

afterEach(() => vi.unstubAllGlobals());
describe("original LabUI appearance preferences", () => {
  it("exposes all six source palettes and font sets", () => {
    expect(Object.keys(palettes)).toEqual(["bench", "sage", "harbor", "plum", "ochre", "graphite"]);
    expect(Object.keys(fonts)).toEqual(["editorial", "system", "classic", "plex", "readable", "modern"]);
  });
  it("validates persisted preferences and safely handles corrupt storage", () => {
    for (const raw of [null, "broken", "null", "[]", '{"palette":"__proto__","font":"constructor","bg":"x","mode":"auto"}'])
      expect(parseAppearance(raw)).toEqual(defaultAppearance);
    expect(parseAppearance('{"palette":"sage","font":"plex","bg":"dots","mode":"light"}'))
      .toEqual({ palette: "sage", font: "plex", bg: "dots", mode: "light" });
  });
  it("applies manual modes independently of the OS and reports persistence failures", async () => {
    const toggle = vi.fn(), setItem = vi.fn();
    const root = { dataset: {}, classList: { toggle }, style: {} };
    vi.stubGlobal("document", { documentElement: root });
    vi.stubGlobal("window", {});
    vi.stubGlobal("localStorage", { setItem });
    vi.stubGlobal("matchMedia", () => ({ matches: true }));
    expect(await setAppearance({ mode: "light", palette: "harbor", font: "modern", bg: "plain" })).toBe(true);
    expect(toggle).toHaveBeenLastCalledWith("dark", false);
    expect(root.dataset).toEqual({ palette: "harbor", font: "modern", bg: "plain" });
    expect(setItem).toHaveBeenCalledWith("labui-desktop-appearance", expect.any(String));
    await setAppearance({ mode: "system" });
    expect(toggle).toHaveBeenLastCalledWith("dark", true);
    vi.stubGlobal("localStorage", { setItem: () => { throw new Error("blocked"); } });
    expect(await setAppearance({ mode: "dark" })).toBe(false);
  });
});
