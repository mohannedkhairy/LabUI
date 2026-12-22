import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useQuery } from "@tanstack/react-query";
import { api, type ReadyResponse } from "../api";
import { ErrorNote } from "../components/labForm";
import AppearanceSettings from "../components/AppearanceSettings";
import ModelSettings from "../components/ModelSettings";
import GenerationSettings from "../components/GenerationSettings";
import ScoutSearchSettings from "../components/ScoutSearchSettings";

interface Update { configured: boolean; version?: string | null; notes?: string; message?: string }
export default function SettingsPage() {
  const desktop = !!window.__TAURI_INTERNALS__;
  const ready = useQuery({ queryKey: ["ready"], queryFn: () => api<ReadyResponse>("/ready") });
  const [tray, setTray] = useState(true);
  const [autostart, setAutostart] = useState(false);
  const [loaded, setLoaded] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [update, setUpdate] = useState<Update | null>(null);
  useEffect(() => {
    if (!desktop) return;
    invoke<{ minimize_to_tray: boolean; autostart: boolean }>("setup_state").then((s) => {
      setTray(s.minimize_to_tray); setAutostart(s.autostart); setLoaded(true);
    }).catch((e) => setError(String(e)));
  }, [desktop]);
  const act = async (fn: () => Promise<void>) => {
    setBusy(true); setError(""); setNotice("");
    try { await fn(); } catch (e) { setError(String(e)); } finally { setBusy(false); }
  };
  return <div className="h-full overflow-y-auto p-4 sm:p-6"><div className="mx-auto max-w-3xl space-y-4">
    <h1 className="text-3xl">Settings</h1>
    {window.__LABUI__?.preferencesError && <p role="alert">{window.__LABUI__.preferencesError}</p>}
    <AppearanceSettings />
    {ready.data?.subscription && <section className="settings-section space-y-2"><h2>Subscription</h2>
      <p>Your plan includes a private library and hosted AI. Indexing PDFs sends passages to Altare for embeddings.</p>
      <a className="settings-button inline-block" href="/account">Manage account and billing</a>
    </section>}
    <GenerationSettings hosted={ready.data?.subscription} />
    <ScoutSearchSettings />
    {!ready.data?.subscription && <ModelSettings />}
    {ready.data && !ready.data.subscription && <section className="rounded-xl border border-neutral-200 p-4 text-sm dark:border-neutral-800">
      <h2 className="font-medium">{ready.data.standalone ? "Independent desktop workspace" : "Existing library"}</h2>
      <p className="mt-1 text-neutral-500">{ready.data.standalone
        ? "Stored separately from the web edition. No previous library or records are imported automatically."
        : "This app is viewing the explicitly selected existing library."}</p>
      <p className="mt-2 break-all font-mono text-xs text-neutral-500">{ready.data.data_dir}</p>
    </section>}
    {ready.data?.subscription ? null : !desktop ? <p className="text-sm text-neutral-500">Tray, autostart, and signed updates are available in the desktop app, not server-mode browsers.</p> : <>
      <ErrorNote>{error}</ErrorNote>
      {notice && <p role="status" className="text-sm text-emerald-600">{notice}</p>}
      <section className="settings-section space-y-3 text-sm">
        <h2>Desktop</h2>
        <label className="flex items-center gap-2"><input type="checkbox" disabled={!loaded || busy} checked={tray} onChange={(e) => setTray(e.target.checked)} />Keep running in the tray when the window closes</label>
        <label className="flex items-center gap-2"><input type="checkbox" disabled={!loaded || busy} checked={autostart} onChange={(e) => setAutostart(e.target.checked)} />Launch at login</label>
        <button disabled={!loaded || busy} onClick={() => act(async () => {
          await invoke("settings_set", { minimizeToTray: tray, autostart }); setNotice("Settings saved.");
        })} className="rounded-lg bg-blue-600 px-3 py-2 text-white disabled:opacity-50">Save settings</button>
      </section>
      <section className="rounded-xl border border-neutral-200 p-4 text-sm dark:border-neutral-800">
        <h2 className="font-medium">Signed updates</h2>
        <p className="mt-1 text-neutral-500">Downloads are verified against the release signing key. Nothing installs automatically.</p>
        <button disabled={busy} className="mt-3 rounded-lg border border-neutral-300 px-3 py-2 disabled:opacity-50 dark:border-neutral-700"
          onClick={() => act(async () => {
            const u = await invoke<Update>("update_check"); setUpdate(u);
            setNotice(u.message || (u.version ? `Version ${u.version} is available.` : "You're up to date."));
          })}>Check for updates</button>
        {update?.version && <>
          {update.notes && <p className="mt-3 whitespace-pre-wrap text-neutral-500">{update.notes}</p>}
          <p className="mt-3 text-amber-600 dark:text-amber-400">Save your work before installing. Restart LabUI after installation.</p>
          <button disabled={busy} className="mt-2 rounded-lg bg-blue-600 px-3 py-2 text-white disabled:opacity-50"
            onClick={() => act(async () => {
              await invoke("update_install", { version: update.version }); setUpdate(null); setNotice("Update installed. Quit and reopen LabUI to use it.");
            })}>Download and install {update.version}</button>
        </>}
      </section>
    </>}
  </div></div>;
}
