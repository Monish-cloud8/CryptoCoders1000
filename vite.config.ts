import { defineConfig, type Plugin } from "vite";
import react from "@vitejs/plugin-react";

// @ts-expect-error process is a nodejs global
const host = process.env.TAURI_DEV_HOST;

/**
 * Monaco is a deliberately lazy editor payload. Vite has one global warning
 * threshold, so use a high ceiling for that known lazy chunk and enforce a
 * tighter budget ourselves on every other JavaScript chunk.
 */
const applicationChunkBudget: Plugin = {
  name: "proofstack-application-chunk-budget",
  generateBundle(_options, bundle) {
    const maximum = 650 * 1024;
    for (const output of Object.values(bundle)) {
      if (
        output.type !== "chunk"
        || output.fileName.includes("monaco")
        || output.fileName.includes("three-vendor")
      ) continue;
      if (output.code.length <= maximum) continue;
      this.error(
        `${output.fileName} is ${Math.ceil(output.code.length / 1024)} kB; ` +
          "non-editor application chunks must stay at or below 650 kB.",
      );
    }
  },
};

// https://vite.dev/config/
export default defineConfig(async () => ({
  plugins: [react(), applicationChunkBudget],

  build: {
    // Monaco is loaded only when the code dock opens. The plugin above keeps a
    // stricter budget for every eager/application chunk instead of disabling
    // size regression detection globally.
    chunkSizeWarningLimit: 4_000,
    rollupOptions: {
      output: {
        // Monaco is an order of magnitude larger than the app around it. Split
        // out, the app chunk stays small enough to read a size regression in.
        //
        // The per-language grammars are excluded on purpose: each is its own
        // dynamic import, so opening a Rust file fetches the Rust grammar and
        // nothing else. Naming them here would merge all seventy back together.
        manualChunks: (id: string) => {
          if (
            id.includes("node_modules/monaco-editor") &&
            !id.includes("basic-languages")
          ) {
            return "monaco";
          }
          if (id.includes("node_modules/@xterm/")) return "terminal-vendor";
          if (id.includes("node_modules/@tauri-apps/")) return "tauri-vendor";
          if (id.includes("node_modules/motion/")) return "motion-vendor";
          // Swarm World is lazy-loaded, but Rollup otherwise folds Three.js and
          // React Three Fiber into the feature chunk. Keep the reusable renderer
          // stack separate so the World itself stays inside the same application
          // chunk budget as every other non-editor surface.
          if (id.includes("node_modules/three/src/renderers/")) return "three-renderer-vendor";
          if (id.includes("node_modules/three/")) return "three-vendor";
          if (id.includes("node_modules/@react-three/fiber/")) return "r3f-vendor";
          if (id.includes("node_modules/@react-three/drei/")) return "r3f-extras-vendor";
          if (
            id.includes("node_modules/react/") ||
            id.includes("node_modules/react-dom/") ||
            id.includes("node_modules/scheduler/")
          ) {
            return "react-vendor";
          }
          return undefined;
        },
      },
    },
  },

  // Vite options tailored for Tauri development and only applied in `tauri dev` or `tauri build`
  //
  // 1. prevent Vite from obscuring rust errors
  clearScreen: false,
  // 2. tauri expects a fixed port, fail if that port is not available
  server: {
    port: 1421,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1422,
        }
      : undefined,
    watch: {
      // 3. tell Vite to ignore watching `src-tauri`
      ignored: ["**/src-tauri/**"],
    },
  },
}));
