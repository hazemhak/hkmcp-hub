import { addMock, call, expect, freePort, pick, signIn, test } from "./hub";

test("settings: save, history, go back", async ({ page, hub }) => {
  await signIn(page, hub);
  await page.goto(`${hub.url}/settings`);
  await expect(page.getByRole("button", { name: "Save and apply" })).toBeDisabled();
  await page.getByLabel("Name of this hub").fill("Kitchen hub");
  await page.getByRole("button", { name: "Save and apply" }).click();
  await expect(page.getByText("Saved and in use")).toBeVisible();
  await expect(page.getByText("Kitchen hub").first()).toBeVisible();
  for (const tab of ["Performance", "Marketplace", "Logs", "Backups", "Updates", "Security"]) {
    await page.getByRole("tab", { name: tab }).click();
    const panel = page.getByRole("tabpanel", { name: tab });
    await expect(panel).toBeVisible();
    const field = panel.locator("input[type=number]").first();
    if (await field.count()) {
      const was = await field.inputValue();
      await field.fill(String(Number(was) + 1));
      await page.getByRole("button", { name: "Undo changes" }).click();
      await expect(field).toHaveValue(was);
    }
  }
  await page.getByRole("tab", { name: "History" }).click();
  await page.getByRole("button", { name: "Go back to before this" }).first().click();
  await page.getByRole("button", { name: "Go back", exact: true }).click();
  await expect(page.getByText(/earlier settings/i)).toBeVisible();
  expect((await call(page, "GET", "/settings")).settings.general.server_name).toBe("HKMCP Hub");
});

test("a new port is tried first and kept only when confirmed there", async ({ page, hub }) => {
  await signIn(page, hub);
  const port = await freePort();
  await page.goto(`${hub.url}/settings?tab=network`);
  await page.getByLabel("Dashboard port").fill(String(port));
  await page.getByRole("button", { name: "Check", exact: true }).first().click();
  await expect(page.getByText("Free", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: "Try the new settings" }).click();
  await page.getByRole("button", { name: "Try them" }).click();
  await expect(page.getByText(/New network settings are being tried/)).toBeVisible();
  await page.goto(`http://127.0.0.1:${port}/`);
  if (await page.getByRole("button", { name: "Sign in" }).isVisible()) await signIn(page, Object.assign(Object.create(Object.getPrototypeOf(hub)), hub, { port }));
  await page.getByRole("button", { name: "Keep settings" }).click();
  await expect(page.getByText("The new network settings are kept")).toBeVisible();
  hub.port = port;
  expect((await call(page, "GET", "/settings")).settings.network.port).toBe(port);
});

test("backup, restore and restart", async ({ page, hub }) => {
  await signIn(page, hub);
  await page.goto(`${hub.url}/backups`);
  await page.getByRole("button", { name: "Create a backup" }).click();
  await page.getByRole("button", { name: "Create", exact: true }).click();
  await expect(page.getByText("Backup created")).toBeVisible();
  const download = page.waitForEvent("download");
  await page.getByRole("link", { name: "Download" }).first().click();
  const file = await (await download).path();
  await call(page, "POST", "/groups", { slug: "later", name: "Made later" });
  await page.getByLabel("Upload").setInputFiles({ name: "moved.hkbak", mimeType: "application/octet-stream", buffer: (await import("node:fs")).readFileSync(file) });
  await expect(page.getByText(/Uploaded\. Choose Restore/)).toBeVisible();
  await page.getByRole("button", { name: "Restore" }).first().click();
  await page.getByRole("button", { name: "Check the backup" }).click();
  await expect(page.getByText(/Made on .* with version/)).toBeVisible();
  await page.getByRole("button", { name: "Replace everything and restart" }).click();
  await expect(page.getByText("The hub is restarting")).toBeVisible();
  await expect(page.getByRole("button", { name: "Sign in" }).or(page.getByRole("heading", { name: "Overview" })).or(page.getByRole("heading", { name: "Backup and Restore" }))).toBeVisible({ timeout: 30_000 });
  await signIn(page, hub).catch(() => page.goto(hub.url));
  expect((await call(page, "GET", "/groups")).map((g: { slug: string }) => g.slug)).not.toContain("later");
  await page.goto(`${hub.url}/system`);
  await page.getByRole("button", { name: "Restart the hub" }).click();
  await page.getByRole("button", { name: "Restart", exact: true }).click();
  await expect(page.getByText("The hub is restarting")).toBeVisible();
  await expect(page.getByRole("heading", { name: "System Updates" })).toBeVisible({ timeout: 30_000 });
});

test("GitHub token for updates", async ({ page, hub }) => {
  await signIn(page, hub);
  await page.goto(`${hub.url}/settings?tab=updates`);
  await page.getByLabel("GitHub access token").fill("github_pat_example");
  await page.getByRole("button", { name: "Save token" }).click();
  await expect(page.getByText("Token saved")).toBeVisible();
  expect(await call(page, "GET", "/settings")).toMatchObject({ update_token: true, update_repository: "https://github.com/hazemhak/hkmcp-hub" });
  await page.getByRole("button", { name: "Remove token" }).click();
  await expect(page.getByRole("button", { name: "Remove token" })).toHaveCount(0);
});

test("search, language, theme, menu and live logs", async ({ page, hub }) => {
  await signIn(page, hub);
  await addMock(page, "Finder");
  await page.keyboard.press("Control+k");
  await page.getByRole("dialog").getByRole("combobox").or(page.getByRole("dialog").getByRole("textbox")).first().fill("adds two");
  await page.getByRole("option", { name: /add/ }).first().click();
  await expect(page).not.toHaveURL(/\/$/);
  await page.getByRole("button", { name: "Theme" }).click();
  await page.getByRole("menuitem", { name: "Dark" }).click();
  await expect(page.locator("html")).toHaveClass(/dark/);
  await page.getByRole("button", { name: "Collapse menu" }).click();
  await page.getByRole("button", { name: "Expand menu" }).click();
  await page.goto(`${hub.url}/logs`);
  await pick(page, "Level", "Everything");
  await call(page, "PUT", `/servers/${(await call(page, "GET", "/servers"))[0].id}/enabled`, { enabled: false }).catch(() => {});
  await page.goto(`${hub.url}/logs?tab=audit`);
  await expect(page.getByText(/added a server/).first()).toBeVisible();
  await page.getByRole("button", { name: "العربية" }).click();
  await expect(page.getByRole("heading", { name: "السجلات المباشرة" })).toBeVisible();
  await page.getByRole("button", { name: "English" }).click();
  await expect(page.locator("html")).toHaveAttribute("dir", "ltr");
});
