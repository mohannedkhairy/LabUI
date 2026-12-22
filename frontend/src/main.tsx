import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import App from "./App";
import "./index.css";
import { initializeAppearance } from "./appearance";
import { initializeGenerationModel } from "./modelPreference";
import { loadNativePreferences } from "./nativePreferences";

const queryClient = new QueryClient({
  defaultOptions: { queries: { retry: 1, refetchOnWindowFocus: false } },
});

async function start() {
  const subscriber = document.documentElement.dataset.subscriber;
  if (subscriber) {
    const fetchRequest = window.fetch.bind(window);
    window.fetch = (input, init) => {
      const request = new Request(input, init);
      const url = new URL(request.url);
      if (url.origin === location.origin && url.pathname.startsWith("/api/")) {
        request.headers.set("X-LabUI-Workspace", subscriber);
      }
      return fetchRequest(request);
    };
  }
  await loadNativePreferences();
  initializeAppearance();
  initializeGenerationModel();
  createRoot(document.getElementById("root")!).render(
    <StrictMode>
      <QueryClientProvider client={queryClient}>
        <App />
      </QueryClientProvider>
    </StrictMode>,
  );
}
void start();
