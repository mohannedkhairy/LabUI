import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { expect, it } from "vitest";
import PaperSummaries, { summaryPath } from "./PaperSummaries";

function render(props: Parameters<typeof PaperSummaries>[0], data: unknown) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  client.setQueryData(["summary-status"], data);
  return renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(PaperSummaries, props)));
}

const status = {
  running: false, stopping: false, message: "1 of 2 checked", total: 2, done: 1,
  pending: 2, available: 1, library_total: 3, retryable: 1, provider: "LM Studio",
  model: "fixture", scope: "lmstudio", cloud: false,
  missing: [{ paper_id: "bad", title: "Broken paper", reason: "Provider stopped", status: "failed" }],
};

it("keeps provider, model and paper identifiers separate from force and retry flags", () => {
  const url = new URL(summaryPath("provider:instance", "a/b & c", "generate", "paper&force=true"), "http://localhost");
  expect(url.pathname).toBe("/rag/paper/summarize");
  expect(Object.fromEntries(url.searchParams)).toEqual({ scope:"provider:instance", model:"a/b & c", id:"paper&force=true" });
  expect(summaryPath("lmstudio", "", "regenerate", "paper")).toContain("force=true");
});

it("does not force existing summaries when retrying a batch or generating missing summaries", () => {
  expect(summaryPath("lmstudio", "", "generate")).toBe("/rag/summaries/build?scope=lmstudio&model=");
  expect(summaryPath("lmstudio", "", "retry")).toBe("/rag/summaries/build?scope=lmstudio&model=&retry_failed=true");
  expect(summaryPath("lmstudio", "test", "stop")).toBe("/rag/summaries/build/stop");
});

it("offers batch generation, selective retry, stop and honest pending details", () => {
  const html = render({ writable: true }, status);
  expect(html).toContain("1 of 3 summaries ready · 2 missing");
  expect(html).toContain("LM Studio · fixture");
  expect(html).toContain(">Generate missing</button>");
  expect(html).toContain(">Retry failed summaries (1)</button>");
  expect(html).toContain("Broken paper · Provider stopped");
  expect(html).not.toContain("Stop after current paper");
  const running = render({ writable: true }, { ...status, running: true, total: 3, done: 1, stopping: false });
  expect(running).toContain(">Stop after current paper</button>");
  expect(running).toContain('aria-label="Summary progress"');
  expect(running).toMatch(/<progress[^>]*max="3" value="1"/);
  expect(running).toContain(">1 of 2 checked");
});

it("labels single-paper generate/regenerate and blocks actions while indexing or read-only", () => {
  const generate = render({ id: "p", cached: false, writable: true }, status);
  expect(generate).toContain(">Generate summary</button>");
  expect(generate).not.toContain("Generate missing");
  const cached = render({ id: "p", cached: true, writable: true }, status);
  expect(cached).toContain(">Regenerate summary</button>");
  const blocked = render({ id: "p", cached: true, writable: true, indexing: true }, status);
  expect(blocked).toMatch(/<button[^>]*disabled[^>]*>Regenerate summary<\/button>/);
  const readOnly = render({ id: "p", cached: true, writable: false }, status);
  expect(readOnly).not.toContain("Regenerate summary");
  expect(readOnly).not.toContain("Generate missing");
});

it("marks cloud runs and provider labels without changing endpoint parameters", () => {
  const html = render({ writable: true }, { ...status, cloud: true, provider: "Anthropic", model: "claude-fixture", scope: "anthropic:hash" });
  expect(html).toContain("Anthropic · claude-fixture");
  expect(html).toContain("Cloud generation");
  expect(summaryPath("anthropic:hash", "claude-fixture", "generate")).toBe("/rag/summaries/build?scope=anthropic%3Ahash&model=claude-fixture");
});
