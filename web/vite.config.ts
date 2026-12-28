import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { fileURLToPath } from "node:url";
import { defineConfig } from "vite";

const hub = process.env.HKMCP_DEV_HUB ?? "http://127.0.0.1:8030";
export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: { alias: { "@": fileURLToPath(new URL("./src", import.meta.url)) } },
  // The hub's content security policy does not allow data: fonts or scripts.
  build: { assetsInlineLimit: 0, target: "es2022", chunkSizeWarningLimit: 900 },
  server: { proxy: { "/api": hub, "/mcp": hub, "/health": hub, "/oauth": hub } },
});
