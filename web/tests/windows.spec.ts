import { mkdtempSync, realpathSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { chromium, type Page } from "@playwright/test";
import { call, expect, fits, signIn, test } from "./hub";

const real = process.platform === "win32";
const day = 86_400_000;
const now = Date.now();

/** Answers of a computer that does not exist, so the pages can be looked at on Linux. On Windows this computer answers itself. */
const answers: Record<string, unknown> = {
  windows_system_status: {
    cpu: { percent: 23, threads: 16 },
    memory: { total: 34_359_738_368, used: 12_884_901_888, available: 21_474_836_480, percent: 37 },
    disks: [
      { mount: "C:", label: "System", format: "NTFS", total: 1_000_000_000_000, used: 910_000_000_000, available: 90_000_000_000, percent: 91 },
      { mount: "D:", label: "Data", format: "NTFS", total: 4_000_000_000_000, used: 1_000_000_000_000, available: 3_000_000_000_000, percent: 25 },
    ],
    uptime: { seconds: 200_000, booted_at: now - 200_000_000 },
    user: "DESKTOP\\user",
    reboot: { pending: true, reasons: ["Windows Update"] },
  },
  windows_gpu_info: { gpus: [{ name: "Example Graphics 4000", driver: "31.0.15.1", resolution: "2560 x 1440" }] },
  windows_network_info: { adapters: [{ name: "Ethernet", description: "Example Gigabit Network Connection with a long name", up: true, speed: 1_000_000_000, mac: "00-00-5E-00-53-01", addresses: ["192.0.2.10/24", "2001:db8::10/64"], gateways: ["192.0.2.1"], dns: ["192.0.2.1"], received: 1e10, sent: 2e9 }] },
  windows_list_processes: { total: 2, processes: [{ pid: 4, name: "System", cpu: 1, memory: 1e6, started_at: null, critical: true, session: 0 }, { pid: 4312, name: "notepad", cpu: 0.2, memory: 4e7, started_at: now - 9e6, session: 1 }] },
  windows_list_services: { services: [{ name: "Spooler", display_name: "Print Spooler", state: "running", startup: "automatic" }, { name: "wuauserv", display_name: "Windows Update", state: "stopped", startup: "manual" }] },
  windows_list_applications: { applications: [{ name: "Example Application with a rather long name (x64 en-US)", version: "128.0.1", publisher: "Example Publisher", installed: "2026-05-01", size: 2e8, scope: "machine" }] },
  windows_list_drives: { drives: [{ name: "C:\\", kind: "Fixed", ready: true, label: "System", format: "NTFS", total: 1e12, free: 9e10, available: 9e10 }], allowed: ["C:\\Shared"] },
  windows_list_directory: { path: "C:\\Shared", total: 2, next_offset: null, entries: [{ name: "Reports", kind: "folder", size: null, modified: now - day }, { name: "list.txt", kind: "file", size: 1234, modified: now - day, read_only: true }] },
  windows_update_history: { history: [{ title: "2026-12 Cumulative Update for Windows 11 Version 24H2 for x64-based Systems (KB5000001)", date: now - 9 * day, action: "install", result: "succeeded" }], installed: [{ kb: "KB5000001", kind: "Security Update", installed: now - 9 * day }] },
  windows_pending_reboot: { pending: true, reasons: ["Windows Update"] },
  windows_event_logs: { more: true, events: [{ time: now - 60_000, log: "System", level: "error", id: 7031, source: "Service Control Manager", record: 99, message: "The Example service terminated unexpectedly. It has done this 1 time(s)." }] },
  windows_list_tasks: { tasks: [{ path: "\\Example\\Nightly backup", name: "Nightly backup", state: "ready", enabled: true, last_run: now - day, next_run: now + day, last_result: 0, missed: 0 }] },
};
const facts = { os: "Microsoft Windows 11 Pro", version: "24H2", build: "26100.1", hostname: "DESKTOP", user: "DESKTOP\\user", architecture: "x64", powershell: "5.1.26100.1", admin: false, updates_pending: 3 };

async function pretend(page: Page) {
  await page.route("**/api/v1/native/run", async (r) => {
    const { op } = r.request().postDataJSON();
    return op in answers ? r.fulfill({ json: answers[op] }) : r.continue();
  });
  const alive = (x: any) => (x.manager === "windows" ? { ...x, facts, connection: { state: "connected", since: now - 60_000, latency_ms: 0.8, active: 0, reconnects: 0 }, sample: { at: now, values: answers.windows_system_status } } : x);
  await page.route(/\/api\/v1\/native\/targets(\?.*|\/[0-9a-f]{32})?$/, async (r) => {
    if (r.request().method() !== "GET") return r.continue();
    const a = await r.fetch();
    const v = await a.json();
    return r.fulfill({ json: Array.isArray(v) ? v.map(alive) : alive(v) });
  });
}

test("the Windows pages fit in both languages, themes and on a phone", async ({ page, hub }) => {
  test.setTimeout(400_000);
  await signIn(page, hub);
  await call(page, "POST", "/servers/native-windows/enabled", { enabled: true });
  const common = { manager: "windows", name: "Desk", rule: { profile: "operator" }, config: { allowed_paths: [real ? process.env.TEMP : "C:\\Shared"], monitor: real } };
  const x = await call(page, "POST", "/native/targets", real ? { ...common, local: true } : { ...common, host: "192.0.2.10", username: "user", auth: "password", secret: { password: "not a real one" } });
  if (!real) await pretend(page);
  await fits(page, hub, [
    ...["overview", "computers", "system", "processes", "services", "applications", "files", "updates", "events", "tasks", "history", "settings"].map((t) => `/windows?tab=${t}`),
    ...["overview", "processes", "services", "applications", "files", "updates", "events", "tasks", "commands", "history"].map((t) => `/windows/${x.id}?tab=${t}`),
  ]);
  await page.unrouteAll({ behavior: "ignoreErrors" });
  await call(page, "DELETE", `/native/targets/${x.id}`);
});

test("this Windows computer answers on every page", async ({ page, hub }) => {
  test.skip(!real, "needs Windows");
  test.setTimeout(400_000);
  await signIn(page, hub);
  await call(page, "POST", "/servers/native-windows/enabled", { enabled: true });
  await page.goto(`${hub.url}/windows?tab=computers`);
  await page.getByRole("button", { name: "Add computer" }).first().click();
  const add = page.getByRole("dialog");
  await add.getByLabel("Connection type").click();
  await page.getByRole("option", { name: "This computer, where the hub runs" }).click();
  await add.getByLabel("Computer name").fill("Here");
  await add.getByRole("button", { name: "Test and detect system" }).click();
  await expect(add.getByText("Connection works")).toBeVisible({ timeout: 60_000 });
  await add.getByRole("button", { name: "Save and Connect" }).click();
  await expect(add).toBeHidden({ timeout: 60_000 });
  await page.getByRole("link", { name: "Here" }).click();
  const slow = { timeout: 60_000 };
  const go = (tab: string) => page.getByRole("tab", { name: tab, exact: true }).click();
  await expect(page.getByText("Logical processors").first()).toBeVisible(slow);
  await go("Processes");
  await expect(page.getByText("hkmcp-hub", { exact: true }).first()).toBeVisible(slow);
  await go("Services");
  await page.getByPlaceholder("Search services").fill("EventLog");
  await expect(page.getByText("Windows Event Log", { exact: true })).toBeVisible(slow);
  await go("Applications");
  await expect(page.getByRole("columnheader", { name: /Publisher/ })).toBeVisible(slow);
  await go("Event Viewer");
  await expect(page.getByRole("cell").first()).toBeVisible(slow);
  await go("Scheduled Tasks");
  await expect(page.getByRole("cell").first()).toBeVisible(slow);
  await go("PowerShell");
  await page.getByLabel("PowerShell code").fill("6 * 7");
  await page.getByRole("button", { name: "Run", exact: true }).click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Run" }).click();
  await expect(page.getByText("42", { exact: true })).toBeVisible(slow);
  // A file arrives whole, in the browser that Windows comes with too.
  const dir = mkdtempSync(join(tmpdir(), "hub-files-"));
  writeFileSync(join(dir, "report.bin"), Buffer.alloc(3_000_001, 7));
  const [here] = await call(page, "GET", "/native/targets");
  const edge = await chromium.launch({ channel: "msedge" });
  try {
    for (const p of [page, await (await edge.newContext({ storageState: await page.context().storageState() })).newPage()]) {
      await p.goto(`${hub.url}/windows/${here.id}?tab=files`);
      // From the list of drives.
      await p.getByRole("button", { name: "Type a path" }).click(slow);
      await p.getByLabel("Folder", { exact: true }).fill(realpathSync.native(dir));
      await p.keyboard.press("Enter");
      await p.getByRole("button", { name: "Actions for report.bin" }).click(slow);
      const [got] = await Promise.all([p.waitForEvent("download"), p.getByRole("menuitem", { name: "Download" }).click()]);
      expect(statSync(await got.path()).size).toBe(3_000_001);
    }
  } finally {
    await edge.close();
    rmSync(dir, { recursive: true, force: true });
  }
  for (const x of await call(page, "GET", "/native/targets")) await call(page, "DELETE", `/native/targets/${x.id}`);
});
