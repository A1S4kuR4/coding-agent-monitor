import { defineConfig } from "@playwright/test";
import standard from "./playwright.config";

const port = 55843;
export default defineConfig({
  ...standard,
  testMatch: "history.perf.ts",
  timeout: 120_000,
  workers: 1,
  use: {
    ...standard.use,
    baseURL: `http://127.0.0.1:${port}`,
    viewport: { width: 960, height: 700 },
  },
  webServer: {
    command: `node node_modules/vite/bin/vite.js --host 127.0.0.1 --strictPort --port ${port}`,
    env: { VITE_CAM_HISTORY_DIAGNOSTICS: "1" },
    port,
    reuseExistingServer: false,
  },
});
