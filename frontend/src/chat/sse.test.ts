// Unit tests for the manual SSE parser (no engine needed).
import { afterEach, describe, expect, it, vi } from "vitest";
import { streamQuery, type QueryStreamHandlers } from "./sse";

function sseResponse(chunks: string[]): Response {
  const enc = new TextEncoder();
  const stream = new ReadableStream<Uint8Array>({
    start(c) {
      for (const chunk of chunks) c.enqueue(enc.encode(chunk));
      c.close();
    },
  });
  return new Response(stream, {
    status: 200,
    headers: { "Content-Type": "text/event-stream" },
  });
}

function recorder() {
  const calls: string[] = [];
  const handlers: QueryStreamHandlers = {
    onSession: (e) => calls.push(`session:${e.session_id}:${e.is_new}`),
    onPapers: (e) => calls.push(`papers:${e.papers.length}:${e.agent}`),
    onWebResults: (w) => calls.push(`web:${w.length}`),
    onToken: (t) => calls.push(`token:${t}`),
    onDone: (e) => calls.push(`done:${e.citations_ok}:${e.answer}`),
    onError: (m) => calls.push(`error:${m}`),
  };
  return { calls, handlers };
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("streamQuery", () => {
  it("parses events split across arbitrary chunk boundaries", async () => {
    vi.stubGlobal("window", {});
    const full =
      `event: session\ndata: {"session_id":"s1","is_new":true}\n\n` +
      `event: papers\ndata: {"papers":[{"n":1,"paper_id":"p1"}],"agent":"chat"}\n\n` +
      `event: web_results\ndata: [{"index":1,"title":"T","url":"u","snippet":"s"}]\n\n` +
      `event: token\ndata: {"text":"Hel"}\n\n` +
      `event: token\ndata: {"text":"lo"}\n\n` +
      `event: done\ndata: {"citations_ok":true,"answer":"Hello"}\n\n`;
    // Split mid-line and mid-frame to exercise buffering.
    const chunks = [full.slice(0, 40), full.slice(40, 95), full.slice(95)];
    vi.stubGlobal("fetch", async () => sseResponse(chunks));
    const { calls, handlers } = recorder();
    await streamQuery({ query: "q" }, handlers);
    expect(calls).toEqual([
      "session:s1:true",
      "papers:1:chat",
      "web:1",
      "token:Hel",
      "token:lo",
      "done:true:Hello",
    ]);
  });

  it("handles CRLF, comments, multi-line data, and unknown events", async () => {
    vi.stubGlobal("window", {});
    const full =
      `: keep-alive\r\n\r\n` +
      `event: graph_entities\r\ndata: []\r\n\r\n` +
      `event: token\r\ndata: {"text":"a"}\r\n\r\n` +
      `event: error\r\ndata: {"message":"boom"}\r\n\r\n`;
    vi.stubGlobal("fetch", async () => sseResponse([full]));
    const { calls, handlers } = recorder();
    await streamQuery({ query: "q" }, handlers);
    expect(calls).toEqual(["token:a", "error:boom"]);
  });

  it("flushes a trailing frame without its final blank line", async () => {
    vi.stubGlobal("window", {});
    const full = `event: done\ndata: {"citations_ok":false,"answer":"x"}`;
    vi.stubGlobal("fetch", async () => sseResponse([full]));
    const { calls, handlers } = recorder();
    await streamQuery({ query: "q" }, handlers);
    expect(calls).toEqual(["done:false:x"]);
  });

  it("joins multi-line data fields with newlines", async () => {
    vi.stubGlobal("window", {});
    const full = `event: token\ndata: {"text":\ndata: "x"}\n\n`;
    vi.stubGlobal("fetch", async () => sseResponse([full]));
    const { calls, handlers } = recorder();
    await expect(streamQuery({ query: "q" }, handlers)).rejects.toThrow("incomplete");
    expect(calls).toEqual(["token:x"]);
  });

  it("never promotes partial text to success after a terminal error", async () => {
    vi.stubGlobal("window", {});
    vi.stubGlobal("fetch", async () => sseResponse([
      'event: token\ndata: {"text":"partial"}\n\nevent: error\ndata: {"message":"failed"}\n\nevent: done\ndata: {"answer":"partial"}\n\n',
    ]));
    const { calls, handlers } = recorder();
    await streamQuery({ query: "q" }, handlers);
    expect(calls).toEqual(["token:partial", "error:failed"]);
  });

  it("throws a readable error for non-2xx responses", async () => {
    vi.stubGlobal("window", {});
    vi.stubGlobal(
      "fetch",
      async () =>
        new Response(JSON.stringify({ detail: "no chat model" }), {
          status: 503,
        }),
    );
    const { handlers } = recorder();
    await expect(streamQuery({ query: "q" }, handlers)).rejects.toThrow(
      "no chat model",
    );
  });

  it("sends the bearer token when injected", async () => {
    vi.stubGlobal("window", { __LABUI__: { token: "tok123" } });
    const seen: Headers[] = [];
    vi.stubGlobal("fetch", async (_url: string, init: RequestInit) => {
      seen.push(new Headers(init.headers));
      return sseResponse([
        `event: done\ndata: {"citations_ok":true,"answer":"ok"}\n\n`,
      ]);
    });
    const { handlers } = recorder();
    await streamQuery({ query: "q" }, handlers);
    expect(seen[0].get("Authorization")).toBe("Bearer tok123");
    expect(seen[0].get("Content-Type")).toBe("application/json");
  });
});
