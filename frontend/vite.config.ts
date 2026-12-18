import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

// Dev: `pnpm dev` proxies /api to a locally running engine
// (labui-engine serve --port 8771 --no-lock). Desktop: Tauri loads the
// engine URL directly, so the built SPA is same-origin with the API.
export default defineConfig({
  plugins: [react(), tailwindcss()],
  server: {
    port: 5173,
    proxy: {
      "/api": { target: "http://127.0.0.1:8771", changeOrigin: true },
    },
  },
  build: { outDir: "dist", sourcemap: true },
});