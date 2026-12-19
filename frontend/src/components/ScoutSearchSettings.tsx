import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { api, put } from "../api";
import { NAVIGATION_REQUEST } from "../lib/navigationGuard";

interface SearchSettings { search_terms: string[]; defaults: string[]; editable: boolean }

export default function ScoutSearchSettings() {
  const client = useQueryClient();
  const settings = useQuery({ queryKey: ["scout-settings"], queryFn: () => api<SearchSettings>("/scout/settings") });
  const [text, setText] = useState("");
  const [dirty, setDirty] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  useEffect(() => { if (settings.data && !dirty) setText(settings.data.search_terms.join("\n")); }, [settings.data, dirty]);
  useEffect(() => {
    if (!dirty && !busy) return;
    const leave = (event: Event) => { if (busy || !window.confirm("Discard unsaved scout search terms?")) event.preventDefault(); };
    const unload = (event: BeforeUnloadEvent) => event.preventDefault();
    window.addEventListener(NAVIGATION_REQUEST, leave);
    window.addEventListener("beforeunload", unload);
    return () => { window.removeEventListener(NAVIGATION_REQUEST, leave); window.removeEventListener("beforeunload", unload); };
  }, [dirty, busy]);
  return <section className="settings-section space-y-3" aria-labelledby="scout-settings-heading">
    <h2 id="scout-settings-heading">Scout search terms</h2>
    <p className="settings-muted text-sm">Search phrases used by Crossref, Europe PMC and arXiv. Saving changes future scans only; it does not start a scan, change scheduling, or remove previously discovered papers.</p>
    {settings.isPending && <p role="status">Loading scout settings…</p>}
    {settings.isError && <p role="alert">{settings.error.message}</p>}
    {settings.data && <form className="space-y-3" onSubmit={async (event) => {
      event.preventDefault(); setBusy(true); setError(""); setNotice("");
      try {
        const result = await put<SearchSettings>("/scout/settings", { search_terms: text.split(/\r?\n/).map((s) => s.trim()).filter(Boolean) });
        client.setQueryData(["scout-settings"], result);
        setText(result.search_terms.join("\n")); setDirty(false);
        setNotice("Search terms saved. The next scan will use them; any active scan keeps its original terms.");
      } catch (e) { setError(e instanceof Error ? e.message : String(e)); }
      finally { setBusy(false); }
    }}>
      {!settings.data.editable && <p className="settings-muted text-xs">Read-only workspace. Search terms and reports can be viewed but not changed.</p>}
      <fieldset disabled={!settings.data.editable || busy} className="space-y-3 disabled:opacity-60">
        <label className="block text-sm">One search phrase per line
          <textarea aria-label="Scout search terms" rows={5} className="settings-field mt-1 font-mono text-sm" value={text}
            onChange={(event) => { setText(event.target.value); setDirty(true); setNotice(""); }} />
        </label>
        <p className="settings-muted text-xs">Use 1–12 literal phrases, up to 120 characters each. No wildcards, quotes or query syntax. Custom phrases must match a whole word or phrase in the title/abstract; add spelling and plural variants as needed. The original default terms retain the nanobubble-specific matching rules.</p>
        <div className="flex flex-wrap gap-2 text-xs">
          <button className="settings-button" type="submit" disabled={!dirty}>{busy ? "Saving…" : "Save scout terms"}</button>
          <button className="settings-button" type="button" onClick={() => { setText(settings.data!.defaults.join("\n")); setDirty(true); setNotice(""); }}>Restore default terms</button>
          <button className="settings-button" type="button" disabled={!dirty} onClick={() => { setText(settings.data!.search_terms.join("\n")); setDirty(false); setError(""); setNotice("Unsaved scout changes discarded."); }}>Discard scout changes</button>
        </div>
      </fieldset>
    </form>}
    {error && <p role="alert" style={{ color: "var(--danger)" }}>{error}</p>}
    {notice && <p role="status">{notice}</p>}
  </section>;
}
