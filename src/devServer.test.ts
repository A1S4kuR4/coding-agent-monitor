// @vitest-environment node
import { loadConfigFromFile } from "vite";
import { expect, it, vi } from "vitest";
import standard from "../playwright.config";
import history from "../playwright.history.config";

it("keeps desktop development and preview on loopback even with a mobile host set", async () => {
  vi.stubEnv("TAURI_DEV_HOST", "0.0.0.0");
  try {
    const result = await loadConfigFromFile({ command: "serve", mode: "development" }, "vite.config.ts");
    const loopback = { host: "127.0.0.1", strictPort: true };
    expect(result?.config.server).toMatchObject({ ...loopback, port: 1420 });
    expect(result?.config.server?.hmr).toBeUndefined();
    expect(result?.config.preview).toMatchObject(loopback);
  } finally {
    vi.unstubAllEnvs();
  }
});

it.each([
  { config: standard, port: 55842, diagnostics: "0" },
  { config: history, port: 55843, diagnostics: "1" },
])("requires its own E2E listener on $port", ({ config, port, diagnostics }) => {
  expect(config.use?.baseURL).toBe(`http://127.0.0.1:${port}`);
  expect(config.webServer).toMatchObject({
    port,
    reuseExistingServer: false,
    command: expect.stringContaining(`--host 127.0.0.1 --strictPort --port ${port}`),
    env: { VITE_CAM_HISTORY_DIAGNOSTICS: diagnostics },
  });
});
