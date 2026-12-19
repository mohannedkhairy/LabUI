import { afterEach, describe, expect, it, vi } from "vitest";
import { loadNativePreferences, persistNativePreference } from "./nativePreferences";

afterEach(() => vi.unstubAllGlobals());
describe("native preferences independent of ephemeral engine origins", () => {
  it("hydrates from shell storage and serializes writes, not browser ports", async () => {
    const store: { appearance?: unknown; gen_model?: string } = {};
    const invoke = vi.fn(async (command: string, args?: { appearance?: unknown; genModel?: string }) => {
      if (command === "ui_preferences_get") return { ...store };
      if (args?.appearance) store.appearance = args.appearance;
      if (args?.genModel != null) store.gen_model = args.genModel;
    });
    vi.stubGlobal("window", { __TAURI_INTERNALS__: { invoke }, __LABUI__: { token: "fixture" } });
    const appearance = { mode: "dark", palette: "sage", font: "plex", bg: "plain" };
    const results = await Promise.all([
      persistNativePreference("appearance", appearance, false),
      persistNativePreference("genModel", "fixture-chat", false),
    ]);
    expect(results).toEqual([true, true]);
    // Simulate a new webview on another loopback port, with empty browser storage.
    vi.stubGlobal("window", { __TAURI_INTERNALS__: { invoke }, __LABUI__: { token: "new-launch" } });
    await loadNativePreferences();
    expect(window.__LABUI__?.preferences).toEqual({ appearance, gen_model: "fixture-chat" });
    expect(window.__LABUI__?.token).toBe("new-launch");
  });
  it("reports native persistence failure even if browser storage succeeded", async () => {
    vi.stubGlobal("window", { __TAURI_INTERNALS__: { invoke: () => Promise.reject(new Error("disk full")) } });
    expect(await persistNativePreference("genModel", "fixture-chat", true)).toBe(false);
    await loadNativePreferences();
    expect(window.__LABUI__?.preferencesError).toContain("Could not load native");
  });
});
