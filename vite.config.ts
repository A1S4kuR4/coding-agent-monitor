import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// Desktop development uses the loopback devUrl in tauri.conf.json.
// A mobile TAURI_DEV_HOST from another project must not change our listener.
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    host: "127.0.0.1",
    port: 1420,
    strictPort: true,
    watch: { ignored: ["**/src-tauri/**"] },
  },
  preview: { host: "127.0.0.1", strictPort: true },
});
