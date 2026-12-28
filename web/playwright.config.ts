import { defineConfig } from "@playwright/test";

// Needs a built hub: cargo build --features test-tools (see BUILD.md).
export default defineConfig({
  testDir: "tests",
  timeout: 90_000,
  workers: 3,
  reporter: "list",
  use: { actionTimeout: 10_000, channel: "chrome", trace: "retain-on-failure", ignoreHTTPSErrors: true, viewport: { width: 1360, height: 860 }, launchOptions: { args: ["--no-sandbox"] } },
});
