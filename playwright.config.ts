import { defineConfig } from "@playwright/test";

// Keep the synthetic IPC harness separate from Tauri and the history run.
// Probe the port without sending an HTTP request to an unknown server.
const port = 55842;

export default defineConfig({
  testDir: "./e2e",
  timeout: 45_000,
  fullyParallel: true,
  reporter: [["list"]],
  use: {
    baseURL: `http://127.0.0.1:${port}`,
    colorScheme: "dark",
    channel: "msedge",
    // Text-only verification only: never emit screenshot/video/trace artifacts,
    // including on failure.
    screenshot: "off",
    video: "off",
    trace: "off",
  },
  webServer: {
    command: `node node_modules/vite/bin/vite.js --host 127.0.0.1 --strictPort --port ${port}`,
    env: { VITE_CAM_HISTORY_DIAGNOSTICS: "0" },
    port,
    reuseExistingServer: false,
    timeout: 60_000,
  },
});
