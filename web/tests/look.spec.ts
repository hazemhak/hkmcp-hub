import { allowMock, call, expect, mock, signIn, test } from "./hub";

const pages = ["/", "/tailscale", "/cloudflare", "/marketplace", "/marketplace?tab=sources", "/library", "/servers", "/installed", "/updates", "/tools", "/playground", "/endpoints", "/keys", "/users", "/connections", "/analytics", "/logs", "/logs?tab=requests", "/logs?tab=audit", "/backups", "/system", "/account",
  ...["general", "network", "security", "gateway", "marketplace", "logs", "backup", "updates", "history"].map((t) => `/settings?tab=${t}`)];

/** Opens every page in every look. Set SHOTS=folder to keep pictures. */
test("every page fits in both languages, themes and on a phone", async ({ page, hub }) => {
  test.setTimeout(240_000);
  await signIn(page, hub);
  await allowMock(page);
  const s = await call(page, "POST", "/servers", { name: "Mock", kind: "stdio", config: { command: mock, args: [], lazy: true } });
  await call(page, "POST", `/servers/${s.id}/refresh`);
  await call(page, "POST", "/groups", { slug: "home", name: "Home", description: "Lights and sensors", servers: [{ server_id: s.id, tools: ["echo"] }] });
  await call(page, "POST", "/keys", { name: "Laptop" });
  for (let i = 0; i < 25; i++) await call(page, "POST", "/playground/default/run", { kind: "tool", name: i % 8 ? "mock__echo" : "mock__fail", arguments: { text: "x" } });
  const looks = [
    { name: "en-light", language: "en", theme: "light", size: { width: 1360, height: 860 } },
    { name: "ar-dark", language: "ar", theme: "dark", size: { width: 1360, height: 860 } },
    { name: "ar-phone", language: "ar", theme: "light", size: { width: 390, height: 800 } },
  ];
  for (const look of looks) {
    await page.setViewportSize(look.size);
    await page.evaluate(([l, t]) => (localStorage.setItem("language", l!), localStorage.setItem("theme", t!)), [look.language, look.theme]);
    for (const path of [...pages, `/servers/${s.id}`]) {
      await page.goto(hub.url + path);
      await expect(page.locator("main h1")).toBeVisible();
      await expect(page.getByRole("status", { name: /Loading|جارٍ التحميل/ })).toHaveCount(0);
      expect(await page.evaluate(() => document.documentElement.dir)).toBe(look.language === "ar" ? "rtl" : "ltr");
      const wide = await page.evaluate(() => {
        const root = document.documentElement;
        if (root.scrollWidth <= root.clientWidth) return [];
        return [...document.querySelectorAll("body *")].filter((e) => e.getBoundingClientRect().left < -1 || e.getBoundingClientRect().right > root.clientWidth + 1).map((e) => `${e.tagName} ${e.className}`).slice(0, 4);
      });
      expect.soft(wide, `${path} is wider than the screen in ${look.name}`).toEqual([]);
      if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/${look.name}${path.replace(/[/?=]/g, "_").slice(0, 40)}.png` });
    }
  }
});
