import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { call, expect, pick, signIn, test } from "./hub";

test("add a registry, browse it, and install only after approval", async ({ page, hub }) => {
  const entry = (i: number) => ({
    server: { name: `com.test/weather-${i}`, title: `Weather ${i}`, description: `Forecast number ${i}`, version: "1.2.0", repository: { url: "https://github.com/test/weather", source: "github" },
      remotes: [{ type: "streamable-http", url: "https://weather.example.com/{city}", variables: { city: { isRequired: true, description: "Your city" } }, headers: [{ name: "X-Key", isRequired: true, isSecret: true, description: "Your key" }] }] },
    _meta: { "io.modelcontextprotocol.registry/official": { status: "active", publishedAt: "2026-12-01T00:00:00Z", updatedAt: `2026-12-01T00:00:${String(i).padStart(2, "0")}Z`, isLatest: true } },
  });
  const registry = createServer((_q, r) => {
    r.setHeader("content-type", "application/json");
    r.end(JSON.stringify({ servers: Array.from({ length: 40 }, (_, i) => entry(i)), metadata: { count: 40 } }));
  });
  await new Promise<void>((ok) => registry.listen(0, "127.0.0.1", ok));
  await signIn(page, hub);
  await call(page, "PATCH", "/registries/official", { enabled: false });
  await page.goto(`${hub.url}/marketplace?tab=sources`);
  await page.getByRole("button", { name: "Add a registry" }).click();
  await page.getByLabel("Name", { exact: true }).fill("House registry");
  await page.getByLabel("Address", { exact: true }).fill(`http://127.0.0.1:${(registry.address() as AddressInfo).port}`);
  await page.getByLabel("Allow private network addresses").click();
  await page.getByRole("button", { name: "Add", exact: true }).click();
  await expect(page.getByRole("main").getByText(/40 entries/)).toBeVisible();

  await page.getByRole("tab", { name: "Browse" }).click();
  await page.getByPlaceholder("Search the catalog").fill("weather 17");
  await page.getByRole("button", { name: "Weather 17" }).click();
  const sheet = page.getByRole("dialog");
  await expect(sheet.getByText("com.test/weather-17").first()).toBeVisible();
  await sheet.getByRole("button", { name: "Add to favorites" }).click();
  await expect(sheet.getByRole("button", { name: "Favorite", exact: true })).toBeVisible();
  await sheet.getByRole("button", { name: "Install", exact: true }).click();
  await expect(sheet.getByRole("button", { name: "Review" })).toBeDisabled();
  await sheet.getByLabel("city").fill("cairo");
  await sheet.getByLabel("X-Key").fill("key-123");
  await sheet.getByRole("button", { name: "Review" }).click();
  await expect(sheet.getByText("https://weather.example.com/cairo")).toBeVisible();
  await expect(sheet.getByText("Anyone can publish to this catalog.")).toBeVisible();
  // Other files share this hub and may have left servers.
  const names = (await call(page, "GET", "/servers")).map((s: { name: string }) => s.name);
  expect(names.filter((n: string) => n.startsWith("Weather"))).toEqual([]);
  await sheet.getByRole("button", { name: "Approve and install" }).click();
  await expect(page.getByRole("heading", { name: /Weather 17/ })).toBeVisible({ timeout: 40_000 });
  await page.goto(`${hub.url}/installed`);
  await expect(page.getByRole("row", { name: /Weather 17.*1\.2\.0.*admin/ })).toBeVisible();
  await page.goto(`${hub.url}/updates`);
  await page.getByRole("button", { name: "Check now" }).click();
  await expect(page.getByText("Everything is up to date")).toBeVisible();

  await page.goto(`${hub.url}/marketplace`);
  await page.getByRole("button", { name: "Favorites", exact: true }).click();
  await expect(page.getByText("1 result", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: "Favorites", exact: true }).click();
  await pick(page, "Sort", "Name");
  await page.getByRole("button", { name: "Next page" }).click();
  await expect(page.getByText("Page 2 of 2")).toBeVisible();
  await page.goto(`${hub.url}/marketplace?tab=sources`);
  await page.getByRole("button", { name: /Remove/ }).click();
  await page.getByRole("button", { name: "Remove", exact: true }).last().click();
  await expect(page.getByText("House registry")).toHaveCount(0);
  registry.close();
});
