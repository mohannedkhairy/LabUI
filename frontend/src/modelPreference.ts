import { useSyncExternalStore } from "react";
import { persistNativePreference } from "./nativePreferences";

const key = "labui-desktop-gen-model";
const listeners = new Set<() => void>();
let selected = "";
let scope = "lmstudio";
if (typeof window !== "undefined") {
  try { selected = localStorage.getItem(key) || ""; scope = localStorage.getItem(`${key}-provider`) || "lmstudio"; } catch { /* private storage */ }
}
export function initializeGenerationModel() {
  if (window.__LABUI__?.preferences) {
    selected = window.__LABUI__.preferences.gen_model || "";
    scope = window.__LABUI__.preferences.gen_provider || "lmstudio";
  }
}
export function generationModelFor(providerScope?: string) {
  return providerScope && providerScope === scope ? selected : "";
}
export function setGenerationModel(model: string, providerScope = "lmstudio") {
  selected = model;
  scope = providerScope;
  let persisted = true;
  try {
    if (model) localStorage.setItem(key, model); else localStorage.removeItem(key);
    localStorage.setItem(`${key}-provider`, scope);
  } catch { persisted = false; }
  listeners.forEach((f) => f());
  return persistNativePreference("generation", { genModel: model, genProvider: scope }, persisted);
}
export function useGenerationModel(providerScope?: string) {
  const snapshot = () => generationModelFor(providerScope);
  return useSyncExternalStore((f) => { listeners.add(f); return () => { listeners.delete(f); }; }, snapshot, snapshot);
}
if (typeof window !== "undefined") window.addEventListener("storage", (event) => {
  if (event.key === key || event.key === `${key}-provider` || event.key === null) {
    try { selected = localStorage.getItem(key) || ""; scope = localStorage.getItem(`${key}-provider`) || "lmstudio"; } catch { selected = ""; }
    listeners.forEach((f) => f());
  }
});
