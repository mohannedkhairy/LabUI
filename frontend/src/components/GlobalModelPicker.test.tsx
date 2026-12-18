import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it, vi } from "vitest";
import GlobalModelPicker from "./GlobalModelPicker";

vi.mock("../modelPreference", () => ({ useGenerationModel: () => "", setGenerationModel: vi.fn() }));

it.each([
  ["LM Studio", false, "true"],
  ["Anthropic Claude", true, "false"],
])("identifies %s and distinguishes listed models from configured models", (label, configured, ready) => {
  const client = new QueryClient();
  client.setQueryData(["rag-models"], {
    provider_label: label, default: "sample", models: [{ name: "sample", configured_only: configured }],
  });
  const html = renderToStaticMarkup(<QueryClientProvider client={client}><GlobalModelPicker /></QueryClientProvider>);
  expect(html).toContain(`aria-label="Generation model · ${label} · sample"`);
  expect(html).toContain(`data-ready="${ready}"`);
  expect(html).toContain(`>${label}</span>`);
  client.clear();
});
