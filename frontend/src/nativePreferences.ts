import { invoke } from "@tauri-apps/api/core";

// Native loopback ports change on every launch: browser storage alone cannot
// persist a desktop preference across restarts. Shell storage is independent of
// both the web app and whichever library is opened.
export async function loadNativePreferences() {
  if (!window.__TAURI_INTERNALS__) return;
  window.__LABUI__ ??= {};
  try {
    window.__LABUI__.preferences = await invoke("ui_preferences_get");
  } catch {
    window.__LABUI__.preferencesError = "Could not load native appearance/model preferences. Reopen the latest desktop build; changes may only last for this session.";
  }
}
let queue = Promise.resolve(true);
export function persistNativePreference(kind: "appearance" | "genModel" | "generation", value: unknown, localSaved: boolean): Promise<boolean> {
  if (!window.__TAURI_INTERNALS__) return Promise.resolve(localSaved);
  // Serialize quick consecutive choices so an older one cannot land last.
  queue = queue.then(async () => {
    try { await invoke("ui_preferences_set", kind === "generation" ? value as Record<string, string> : { [kind]: value }); return true; }
    catch { return false; }
  });
  return queue;
}
