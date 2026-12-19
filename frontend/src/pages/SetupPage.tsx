import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

interface SetupState {
  adopted: boolean;
  data_dir: string;
  data_dir_default: string;
  existing_data_dir_default: string;
  lm_studio_url: string;
  python_active: boolean;
  minimize_to_tray: boolean;
  autostart: boolean;
}

// A clean independent app is the default. Existing-library adoption is an
// explicit optional compatibility path, never an automatic migration.
export default function SetupPage() {
  const [state, setState] = useState<SetupState | null>(null);
  const [dataDir, setDataDir] = useState("");
  const [stopPython, setStopPython] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    invoke<SetupState>("setup_state")
      .then((s) => {
        setState(s);
        setDataDir(s.existing_data_dir_default || "");
      })
      .catch((e) => setError(String(e)));
  }, []);

  const adopt = async () => {
    setBusy(true);
    setError("");
    try {
      await invoke("setup_adopt", { dataDir, stopPython });
    } catch (e) {
      setError(String(e));
      setBusy(false);
    }
  };
  const startFresh = async () => {
    setBusy(true); setError("");
    try { await invoke("setup_new"); }
    catch (e) { setError(String(e)); setBusy(false); }
  };

  return (
    <div className="mx-auto max-w-xl p-8">
      <h1 className="text-2xl font-semibold tracking-tight">Welcome to LabUI</h1>
      <p className="mt-2 text-sm text-neutral-500">
        A fresh, independent workspace on this machine. No papers, conversations,
        manuscripts, or lab records are copied from the web edition.
      </p>
      <section className="mt-6 rounded-xl border border-neutral-200 p-5 dark:border-neutral-800">
        <h2 className="font-medium">Start fresh</h2>
        <p className="mt-2 text-sm text-neutral-500">Your desktop data is stored separately. The web app can keep running, and you can add your own papers and records here.</p>
        {state && <p className="mt-3 break-all font-mono text-xs text-neutral-500">{state.data_dir_default}</p>}
        <button onClick={startFresh} disabled={busy || !state}
          className="mt-4 rounded-lg bg-blue-600 px-4 py-2 text-sm font-medium text-white disabled:opacity-50">
          {busy ? "Starting…" : "Start fresh"}
        </button>
      </section>
      <details className="mt-6 text-sm">
        <summary className="cursor-pointer text-neutral-500">Advanced: open an existing library instead</summary>
      <label className="mt-4 block text-sm font-medium" htmlFor="existing-library">Existing library data directory</label>
      <input
        id="existing-library"
        className="mt-1 w-full rounded-lg border border-neutral-300 bg-transparent px-3 py-2 text-sm dark:border-neutral-700"
        value={dataDir}
        onChange={(e) => setDataDir(e.target.value)}
        placeholder="/path/to/labui-data"
      />
      <p className="mt-1 text-xs text-neutral-500">
        Optional compatibility mode. This opens that library in place; it is not
        needed for a new desktop workspace.
      </p>

      {state?.lm_studio_url && (
        <p className="mt-4 text-xs text-neutral-500">
          Default local model server: <code>{state.lm_studio_url}</code>
        </p>
      )}

      {state?.python_active && (
        <label className="mt-4 flex items-start gap-2 text-sm">
          <input
            type="checkbox"
            className="mt-0.5"
            checked={stopPython}
            onChange={(e) => setStopPython(e.target.checked)}
          />
          <span>
            Stop the hosted Python service (<code>systemctl --user stop labui</code>)
            and make this app the single writer for that existing library. Leave
            unchecked to view it read-only. This is not needed with Start fresh.
          </span>
        </label>
      )}

      <button onClick={adopt} disabled={busy || !dataDir}
        className="mt-5 rounded-lg border border-neutral-300 px-4 py-2 text-sm disabled:opacity-50 dark:border-neutral-700">
        Open existing library
      </button>
      </details>
      {error && (
        <p className="mt-4 rounded-lg border border-red-300 bg-red-50 p-3 text-sm text-red-700 dark:border-red-900 dark:bg-red-950 dark:text-red-300">
          {error}
        </p>
      )}

    </div>
  );
}
