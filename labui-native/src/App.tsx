import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";

type Paper = {
  id: number;
  title: string;
  file_name: string;
  path: string;
  pages: number;
  text_chars: number;
  status: "ok" | "no_text" | "error";
  error: string | null;
  added_at: string;
};

export default function App() {
  const [papers, setPapers] = useState<Paper[]>([]);
  const [dragging, setDragging] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const refresh = useCallback(async () => {
    setPapers(await invoke<Paper[]>("list_papers"));
  }, []);

  const importPaths = useCallback(
    async (paths: string[]) => {
      setBusy(true);
      try {
        const added = await invoke<Paper[]>("import_pdfs", { paths });
        const failed = added.filter((p) => p.status === "error").length;
        setMessage(
          added.length === 0
            ? "No new PDFs (non-PDF files and duplicates are skipped)."
            : `Added ${added.length} PDF(s)${failed ? `, ${failed} failed to read` : ""}.`,
        );
        await refresh();
      } catch (e) {
        setMessage(`Import failed: ${String(e)}`);
      } finally {
        setBusy(false);
      }
    },
    [refresh],
  );

  useEffect(() => {
    refresh().catch((e) => setMessage(`Could not load library: ${String(e)}`));
    const unlisten = getCurrentWebview().onDragDropEvent((event) => {
      if (event.payload.type === "over" || event.payload.type === "enter") setDragging(true);
      if (event.payload.type === "leave") setDragging(false);
      if (event.payload.type === "drop") {
        setDragging(false);
        importPaths(event.payload.paths);
      }
    });
    return () => {
      unlisten.then((f) => f());
    };
  }, [refresh, importPaths]);

  async function remove(id: number) {
    await invoke("delete_paper", { id });
    await refresh();
  }

  return (
    <main style={{ fontFamily: "system-ui", padding: 24, maxWidth: 960, margin: "0 auto" }}>
      <h1>LabUI</h1>

      <div
        style={{
          border: `2px dashed ${dragging ? "#0d6e6e" : "#999"}`,
          borderRadius: 12,
          padding: 24,
          textAlign: "center",
          background: dragging ? "#e6f4f4" : "transparent",
        }}
      >
        {busy ? "Importing…" : "Drop PDF files here to add them to the library"}
      </div>

      {message && <p style={{ marginTop: 12 }}>{message}</p>}

      <h2 style={{ marginTop: 24 }}>Library ({papers.length})</h2>
      {papers.length === 0 && <p>No papers yet.</p>}
      <table style={{ width: "100%", borderCollapse: "collapse" }}>
        <thead>
          <tr style={{ textAlign: "left", borderBottom: "1px solid #ccc" }}>
            <th>Title</th>
            <th>Pages</th>
            <th>Status</th>
            <th />
          </tr>
        </thead>
        <tbody>
          {papers.map((p) => (
            <tr key={p.id} style={{ borderBottom: "1px solid #eee", verticalAlign: "top" }}>
              <td>
                <div>{p.title}</div>
                <small style={{ color: "#666" }}>{p.file_name}</small>
              </td>
              <td>{p.pages}</td>
              <td>
                {p.status === "ok" && `${p.text_chars.toLocaleString()} chars`}
                {p.status === "no_text" && (
                  <span style={{ color: "#a06000" }}>no text layer (scanned?)</span>
                )}
                {p.status === "error" && (
                  <span style={{ color: "crimson" }}>error: {p.error}</span>
                )}
              </td>
              <td>
                <button onClick={() => remove(p.id)}>Remove</button>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </main>
  );
}
