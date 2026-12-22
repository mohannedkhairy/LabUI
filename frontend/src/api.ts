// API access for both modes:
// - Desktop: Tauri injects window.__LABUI__ = { token } via initialization
//   script; the SPA is served same-origin by the engine.
// - Browser dev: vite proxies /api to the dev engine (no token).
import type {
  AgentsResponse,
  LibraryResponse,
  ModelsResponse,
  SamplePapersResponse,
  SearchBody,
  SearchResponse,
  SessionDetail,
  SessionSummary,
} from "./types";

declare global {
  interface Window {
    __LABUI__?: { token?: string; setup?: boolean; preferences?: { appearance?: unknown; gen_model?: string; gen_provider?: string }; preferencesError?: string };
    __TAURI_INTERNALS__?: unknown;
  }
}

export async function api<T>(path: string, signal?: AbortSignal): Promise<T> {
  const token = window.__LABUI__?.token;
  const resp = await fetch(`/api${path}`, {
    signal,
    headers: token ? { Authorization: `Bearer ${token}` } : {},
  });
  if (!resp.ok) throw await responseError(resp, path);
  return resp.json() as Promise<T>;
}

export interface ReadyResponse {
  status: string;
  allow_writes?: boolean;
  standalone?: boolean;
  subscription?: boolean;
  engine: string;
  version: string;
  data_dir: string;
  rag: boolean;
  papers?: number;
  sqlite_vec?: string;
  embed?: { model: string; dim: number; provider: string };
}

// ── M1 additions (same token logic as api(); do not diverge) ─────────────────

export function authHeaders(): Record<string, string> {
  const token = window.__LABUI__?.token;
  return token ? { Authorization: `Bearer ${token}` } : {};
}

/** Extract a human-readable message from a FastAPI-style error response. */
export async function responseError(resp: Response, path: string): Promise<Error> {
  let detail = "";
  try {
    const body = (await resp.json()) as { detail?: unknown };
    if (typeof body.detail === "string") detail = body.detail;
    else if (body.detail != null) detail = JSON.stringify(body.detail);
  } catch {
    /* non-JSON body */
  }
  return new Error(detail || `API ${path}: ${resp.status}`);
}

export async function patch<T>(path: string, body: unknown): Promise<T> {
  const resp = await fetch(`/api${path}`, {
    method: "PATCH",
    headers: { ...authHeaders(), "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
  if (!resp.ok) throw await responseError(resp, path);
  return resp.json() as Promise<T>;
}

export async function put<T>(path: string, body: unknown): Promise<T> {
  const resp = await fetch(`/api${path}`, {
    method: "PUT",
    headers: { ...authHeaders(), "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
  if (!resp.ok) throw await responseError(resp, path);
  return resp.json() as Promise<T>;
}

export interface DocumentSnapshot<T> { data: T; revision: string }
export async function documentRequest<T>(path: string, edit?: { base_revision: string; content: string; title?: string }): Promise<DocumentSnapshot<T>> {
  const response = await fetch(`/api${path}`, {
    method: edit ? "PUT" : "GET",
    headers: { ...authHeaders(), ...(edit ? { "Content-Type": "application/json" } : {}) },
    body: edit ? JSON.stringify(edit) : undefined,
    cache: "no-store",
  });
  if (!response.ok) throw await responseError(response, path);
  const revision = response.headers.get("x-content-revision");
  if (!revision) throw new Error("Missing document revision. Reopen the updated desktop app before editing.");
  return { data: await response.json() as T, revision };
}

export async function download(path: string, filename: string) {
  const response = await fetch(`/api${path}`, { headers: authHeaders(), cache: "no-store" });
  if (!response.ok) throw await responseError(response, path);
  saveBlob(filename, await response.blob());
}

export function downloadDraft(filename: string, text: string) {
  saveBlob(filename, new Blob([text], { type: "text/markdown;charset=utf-8" }));
}

function saveBlob(filename: string, blob: Blob) {
  const link = document.createElement("a");
  link.href = URL.createObjectURL(blob);
  link.download = filename;
  link.click();
  window.setTimeout(() => URL.revokeObjectURL(link.href), 1000);
}

export async function del<T>(path: string): Promise<T> {
  const resp = await fetch(`/api${path}`, {
    method: "DELETE",
    headers: authHeaders(),
  });
  if (!resp.ok) throw await responseError(resp, path);
  return resp.json() as Promise<T>;
}

/** Same-origin URL for a private file (token travels in the query string). */
export function fileUrl(path: string): string {
  const token = window.__LABUI__?.token;
  const sep = path.includes("?") ? "&" : "?";
  return `/api${path}${token ? `${sep}token=${encodeURIComponent(token)}` : ""}`;
}

export async function upload<T>(path: string, form: FormData): Promise<T> {
  const resp = await fetch(`/api${path}`, {
    method: "POST",
    headers: authHeaders(),
    body: form,
  });
  if (!resp.ok) throw await responseError(resp, path);
  return resp.json() as Promise<T>;
}

export async function post<T>(path: string, body: unknown): Promise<T> {
  const resp = await fetch(`/api${path}`, {
    method: "POST",
    headers: { ...authHeaders(), "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
  if (!resp.ok) throw await responseError(resp, path);
  return resp.json() as Promise<T>;
}

// Typed endpoint helpers (contract: src/types.ts).

export function fetchLibrary(params: {
  q?: string;
  folder?: string;
  page?: number;
  page_size?: number;
}): Promise<LibraryResponse> {
  const qs = new URLSearchParams();
  if (params.q) qs.set("q", params.q);
  if (params.folder) qs.set("folder", params.folder);
  qs.set("page", String(params.page ?? 1));
  qs.set("page_size", String(params.page_size ?? 30));
  return api<LibraryResponse>(`/rag/library?${qs.toString()}`);
}

export function searchPapers(body: SearchBody): Promise<SearchResponse> {
  return post<SearchResponse>("/rag/search", body);
}

export function fetchAgents(): Promise<AgentsResponse> {
  return api<AgentsResponse>("/rag/agents");
}

export function fetchModels(): Promise<ModelsResponse> {
  return api<ModelsResponse>("/rag/models");
}

export function fetchSamplePapers(n = 4): Promise<SamplePapersResponse> {
  return api<SamplePapersResponse>(`/rag/papers/sample?n=${n}`);
}

export function fetchSessions(): Promise<SessionSummary[]> {
  return api<SessionSummary[]>("/rag/sessions");
}

export function fetchSession(id: string): Promise<SessionDetail> {
  return api<SessionDetail>(`/rag/sessions/${encodeURIComponent(id)}`);
}
