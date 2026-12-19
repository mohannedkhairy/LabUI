// SSE consumption for POST /api/rag/query. EventSource cannot POST, so we
// parse the text/event-stream body from a fetch ReadableStream manually.
// Contract events: session, papers, web_results, token, done, error.
// Unknown events (e.g. graph_entities/memories from the Python engine) are
// ignored so the client stays forward-compatible.
import { authHeaders, responseError } from "../api";
import type {
  DoneEvent,
  PapersEvent,
  QueryBody,
  SessionEvent,
  WebResult,
} from "../types";

export interface QueryStreamHandlers {
  onSession?: (e: SessionEvent) => void;
  onPapers?: (e: PapersEvent) => void;
  onWebResults?: (results: WebResult[]) => void;
  onToken?: (text: string) => void;
  onDone?: (e: DoneEvent) => void;
  onError?: (message: string) => void;
}

export async function streamQuery(
  body: QueryBody,
  handlers: QueryStreamHandlers,
  signal?: AbortSignal,
): Promise<void> {
  const resp = await fetch("/api/rag/query", {
    method: "POST",
    headers: {
      ...authHeaders(),
      "Content-Type": "application/json",
      Accept: "text/event-stream",
    },
    body: JSON.stringify(body),
    signal,
  });
  if (!resp.ok) throw await responseError(resp, "/rag/query");
  if (!resp.body) throw new Error("Streaming not supported by this browser");

  const reader = resp.body.getReader();
  const decoder = new TextDecoder();
  let buffer = "";
  let eventName = "";
  let dataLines: string[] = [];
  let terminal = false;

  const dispatch = () => {
    const name = eventName || "message";
    const payload = dataLines.join("\n");
    eventName = "";
    dataLines = [];
    if (terminal || !payload) return;
    let parsed: unknown;
    try {
      parsed = JSON.parse(payload);
    } catch {
      if (name === "error" || name === "done") throw new Error("Invalid final chat event. The answer may be incomplete.");
      return;
    }
    switch (name) {
      case "session":
        handlers.onSession?.(parsed as SessionEvent);
        break;
      case "papers":
        handlers.onPapers?.(parsed as PapersEvent);
        break;
      case "web_results":
        handlers.onWebResults?.(parsed as WebResult[]);
        break;
      case "token":
        handlers.onToken?.((parsed as { text?: string }).text ?? "");
        break;
      case "done":
        if (typeof (parsed as DoneEvent | null)?.answer !== "string" || !(parsed as DoneEvent).answer.trim()) {
          throw new Error("Chat ended without a usable answer.");
        }
        terminal = true;
        handlers.onDone?.(parsed as DoneEvent);
        break;
      case "error":
        terminal = true;
        handlers.onError?.(
          (parsed as { message?: string }).message ?? "Unknown stream error",
        );
        break;
      default:
        break; // ignore unknown events
    }
  };

  const processLine = (line: string) => {
    if (line === "") {
      dispatch();
      return;
    }
    if (line.startsWith(":")) return; // comment / keep-alive
    const colon = line.indexOf(":");
    const field = colon === -1 ? line : line.slice(0, colon);
    let value = colon === -1 ? "" : line.slice(colon + 1);
    if (value.startsWith(" ")) value = value.slice(1);
    if (field === "event") eventName = value;
    else if (field === "data") dataLines.push(value);
    // id/retry fields are irrelevant here
  };

  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      buffer += decoder.decode(value, { stream: true });
      // SSE frames are separated by blank lines; split on \n and tolerate \r\n.
      let nl: number;
      while ((nl = buffer.indexOf("\n")) !== -1) {
        const line = buffer.slice(0, nl).replace(/\r$/, "");
        buffer = buffer.slice(nl + 1);
        processLine(line);
        if (terminal) {
          await reader.cancel().catch(() => undefined);
          return;
        }
      }
    }
    buffer += decoder.decode();
    if (buffer) processLine(buffer.replace(/\r$/, ""));
    dispatch(); // flush a trailing frame without its final blank line
    if (!terminal) throw new Error("Chat connection ended early. The answer is incomplete.");
  } finally {
    reader.releaseLock();
  }
}
