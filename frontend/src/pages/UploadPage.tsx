// Add papers — port of research_upload.html. A paper import is deliberately
// separate from a chat attachment: PDFs are saved into the library's papers
// directory, then the indexer parses and embeds them locally.
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import PaperSummaries from "../components/PaperSummaries";
import { useQueryClient } from "@tanstack/react-query";
import { authHeaders, post } from "../api";
import type { FollowLink } from "./DashboardPage";

interface IngestFile {
  filename: string;
  status: string;
  error?: string | null;
}

export interface IngestStatus {
  running: boolean;
  operation: string;
  stopping: boolean;
  retry_files: string[];
  message: string;
  indexed: number;
  skipped: number;
  failed: number;
  total_papers: number;
  total: number;
  completed: number;
  stage: string;
  current_file?: string | null;
  last_returncode?: number | null;
  files?: IngestFile[];
  papers: number;
  chunks: number;
  papers_dir: string;
  auto_index_interval_seconds: number;
  allow_writes: boolean;
  parsing_models: { layout_installed: boolean; ocr_installed: boolean };
}

interface UploadResult {
  filename: string;
  ok: boolean;
  saved_as?: string;
  bytes?: number;
  error?: string;
}

interface UploadResponse {
  uploaded: number;
  failed: number;
  results: UploadResult[];
  papers_dir: string;
  auto_index_interval_seconds: number;
}

type QueueStatus = "queued" | "uploading" | "done" | "failed";
interface QueueItem {
  id: number;
  file: File;
  status: QueueStatus;
  percent: number;
  error: string | null;
  savedAs: string | null;
}

interface Entry {
  isFile: boolean;
  isDirectory: boolean;
  file?: (ok: (file: File) => void, fail?: (error: unknown) => void) => void;
  createReader?: () => {
    readEntries: (ok: (entries: Entry[]) => void, fail?: (error: unknown) => void) => void;
  };
}

const humanSize = (bytes: number) =>
  bytes < 1024 * 1024 ? `${Math.max(1, Math.round(bytes / 1024))} KB` : `${(bytes / 1024 / 1024).toFixed(1)} MB`;

const isPdf = (file: File) => file.name.toLowerCase().endsWith(".pdf") || file.type === "application/pdf";

export type MaintenanceMode = "scan" | "ocr" | "rebuild" | "retry";

export function maintenanceRequest(mode: MaintenanceMode = "scan", chunks?: number) {
  return {
    path: mode === "ocr" ? "/rag/reprocess-garbled" : "/rag/ingest/run" + (mode === "rebuild" ? "?force=true" : ""),
    body: mode === "retry" ? { retry_failed: true } : {},
    confirmation: mode === "rebuild"
      ? `Recompute all ${chunks ?? 0} passage embeddings and full-text search entries? This may take a while. The current index stays available until the replacement is ready.`
      : mode === "ocr"
        ? "Scan the library and replace garbled passages using local OCR? The original PDFs, metadata and saved clips will be kept."
        : "",
  };
}

export default function UploadPage({ follow }: { follow: FollowLink }) {
  const [queue, setQueue] = useState<QueueItem[]>([]);
  const [uploading, setUploading] = useState(false);
  const [batch, setBatch] = useState("");
  const [hover, setHover] = useState(false);
  const [status, setStatus] = useState<IngestStatus | null>(null);
  const [statusError, setStatusError] = useState("");
  const [indexError, setIndexError] = useState("");
  const [indexStarting, setIndexStarting] = useState(false);
  const filesInput = useRef<HTMLInputElement>(null);
  const folderInput = useRef<HTMLInputElement>(null);
  const nextId = useRef(1);

  const client = useQueryClient();
  const latest = useRef(0);
  const running = useRef(false);
  const refreshStatus = useCallback(async () => {
    const request = ++latest.current;
    try {
      const token = window.__LABUI__?.token;
      const resp = await fetch("/api/rag/ingest/status", {
        headers: token ? { Authorization: `Bearer ${token}` } : {},
      });
      if (!resp.ok) throw new Error(`API /rag/ingest/status: ${resp.status}`);
      const next: IngestStatus = await resp.json();
      if (request !== latest.current) return;
      if (running.current && !next.running) {
        for (const name of ["library", "paper", "summary-status", "dashboard"])
          void client.invalidateQueries({ queryKey: [name] });
      }
      running.current = next.running;
      setStatus(next);
      setStatusError("");
    } catch (error) {
      if (request !== latest.current) return;
      setStatusError(error instanceof Error ? error.message : String(error));
    }
  }, [client]);

  useEffect(() => {
    void refreshStatus();
    const timer = window.setInterval(() => void refreshStatus(), 3000);
    return () => window.clearInterval(timer);
  }, [refreshStatus]);

  const writable = status?.allow_writes === true;
  const canIndex = writable && !indexStarting && !status?.running && !statusError;

  const addFiles = useCallback((files: File[]) => {
    const incoming = files.filter(isPdf);
    if (!incoming.length) {
      setBatch("No PDF files were found. Add papers accepts PDFs only.");
      return;
    }
    setBatch("");
    setQueue((current) => {
      const next = [...current];
      for (const file of incoming) {
        if (next.some((item) => item.file.name === file.name && item.file.size === file.size)) continue;
        next.push({ id: nextId.current++, file, status: "queued", percent: 0, error: null, savedAs: null });
      }
      return next;
    });
  }, []);

  const collectEntry = async (entry: Entry, out: File[]): Promise<void> => {
    if (entry.isFile && entry.file) {
      try {
        out.push(await new Promise<File>((ok, fail) => entry.file!(ok, fail)));
      } catch {
        /* unreadable dropped file */
      }
    } else if (entry.isDirectory && entry.createReader) {
      const reader = entry.createReader();
      let batch: Entry[] = [];
      do {
        batch = await new Promise<Entry[]>((ok) => reader.readEntries(ok, () => ok([])));
        for (const child of batch) await collectEntry(child, out);
      } while (batch.length);
    }
  };

  const onDrop = async (event: React.DragEvent<HTMLDivElement>) => {
    event.preventDefault();
    setHover(false);
    if (uploading || !writable) return;
    const items = event.dataTransfer.items;
    const webkit = items && items.length > 0 && typeof items[0].webkitGetAsEntry === "function";
    if (webkit) {
      const entries = Array.from(items)
        .map((item) => item.webkitGetAsEntry() as unknown as Entry | null)
        .filter((entry): entry is Entry => !!entry);
      const files: File[] = [];
      for (const entry of entries) await collectEntry(entry, files);
      addFiles(files);
    } else {
      addFiles(Array.from(event.dataTransfer.files));
    }
  };

  const onPick = (event: React.ChangeEvent<HTMLInputElement>) => {
    addFiles(Array.from(event.target.files ?? []));
    event.target.value = "";
  };

  const remove = (id: number) => setQueue((current) => current.filter((item) => item.id !== id));

  const clear = () => {
    if (uploading) return;
    setQueue([]);
    setBatch("");
  };

  const uploadOne = (item: QueueItem): Promise<UploadResult> =>
    new Promise((resolve, reject) => {
      const form = new FormData();
      form.append("files", item.file, item.file.name);
      const xhr = new XMLHttpRequest();
      xhr.open("POST", "/api/rag/papers/upload");
      const subscriber = document.documentElement.dataset.subscriber;
      if (subscriber) xhr.setRequestHeader("X-LabUI-Workspace", subscriber);
      for (const [key, value] of Object.entries(authHeaders())) xhr.setRequestHeader(key, value);
      xhr.upload.onprogress = (event) => {
        if (!event.lengthComputable) return;
        const percent = Math.round((event.loaded / event.total) * 100);
        setQueue((current) => current.map((q) => (q.id === item.id ? { ...q, percent } : q)));
      };
      xhr.onload = () => {
        if (xhr.status >= 200 && xhr.status < 300) {
          try {
            const body = JSON.parse(xhr.responseText) as UploadResponse;
            resolve(body.results?.[0] ?? { filename: item.file.name, ok: false, error: "Upload returned no per-file result" });
          } catch {
            reject(new Error("Upload returned an unreadable response"));
          }
        } else {
          let detail = `HTTP ${xhr.status}`;
          try {
            const body = JSON.parse(xhr.responseText) as { detail?: unknown };
            if (typeof body.detail === "string") detail = body.detail;
          } catch {
            /* non-JSON error */
          }
          reject(new Error(detail));
        }
      };
      xhr.onerror = () => reject(new Error("Network error while uploading"));
      xhr.send(form);
    });

  const start = async (retry = false) => {
    if (uploading || !writable) return;
    const pending = queue.filter((item) => item.status === (retry ? "failed" : "queued"));
    if (!pending.length) return;
    setUploading(true);
    setBatch("");
    for (const item of pending) {
      setQueue((current) => current.map((q) => (q.id === item.id ? { ...q, status: "uploading", percent: 0, error: null } : q)));
      try {
        const result = await uploadOne(item);
        setQueue((current) =>
          current.map((q) =>
            q.id === item.id
              ? result.ok
                ? { ...q, status: "done", percent: 100, savedAs: result.saved_as ?? q.file.name }
                : { ...q, status: "failed", error: result.error ?? "upload failed" }
              : q,
          ),
        );
      } catch (error) {
        setQueue((current) =>
          current.map((q) => (q.id === item.id ? { ...q, status: "failed", error: error instanceof Error ? error.message : String(error) } : q)),
        );
      }
    }
    setUploading(false);
    setBatch("Uploads finished. Index now processes saved PDFs immediately.");
    void refreshStatus();
  };

  const indexNow = async (mode: MaintenanceMode = "scan") => {
    if (!canIndex) return;
    const request = maintenanceRequest(mode, status?.chunks);
    if (request.confirmation && !window.confirm(request.confirmation)) return;
    setIndexStarting(true);
    setIndexError("");
    try {
      await post(request.path, request.body);
      running.current = true;
      await refreshStatus();
    } catch (error) {
      setIndexError(error instanceof Error ? error.message : String(error));
    } finally {
      setIndexStarting(false);
    }
  };

  const stopMaintenance = async () => {
    setIndexError("");
    try {
      await post("/rag/ingest/stop", {});
      await refreshStatus();
    } catch (error) { setIndexError(error instanceof Error ? error.message : String(error)); }
  };

  const counts = useMemo(() => {
    const done = queue.filter((item) => item.status === "done").length;
    const failed = queue.filter((item) => item.status === "failed").length;
    return { done, failed, queued: queue.filter((item) => item.status === "queued").length };
  }, [queue]);

  const progress = status && status.total > 0 ? Math.min(1, status.completed / status.total) : 0;

  const tile = "rounded-2xl border p-4";
  const tileStyle = { borderColor: "var(--line)", background: "var(--raised)" };

  return (
    <div className="h-full overflow-y-auto p-5 sm:p-8">
      <div className="mx-auto max-w-[1480px]">
        <header className="mb-5 flex flex-wrap items-end justify-between gap-3">
          <div>
            <p className="settings-eyebrow !mt-0">Add papers</p>
            <h1 className="text-3xl leading-tight">Upload papers</h1>
            <p className="settings-muted mt-2 text-sm">Drop PDFs here — they go straight into your indexed library.</p>
          </div>
          <a href="/library" onClick={(e) => follow(e, "/library")} className="home-toolbar">Browse library</a>
        </header>

        {status && !writable && (
          <div role="alert" className="mb-4 rounded-xl border p-3 text-sm" style={{ borderColor: "var(--warn)", color: "var(--warn)" }}>
            This library is open read-only. Adopt it in the setup wizard before importing papers.
          </div>
        )}

        <div className="grid grid-cols-12 gap-5">
          <div className="col-span-12 space-y-4 xl:col-span-8">
            <div
              role="button"
              tabIndex={0}
              aria-label="Drop PDFs or choose files"
              onClick={() => writable && filesInput.current?.click()}
              onKeyDown={(e) => { if ((e.key === "Enter" || e.key === " ") && writable) filesInput.current?.click(); }}
              onDragEnter={(e) => { e.preventDefault(); e.stopPropagation(); setHover(true); }}
              onDragOver={(e) => { e.preventDefault(); e.stopPropagation(); setHover(true); }}
              onDragLeave={(e) => { e.preventDefault(); e.stopPropagation(); if (!e.currentTarget.contains(e.relatedTarget as Node)) setHover(false); }}
              onDrop={(e) => void onDrop(e)}
              className="flex min-h-[280px] cursor-pointer flex-col items-center justify-center rounded-3xl border-2 border-dashed p-10 text-center transition"
              style={{
                borderColor: hover ? "var(--signal)" : "color-mix(in srgb, var(--signal) 35%, transparent)",
                background: "linear-gradient(135deg, color-mix(in srgb, var(--signal-wash) 55%, transparent) 0%, color-mix(in srgb, var(--signal-wash) 25%, transparent) 100%)",
                transform: hover ? "scale(1.01)" : undefined,
                opacity: writable ? 1 : 0.6,
              }}
            >
              <svg className="mb-3 h-16 w-16" style={{ color: "var(--signal)" }} fill="none" stroke="currentColor" viewBox="0 0 24 24" aria-hidden="true">
                <path strokeLinecap="round" strokeLinejoin="round" strokeWidth="1.5" d="M7 16a4 4 0 01-.88-7.903A5 5 0 1115.9 6L16 6a5 5 0 011 9.9M15 13l-3-3m0 0l-3 3m3-3v12" />
              </svg>
              <h2 className="text-xl font-semibold">Drag PDFs or a folder here</h2>
              <p className="settings-muted mt-1.5 text-sm">or choose files / a whole folder from your device</p>
              <p className="settings-muted mt-3 font-mono text-[11px]">Folders are scanned recursively · up to 200 MB each · PDF only</p>
              <div className="mt-4 flex gap-2" onClick={(e) => e.stopPropagation()}>
                <button type="button" disabled={!writable} className="rounded-lg bg-[var(--signal)] px-4 py-2 text-xs font-semibold text-white disabled:opacity-50" onClick={() => filesInput.current?.click()}>
                  Choose files
                </button>
                <button type="button" disabled={!writable} className="rounded-lg border px-4 py-2 text-xs font-semibold disabled:opacity-50" style={{ borderColor: "var(--line)" }} onClick={() => folderInput.current?.click()}>
                  Choose folder
                </button>
              </div>
              <input ref={filesInput} type="file" accept="application/pdf,.pdf" multiple hidden onChange={onPick} />
              <input ref={folderInput} type="file" multiple hidden onChange={onPick} {...({ webkitdirectory: "", directory: "" } as Record<string, string>)} />
            </div>

            {queue.length > 0 && (
              <section className={tile} style={tileStyle}>
                <div className="mb-3 flex items-center justify-between gap-2">
                  <h2 className="text-sm font-semibold">Upload progress</h2>
                  <div className="settings-muted font-mono text-[11px]">
                    {queue.length} file{queue.length === 1 ? "" : "s"} · {counts.done} ok · {counts.failed} failed
                  </div>
                </div>
                <ul className="space-y-2">
                  {queue.map((item) => (
                    <li key={item.id} className="flex items-center gap-3 rounded-xl border px-3 py-2" style={{ borderColor: item.status === "done" ? "var(--data)" : item.status === "failed" ? "var(--danger)" : "var(--line)" }}>
                      <span aria-hidden="true" className="shrink-0 font-mono text-sm" style={{ color: item.status === "done" ? "var(--data)" : item.status === "failed" ? "var(--danger)" : "var(--ink-muted)" }}>
                        {item.status === "done" ? "✓" : item.status === "failed" ? "✕" : item.status === "uploading" ? "…" : "+"}
                      </span>
                      <div className="min-w-0 flex-1">
                        <div className="flex items-center justify-between gap-2">
                          <div className="truncate text-xs font-medium">{item.savedAs ?? item.file.name}</div>
                          <div className="settings-muted shrink-0 font-mono text-[10px]">{humanSize(item.file.size)}</div>
                        </div>
                        {item.status === "uploading" && (
                          <div className="mt-1.5 h-1 overflow-hidden rounded-full" style={{ background: "var(--sunken)" }}>
                            <div className="h-full transition-all" style={{ width: `${item.percent}%`, background: "var(--signal)" }} />
                          </div>
                        )}
                        {item.error && <div className="mt-0.5 text-[11px]" style={{ color: "var(--danger)" }}>{item.error}</div>}
                        {item.status === "done" && item.savedAs && item.savedAs !== item.file.name && (
                          <div className="mt-0.5 text-[10px]" style={{ color: "var(--data)" }}>saved as {item.savedAs}</div>
                        )}
                      </div>
                      {item.status === "queued" && !uploading && (
                        <button type="button" aria-label={`Remove ${item.file.name}`} className="settings-muted px-1 text-lg leading-none hover:text-[var(--danger)]" onClick={() => remove(item.id)}>×</button>
                      )}
                    </li>
                  ))}
                </ul>
                <div className="mt-4 flex flex-wrap items-center gap-2">
                  <button type="button" disabled={!writable || uploading || counts.queued === 0} className="rounded-xl bg-[var(--signal)] px-5 py-2 text-sm font-semibold text-white disabled:opacity-50" onClick={() => void start()}>
                    {uploading ? "Uploading…" : "Upload all"}
                  </button>
                  {!!counts.failed && <button className="home-toolbar" disabled={!writable || uploading} onClick={() => void start(true)}>Retry failed uploads ({counts.failed})</button>}
                  <button type="button" disabled={uploading} className="rounded-xl border px-4 py-2 text-sm font-medium disabled:opacity-50" style={{ borderColor: "var(--line)" }} onClick={clear}>Clear</button>
                  <span role="status" className="settings-muted ml-auto text-xs">{batch}</span>
                </div>
              </section>
            )}
          </div>

          <aside className="col-span-12 space-y-4 xl:col-span-4">
            <section className={tile} style={tileStyle}>
              <div className="settings-eyebrow !mt-0">Saved to</div>
              <div className="break-all font-mono text-xs leading-relaxed">{status?.papers_dir ?? "…"}</div>
            </section>

            <section className={tile} style={tileStyle}>
              <div className="mb-2 flex items-center justify-between gap-2">
                <div className="settings-eyebrow !m-0">Auto-index</div>
                <button type="button" disabled={!canIndex} className="rounded-md bg-[var(--signal)] px-2.5 py-1 text-[11px] font-medium text-white disabled:opacity-40" onClick={() => void indexNow()}>
                  {indexStarting ? "Starting…" : "Index now"}
                </button>
              </div>
              <p className="settings-muted text-xs leading-relaxed">
                {document.documentElement.dataset.subscriber ? "Uploaded PDF passages go to Altare for embedding. " : ""}The indexer polls every <span className="font-mono">{status?.auto_index_interval_seconds ?? 120}</span>s, parses new PDFs locally and adds their embeddings to the library.
              </p>
              {indexError && <p role="alert" className="mt-2 text-[11px]" style={{ color: "var(--danger)" }}>{indexError}</p>}
              <div className="mt-3 space-y-1 text-[11px]">
                <div className="flex justify-between"><span className="settings-muted">Indexed</span><span className="font-mono">{status?.papers ?? "—"}</span></div>
                <div className="flex justify-between"><span className="settings-muted">Chunks</span><span className="font-mono">{status?.chunks ?? "—"}</span></div>
                <div className="mt-2 flex items-center gap-2">
                  <span aria-hidden="true" className="inline-block h-2 w-2 rounded-full" style={{ background: status?.running ? "var(--signal)" : status?.last_returncode === 1 ? "var(--warn)" : "var(--line)" }} />
                  <span role="status" className="settings-muted [overflow-wrap:anywhere]" title={status?.message}>{status?.message || "Loading status…"}</span>
                </div>
                {status?.running && status.total > 0 && (
                  <div className="pt-2">
                    <progress value={progress} max={1} className="h-1.5 w-full" aria-label="Index progress" />
                    <div className="settings-muted mt-1 font-mono">{status.completed}/{status.total}{status.stage ? ` · ${status.stage}` : ""}</div>
                  </div>
                )}
                {!!status?.files?.length && (
                  <ul className="mt-2 max-h-48 space-y-1 overflow-y-auto font-mono">
                    {status.files.map((file) => (
                      <li key={file.filename} className="flex items-center gap-2" title={file.error ?? file.filename}>
                        <span style={{ color: file.status === "failed" ? "var(--danger)" : file.status === "indexed" ? "var(--data)" : "var(--ink-muted)" }}>{file.status === "failed" ? "✕" : file.status === "indexed" ? "✓" : "·"}</span>
                        <span className="min-w-0 [overflow-wrap:anywhere]">{file.filename}
                          {file.error && <span className="block text-[var(--danger)]">{file.error}</span>}
                        </span>
                      </li>
                    ))}
                  </ul>
                )}
              </div>
              {status?.running && writable && ["ocr","rebuild"].includes(status.operation) && status.stage !== "committing" &&
                <button type="button" className="home-toolbar mt-2" disabled={status.stopping} onClick={() => void stopMaintenance()}>
                  {status.stopping ? "Stopping…" : status.operation === "ocr" ? "Stop after current paper" : "Stop rebuild"}
                </button>}
              {!!status?.retry_files?.length && <button className="home-toolbar mt-3" disabled={!canIndex}
                onClick={() => void indexNow("retry")}>Retry failed indexing ({status.retry_files.length})</button>}
              {status && !status.parsing_models.layout_installed && (
                <p className="settings-muted mt-3 text-[11px]">The first index downloads the local PDF layout model once.</p>
              )}
              {statusError && <p role="alert" className="mt-2 text-[11px]" style={{ color: "var(--danger)" }}>{statusError}</p>}
            </section>

            <section className={tile} style={tileStyle}>
              <div className="mb-2 flex items-center justify-between gap-2">
                <div className="settings-eyebrow !m-0">Fix garbled text</div>
                <button className="home-toolbar" disabled={!canIndex || !status?.chunks || !status.parsing_models.ocr_installed}
                  onClick={() => void indexNow("ocr")}>Re-OCR</button>
              </div>
              <p className="settings-muted text-xs leading-relaxed">
                {status && !status.parsing_models.ocr_installed ? "Install the local OCR models to repair existing papers." :
                  "Find broken text and read the affected PDFs again. Failed repairs keep the previous passages."}
              </p>
            </section>

            <section className={tile} style={tileStyle}>
              <div className="settings-eyebrow !m-0">Summaries</div>
              <PaperSummaries writable={writable} indexing={!!status?.running || indexStarting} />
            </section>

            <section className={tile} style={tileStyle}>
              <div className="settings-eyebrow !m-0">Search index</div>
              <p className="settings-muted my-2 text-xs leading-relaxed">Refresh full-text search and embeddings from saved passages with the current embedding model. PDFs and annotations stay in place.</p>
              <button type="button" className="home-toolbar" disabled={!canIndex || !status?.chunks}
                onClick={() => void indexNow("rebuild")}>Rebuild search index</button>
            </section>

            <section className="rounded-2xl border p-4" style={{ borderColor: "var(--line)", background: "var(--signal-wash)" }}>
              <div className="settings-eyebrow !mt-0">Next step</div>
              <p className="mt-2 text-sm leading-relaxed">Once indexing finishes, your new papers are searchable and citable.</p>
              <div className="mt-3 flex gap-2">
                <a href="/research/chat" onClick={(e) => follow(e, "/research/chat")} className="rounded-lg bg-[var(--signal)] px-3 py-1.5 text-xs font-semibold text-white">Ask the lab →</a>
                <a href="/research/search" onClick={(e) => follow(e, "/research/search")} className="rounded-lg border px-3 py-1.5 text-xs font-medium" style={{ borderColor: "var(--line)" }}>Search</a>
              </div>
            </section>
          </aside>
        </div>
      </div>
    </div>
  );
}
