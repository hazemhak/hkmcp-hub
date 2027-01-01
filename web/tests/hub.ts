import { type ChildProcess, spawn } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test as base, expect, type Page } from "@playwright/test";

const bin = join(import.meta.dirname, "../../target", process.env.HKMCP_PROFILE ?? "debug");
export const mock = join(bin, "mock-mcp");
export const PASSWORD = "a long test password";

export const freePort = () =>
  new Promise<number>((ok) => {
    const s = createServer().listen(0, "127.0.0.1", () => {
      const { port } = s.address() as { port: number };
      s.close(() => ok(port));
    });
  });

export class Hub {
  dir = mkdtempSync(join(tmpdir(), "hkmcp-ui-"));
  proc?: ChildProcess;
  csrf = "";
  constructor(public port: number, public env: Record<string, string> = {}) {}
  get url() {
    return `http://127.0.0.1:${this.port}`;
  }
  async start() {
    this.proc = spawn(join(bin, process.platform === "win32" ? "hkmcp-hub.exe" : "hkmcp-hub"), ["--data-dir", this.dir, "run"], { env: { ...process.env, HKMCP_BIND: "127.0.0.1", HKMCP_PORT: String(this.port), ...this.env }, stdio: "ignore" });
    await expect.poll(() => fetch(`${this.url}/health`).then((r) => r.ok, () => false), { timeout: 15_000 }).toBe(true);
  }
  get token() {
    return readFileSync(join(this.dir, "setup-token"), "utf8").trim();
  }
  stop() {
    this.proc?.kill("SIGKILL");
    // Windows lets go of the database a moment after the program has ended.
    rmSync(this.dir, { recursive: true, force: true, maxRetries: 20, retryDelay: 100 });
  }
}

/** Calls the API with the page's own session. */
export async function call(page: Page, method: string, path: string, body?: unknown) {
  return page.evaluate(
    async ([method, path, body]) => {
      const s = await (await fetch("/api/v1/auth/state")).json();
      const r = await fetch(`/api/v1${path}`, { method: method as string, headers: { "content-type": "application/json", "x-csrf-token": s.csrf ?? "" }, body: body === null ? undefined : JSON.stringify(body) });
      const v = JSON.parse((await r.text()) || "null");
      if (!r.ok) throw new Error(`${method} ${path}: ${JSON.stringify(v)}`);
      return v;
    },
    [method, path, body ?? null] as const,
  );
}

/** One hub per worker, so files share it in any order. Any script error or failed render fails the test. */
export const test = base.extend<{ quiet: void }, { hub: Hub }>({
  hub: [
    async ({}, use) => {
      const hub = new Hub(await freePort());
      await hub.start();
      await use(hub);
      hub.stop();
    },
    { scope: "worker" },
  ],
  quiet: [
    async ({ page }, use) => {
      const errors: string[] = [];
      page.on("pageerror", (e) => errors.push(e.message));
      page.on("console", (m) => m.type() === "error" && !m.text().startsWith("Failed to load resource") && !m.text().includes("net::ERR") && errors.push(m.text()));
      await use();
      expect(errors).toEqual([]);
    },
    { auto: true },
  ],
});
export { expect };

export async function signIn(page: Page, hub: Hub) {
  await page.goto(hub.url);
  const first = await fetch(`${hub.url}/api/v1/auth/state`).then((r) => r.json()).then((s) => s.needs_setup);
  if (first) {
    await page.goto(`${hub.url}/setup?token=${hub.token}`);
    await page.getByLabel("Password", { exact: true }).fill(PASSWORD);
    await page.getByLabel("Password again").fill(PASSWORD);
    await page.getByRole("button", { name: "Create and sign in" }).click();
  } else {
    await page.getByLabel("User name").fill("admin");
    await page.getByLabel("Password", { exact: true }).fill(PASSWORD);
    await page.getByRole("button", { name: "Sign in" }).click();
  }
  await expect(page.getByRole("heading", { name: "Overview" })).toBeVisible();
  if (first) {
    // Files share a hub, so more people sign in within a minute than at home. tests/security.rs checks the limit.
    const { settings } = await call(page, "GET", "/settings");
    await call(page, "PUT", "/settings", { settings: { ...settings, security: { ...settings.security, login_attempts_per_minute: 1000 } } });
  }
  // The tests do not need the official catalog, so they do not load its servers.
  await call(page, "PATCH", "/registries/official", { enabled: false });
}

/** Lets servers run the mock MCP server that the tests use. */
export async function allowMock(page: Page) {
  const { settings } = await call(page, "GET", "/settings");
  if (settings.security.allowed_commands.includes(mock)) return;
  settings.security.allowed_commands.push(mock);
  await call(page, "PUT", "/settings", { settings });
}

export async function pick(page: Page, name: string, option: string | RegExp) {
  await page.getByRole("combobox", { name }).click();
  await page.getByRole("option", { name: option, exact: true }).click();
}

/** A server that runs the mock, with its tools read. */
export async function addMock(page: Page, name: string): Promise<string> {
  await allowMock(page);
  const { id } = await call(page, "POST", "/servers", { name, kind: "stdio", config: { command: mock, args: [], lazy: true } });
  await call(page, "POST", `/servers/${id}/refresh`);
  return id;
}

/** One MCP request, sent the way a client sends it. */
export async function mcp(hub: Hub, path: string, token: string, method: string, params: object = {}) {
  const send = (body: object, session?: string | null) =>
    fetch(`${hub.url}/mcp${path}`, {
      method: "POST",
      headers: { "content-type": "application/json", accept: "application/json, text/event-stream", authorization: `Bearer ${token}`, ...(session && { "mcp-session-id": session }) },
      body: JSON.stringify({ jsonrpc: "2.0", ...body }),
    });
  const hello = await send({ id: 0, method: "initialize", params: { protocolVersion: "2025-11-25", capabilities: {}, clientInfo: { name: "test", version: "1" } } });
  if (!hello.ok) return { status: hello.status };
  await hello.text();
  const session = hello.headers.get("mcp-session-id");
  await send({ method: "notifications/initialized" }, session);
  const r = await send({ id: 1, method, params }, session);
  const text = await r.text();
  const data = text.startsWith("{") ? text : (text.split("\n").findLast((l) => l.startsWith("data: {"))?.slice(6) ?? "{}");
  return { status: r.status, ...JSON.parse(data) };
}

export const shot = (page: Page, name: string) => (process.env.SHOTS ? page.screenshot({ path: `${process.env.SHOTS}/${name}.png` }) : undefined);

/** Opens pages in every look and checks that nothing is wider than the screen. Set SHOTS=folder to keep pictures. */
export async function fits(page: Page, hub: Hub, pages: string[], ready?: () => Promise<unknown>) {
  for (const look of [
    { name: "en-light", language: "en", theme: "light", size: { width: 1360, height: 860 } },
    { name: "ar-dark", language: "ar", theme: "dark", size: { width: 1360, height: 860 } },
    { name: "ar-phone", language: "ar", theme: "light", size: { width: 390, height: 800 } },
  ]) {
    await page.setViewportSize(look.size);
    await page.evaluate(([l, t]) => (localStorage.setItem("language", l!), localStorage.setItem("theme", t!)), [look.language, look.theme]);
    for (const path of pages) {
      await page.goto(hub.url + path);
      await expect(page.locator("main h1")).toBeVisible();
      await expect(page.getByRole("status", { name: /Loading|جارٍ التحميل/ })).toHaveCount(0, { timeout: 60_000 }); // Package lists of a machine with many packages take seconds.
      await ready?.();
      if (process.env.SHOTS) await page.waitForTimeout(500);
      const wide = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
      expect.soft(wide, `${path} is wider than the screen in ${look.name}`).toBeLessThanOrEqual(0);
      await shot(page, look.name + path.replace(/[0-9a-f]{32}/, "one").replace(/[/?=&]/g, "_"));
    }
  }
}
