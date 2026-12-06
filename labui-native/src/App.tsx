import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";

// Smoke-test IPC: the Rust side answers with the app version and data directory.
type AppInfo = { version: string; dataDir: string };

export default function App() {
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    invoke<AppInfo>("app_info")
      .then(setInfo)
      .catch((e) => setError(String(e)));
  }, []);

  return (
    <main style={{ fontFamily: "system-ui", padding: 24 }}>
      <h1>LabUI (native)</h1>
      {info && <p>Version {info.version} · data: {info.dataDir}</p>}
      {error && <p style={{ color: "crimson" }}>IPC error: {error}</p>}
      {!info && !error && <p>Connecting to Rust backend…</p>}
    </main>
  );
}
