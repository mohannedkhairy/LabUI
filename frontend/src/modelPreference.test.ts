import { afterEach, expect, it, vi } from "vitest";
afterEach(() => { vi.unstubAllGlobals(); vi.resetModules(); });
it("never applies a model override to another provider or endpoint", async () => {
  const values = new Map<string, string>();
  vi.stubGlobal("window", { addEventListener: vi.fn() });
  vi.stubGlobal("localStorage", { getItem: (k: string) => values.get(k) ?? null,
    setItem: (k: string, v: string) => values.set(k, v), removeItem: (k: string) => values.delete(k) });
  const prefs = await import("./modelPreference");
  await prefs.setGenerationModel("local-model");
  expect(prefs.generationModelFor("lmstudio")).toBe("local-model");
  expect(prefs.generationModelFor("openai:one")).toBe("");
  await prefs.setGenerationModel("cloud-model", "openai:one");
  expect(prefs.generationModelFor("openai:one")).toBe("cloud-model");
  expect(prefs.generationModelFor("openai:two")).toBe("");
  expect(prefs.generationModelFor("anthropic:one")).toBe("");
  expect(prefs.generationModelFor()).toBe("");
});
it("hydrates provider-scoped overrides from native preferences on a new engine port", async () => {
  vi.stubGlobal("window", { addEventListener: vi.fn(), __LABUI__: { preferences: {
    gen_model: "saved-cloud", gen_provider: "anthropic:fixture",
  } } });
  const prefs = await import("./modelPreference");
  prefs.initializeGenerationModel();
  expect(prefs.generationModelFor("anthropic:fixture")).toBe("saved-cloud");
  expect(prefs.generationModelFor("lmstudio")).toBe("");
});
