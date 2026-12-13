/// <reference types="vitest" />
import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

// https://vitejs.dev/config/
export default defineConfig(async () => ({
  plugins: [react()],

  // Keep the human-readable source name in generated CSS-module class names
  // (e.g. `DataTable-module__cellInput___a1b2c`) so they're identifiable in the
  // DOM and devtools instead of being an opaque hash.
  css: {
    modules: {
      generateScopedName: "[name]__[local]___[hash:base64:5]",
    },
  },

  server: {
    port: 1420,
    strictPort: true,
    // Bind to all interfaces so a phone on the same LAN can reach the dev
    // server (Android WebView pointed at http://<machine-ip>:1420).
    host: true,
    // Dev: proxy backend calls to the Axum server (default OUTFLOW_PORT 3847).
    proxy: {
      "/api": {
        target: "http://localhost:3847",
        changeOrigin: true,
      },
    },
  },
  test: {
    globals: true,
    environment: "happy-dom",
    setupFiles: "./src/test/setup.ts",
    css: false,
    // Only our own tests — not stale copies under agent worktrees in .claude/.
    include: ["src/**/*.{test,spec}.{ts,tsx}"],
  },
}));
