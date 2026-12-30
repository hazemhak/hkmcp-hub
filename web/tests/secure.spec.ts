import { type ChildProcess, execFileSync, spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Page } from "@playwright/test";
import { call, expect, freePort, Hub, mock, signIn, test as base } from "./hub";

// Tailscale, cloudflared and both providers are stand-ins (tests/support/mock_access.rs). The hub and its root service are real.
const program = mock.replace("mock-mcp", "mock-access");
const test = base.extend<{ lab: Hub }>({
  lab: async ({}, ready) => {
    const dir = mkdtempSync(join(tmpdir(), "hkmcp-access-"));
    const port = await freePort();
    execFileSync(program, ["setup", dir]);
    const env = { HKMCP_TEST_ACCESS: dir, HKMCP_TEST_TAILSCALE_API: `http://127.0.0.1:${port}/ts`, HKMCP_TEST_CLOUDFLARE_API: `http://127.0.0.1:${port}/cf` };
    const hub = new Hub(await freePort(), env);
    const more: ChildProcess[] = [spawn(program, ["api", String(port)])];
    await hub.start();
    more.push(spawn(program.replace("mock-access", "hkmcp-hub"), ["--data-dir", hub.dir, "access-helper"], { env: { ...process.env, ...env } }));
    await ready(hub);
    more.forEach((p) => p.kill("SIGKILL"));
    hub.stop();
    rmSync(dir, { recursive: true, force: true });
  },
});
test.skip(process.platform !== "linux", "Linux only");

const looks = [
  { name: "en-light", language: "en", theme: "light", size: { width: 1360, height: 860 } },
  { name: "ar-dark", language: "ar", theme: "dark", size: { width: 1360, height: 860 } },
  { name: "ar-phone", language: "ar", theme: "light", size: { width: 390, height: 800 } },
];
/** Opens pages in every look and checks that nothing is wider than the screen. SHOTS=folder keeps pictures. */
async function fits(page: Page, hub: Hub, paths: string[]) {
  for (const look of looks) {
    await page.setViewportSize(look.size);
    await page.evaluate(([l, t]) => (localStorage.setItem("language", l!), localStorage.setItem("theme", t!)), [look.language, look.theme]);
    for (const path of paths) {
      await page.goto(hub.url + path);
      await expect(page.locator("main h1")).toBeVisible();
      await expect(page.getByRole("status", { name: /Loading|جارٍ التحميل/ })).toHaveCount(0);
      expect.soft(await page.evaluate(() => document.documentElement.scrollWidth <= document.documentElement.clientWidth), `${path} in ${look.name}`).toBe(true);
      if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/${look.name}${path.replace(/[/?=]/g, "_")}.png`, fullPage: true });
    }
  }
  await page.setViewportSize(looks[0]!.size);
  await page.evaluate(() => localStorage.setItem("language", "en"));
}

test("Tailscale: install, sign in, devices and a public address", async ({ page, lab }) => {
  await signIn(page, lab);
  await page.getByRole("link", { name: "Tailscale" }).click();
  await page.getByRole("button", { name: "Install Tailscale" }).click();
  await page.getByRole("button", { name: "Sign in with the browser" }).click();
  await expect(page.getByRole("link", { name: "Open the sign-in page" })).toHaveAttribute("href", "https://login.tailscale.com/a/1234567890");
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/sign-in.png` });
  await page.getByRole("button", { name: "Use an invitation key instead" }).click();
  await page.getByLabel("Invitation key").fill("tskey-auth-good");
  await page.getByRole("button", { name: "Join" }).click();

  // Devices, with search and filter.
  await expect(page.getByText("4 devices")).toBeVisible();
  await expect(page.getByText("3 online now")).toBeVisible();
  await page.getByPlaceholder("Search devices").fill("tag:router");
  await expect(page.getByRole("button", { name: "phone", exact: true })).toHaveCount(0);
  await page.getByRole("button", { name: "Actions for office-router" }).click();
  await page.getByRole("menuitem", { name: "Use as exit node" }).click();
  await page.getByRole("button", { name: "Undo now" }).click();
  await expect(page.getByRole("button", { name: "Undo now" })).toHaveCount(0);
  await page.getByPlaceholder("Search devices").fill("phone");
  await page.getByRole("button", { name: "phone", exact: true }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Ping" }).click();
  await expect(page.getByText(/4 ms.*directly/)).toBeVisible();
  await page.keyboard.press("Escape");

  // Funnel: a warning, Tailscale's own question, then the address.
  await page.getByRole("tab", { name: "Secure address" }).click();
  const funnel = page.getByRole("switch", { name: /Tailscale Funnel/ });
  await funnel.click();
  await expect(page.getByText("Your account has no two-factor sign-in yet.")).toBeVisible();
  await page.getByRole("button", { name: "Open to the internet" }).click();
  await expect(page.getByRole("link", { name: "Turn it on at Tailscale" })).toBeVisible();
  await funnel.click();
  await page.getByRole("button", { name: "Open to the internet" }).click();
  await expect(funnel).toBeChecked();
  await expect(page.getByRole("link", { name: "https://hub.tail1234.ts.net" })).toBeVisible();
  // It cannot answer in the test, so the hub must not offer it as its public address.
  await expect(page.getByText("Does not answer yet")).toBeVisible({ timeout: 30_000 });
  await expect(page.getByRole("button", { name: "Use as the hub's public address" })).toBeDisabled();

  // The account.
  await page.getByRole("tab", { name: "Account" }).click();
  await page.getByRole("button", { name: "Add an account key" }).click();
  await page.getByLabel("Client ID").fill("c1");
  await page.getByLabel("Client secret").fill("tskey-client-good");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByText("guest@example.com")).toBeVisible();
  await page.getByRole("button", { name: "New key" }).click();
  await page.getByRole("button", { name: "Create", exact: true }).click();
  await expect(page.getByText("sudo tailscale up --auth-key=tskey-auth-kNew1")).toBeVisible();
  await page.getByRole("button", { name: "Done" }).click();
  await page.getByRole("tab", { name: "Devices" }).click();
  await page.getByRole("button", { name: "Actions for new-tv" }).click();
  await page.getByRole("menuitem", { name: "Approve" }).click();
  await expect(page.getByText("Waits for approval")).toHaveCount(0);

  await fits(page, lab, ["/tailscale", ...["address", "computer", "account", "health"].map((t) => `/tailscale?tab=${t}`)]);
});

test("Cloudflare Tunnel: from the key to an address, and away again", async ({ page, lab }) => {
  await signIn(page, lab);
  await page.getByRole("link", { name: "Cloudflare Tunnel" }).click();
  await expect(page.getByRole("link", { name: "Open the Tailscale page" })).toBeVisible();
  await page.getByRole("button", { name: "Install cloudflared" }).click();
  await page.getByLabel("API token").fill("cf-good-key-0123456789");
  await page.getByRole("button", { name: "Save and check" }).click();
  await page.getByLabel("Name", { exact: true }).fill("taken");
  await expect(page.getByText("https://taken.example.com")).toBeVisible();
  if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/setup.png` });
  await page.getByRole("button", { name: "Make the tunnel" }).click();
  await page.getByRole("button", { name: "Open to the internet" }).click();
  // The name leads somewhere else, so it is only replaced after a question.
  await expect(page.getByText("taken.example.com already leads to 203.0.113.5")).toBeVisible();
  await page.getByRole("button", { name: "Cancel" }).click();
  await page.getByLabel("Name", { exact: true }).fill("hub");
  await page.getByRole("button", { name: "Make the tunnel" }).click();
  await page.getByRole("button", { name: "Open to the internet" }).click();
  await expect(page.getByRole("link", { name: "https://hub.example.com" })).toBeVisible();

  await page.getByRole("button", { name: "Add an address" }).click();
  await page.getByLabel("Name", { exact: true }).fill("nas");
  await page.getByLabel(/Address of the service/).fill("https://192.168.1.10:5001");
  await page.getByRole("switch", { name: /Accept any certificate/ }).click();
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await page.getByRole("button", { name: "Open to the internet" }).click();
  await expect(page.getByRole("cell", { name: "https://192.168.1.10:5001" })).toBeVisible();
  await fits(page, lab, ["/cloudflare"]);
  await page.goto(`${lab.url}/cloudflare`);
  await page.getByRole("button", { name: "Delete the tunnel" }).click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Remove" }).click();
  await expect(page.getByText("Make a tunnel for the hub")).toBeVisible();
});

test("others than administrators do not see the pages", async ({ page, lab }) => {
  await signIn(page, lab);
  await call(page, "POST", "/users", { username: "olga", password: "another long password", role: "operator" });
  await call(page, "POST", "/auth/logout");
  await page.goto(lab.url);
  await page.getByLabel("User name").fill("olga");
  await page.getByLabel("Password", { exact: true }).fill("another long password");
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.getByRole("link", { name: "MCP Servers" })).toBeVisible();
  await expect(page.getByRole("link", { name: "Tailscale" })).toHaveCount(0);
  await page.goto(`${lab.url}/tailscale`);
  await expect(page.getByText("Your role cannot open this page.")).toBeVisible();
});

test("In Docker both pages explain what to do", async ({ page }) => {
  const hub = new Hub(await freePort(), { HKMCP_DOCKER: "1" });
  await hub.start();
  try {
    await signIn(page, hub);
    for (const [path, name] of [["/tailscale", "Tailscale"], ["/cloudflare", "cloudflared"]] as const) {
      await page.goto(hub.url + path);
      await expect(page.getByText(`Use ${name} with this hub`)).toBeVisible();
      await expect(page.getByText(`this page cannot control ${name}`)).toBeVisible();
      await expect(page.getByRole("link", { name: "Instructions of the maker" })).toBeVisible();
      await expect(page.getByRole("button", { name: `Install ${name}` })).toHaveCount(0);
    }
    await fits(page, hub, ["/tailscale", "/cloudflare"]);
  } finally {
    hub.stop();
  }
});
