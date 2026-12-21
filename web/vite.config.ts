import react from "@vitejs/plugin-react";
import { writeFileSync } from "node:fs";
import { defineConfig } from "vitest/config";

// The build lands in web/dist, which am-server embeds (story 5.1, D3). No
// asset is inlined as a data: URI and no preload polyfill is injected, so
// the page needs nothing the strict CSP refuses. The folder must exist for a
// Rust build with no UI build, so its `.gitkeep` is put back after Vite
// empties the folder.
export default defineConfig({
  plugins: [
    react(),
    {
      name: "keep-dist-folder",
      closeBundle() {
        writeFileSync("dist/.gitkeep", "");
      },
    },
  ],
  build: {
    outDir: "dist",
    emptyOutDir: true,
    assetsInlineLimit: 0,
    cssCodeSplit: false,
    sourcemap: false,
    modulePreload: { polyfill: false },
  },
  test: {
    include: ["src/**/*.test.{ts,tsx}"],
    environment: "node",
  },
});
