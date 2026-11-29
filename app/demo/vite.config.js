// Serves the real Cadence UI inside a 1920x1080 "stage" for the demo video.
// The only swap is the bridge: the demo bridge takes scripted states from the
// stage instead of talking to Rust. Run `npm run demo` from app/.
import { defineConfig } from "vite";
import { svelte } from "@sveltejs/vite-plugin-svelte";
import { fileURLToPath } from "node:url";

const demoBridge = fileURLToPath(new URL("./bridge.js", import.meta.url));

export default defineConfig({
  root: fileURLToPath(new URL("..", import.meta.url)),
  plugins: [
    svelte(),
    {
      name: "cadence-demo-bridge",
      enforce: "pre",
      resolveId(source, importer) {
        if (source.endsWith("lib/bridge.js") && importer && !importer.includes("/demo/")) return demoBridge;
      },
    },
  ],
  clearScreen: false,
  logLevel: "warn",
  server: { port: 1421, strictPort: false },
});
