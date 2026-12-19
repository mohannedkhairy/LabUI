import { useSyncExternalStore } from "react";
import reference from "./reference/appearance.json";
import { persistNativePreference } from "./nativePreferences";

export const palettes = reference.palettes;
export const fonts = reference.fonts;
export interface Appearance {
  mode: "light" | "dark" | "system";
  palette: keyof typeof palettes;
  font: keyof typeof fonts;
  bg: "grid" | "dots" | "plain";
}
export const defaultAppearance: Appearance = { mode: "system", palette: "bench", font: "editorial", bg: "grid" };
// Separate keys even when a developer runs both editions on the same origin.
const key = "labui-desktop-appearance";
export function parseAppearance(raw: string | null): Appearance {
  try {
    const saved = JSON.parse(raw || "{}");
    return {
      mode: ["light", "dark", "system"].includes(saved?.mode) ? saved.mode : "system",
      palette: Object.hasOwn(palettes, saved?.palette) ? saved.palette : "bench",
      font: Object.hasOwn(fonts, saved?.font) ? saved.font : "editorial",
      bg: ["grid", "dots", "plain"].includes(saved?.bg) ? saved.bg : "grid",
    };
  } catch { return { ...defaultAppearance }; }
}
function read() {
  if (typeof window === "undefined") return { ...defaultAppearance };
  if (window.__LABUI__?.preferences) return parseAppearance(JSON.stringify(window.__LABUI__.preferences.appearance));
  try { return parseAppearance(localStorage.getItem(key)); } catch { return { ...defaultAppearance }; }
}
let state = read();
const listeners = new Set<() => void>();
function apply() {
  const root = document.documentElement;
  root.dataset.palette = state.palette;
  root.dataset.font = state.font;
  root.dataset.bg = state.bg;
  const dark = state.mode === "dark" || state.mode === "system" && matchMedia("(prefers-color-scheme: dark)").matches;
  root.classList.toggle("dark", dark);
  root.style.colorScheme = dark ? "dark" : "light";
}
export function initializeAppearance() {
  state = read();
  apply();
  matchMedia("(prefers-color-scheme: dark)").addEventListener("change", apply);
  window.addEventListener("storage", (event) => {
    if (event.key === key || event.key === null) {
      state = read(); apply(); listeners.forEach((f) => f());
    }
  });
}
export function setAppearance(change: Partial<Appearance>) {
  state = parseAppearance(JSON.stringify({ ...state, ...change }));
  let persisted = true;
  try { localStorage.setItem(key, JSON.stringify(state)); } catch { persisted = false; }
  apply();
  listeners.forEach((f) => f());
  return persistNativePreference("appearance", state, persisted);
}
export function useAppearance() {
  return useSyncExternalStore((f) => { listeners.add(f); return () => { listeners.delete(f); }; }, () => state);
}
