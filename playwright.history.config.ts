import { defineConfig } from "@playwright/test";
import standard from "./playwright.config";

const url = "http://127.0.0.1:55843";
export default defineConfig({
  ...standard,
  testMatch: "history.perf.ts",
  timeout: 120_000,
  workers: 1,
  use: { ...standard.use, baseURL: url, viewport: { width: 960, height: 700 } },
  webServer: {
    command: "node node_modules/vite/bin/vite.js --host 127.0.0.1 --strictPort --port 55843",
    env: { VITE_CAM_HISTORY_DIAGNOSTICS: "1" },
    url, reuseExistingServer: false,
  },
});
