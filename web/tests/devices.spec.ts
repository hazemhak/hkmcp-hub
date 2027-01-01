import { type ChildProcess, spawn } from "node:child_process";
import { join } from "node:path";
import type { Page } from "@playwright/test";
import { call, expect, fits, freePort, type Hub, mcp, pick, shot, signIn, test } from "./hub";

const bin = join(import.meta.dirname, "../../target", process.env.HKMCP_PROFILE ?? "debug", "examples", process.platform === "win32" ? "mock-nas.exe" : "mock-nas");

/** The stand-in NAS of the hub's own tests: a few of DSM's functions, with a certificate that nobody signed. */
class Nas {
  proc?: ChildProcess;
  port = 0;
  fingerprint = "";
  async start() {
    this.proc = spawn(bin, [], { stdio: ["ignore", "pipe", "inherit"] });
    const line = await new Promise<string>((ok, no) => {
      this.proc!.on("error", no);
      this.proc!.stdout!.once("data", (d) => ok(String(d)));
    });
    [this.port, this.fingerprint] = [Number(line.trim().split(" ")[0]), line.trim().split(" ")[1]!];
  }
  stop() {
    this.proc?.kill("SIGKILL");
  }
}
const tools = async (hub: Hub, key: string) => ((await mcp(hub, "", key, "tools/list")).result.tools as { name: string }[]).map((x) => x.name);

test("a NAS is added, and AI apps see it only after its box is ticked", async ({ page, hub }) => {
  const nas = new Nas();
  await nas.start();
  try {
    await signIn(page, hub);
    // From the library: turns the service on and opens the form.
    await page.goto(`${hub.url}/library`);
    await page.getByRole("button", { name: "Add a device to Synology NAS" }).click();
    const add = page.getByRole("dialog");
    await expect(add.getByLabel("Port", { exact: true })).toHaveValue("5001");
    await expect(add.getByRole("switch", { name: "Allow MCP access" })).not.toBeChecked();
    await add.getByLabel("Name of the NAS").fill("Shelf");
    await add.getByLabel("IP address or hostname").fill("127.0.0.1");
    await add.getByLabel("Port", { exact: true }).fill(String(nas.port));
    await add.getByLabel("Username").fill("hub");
    await add.getByLabel("Password", { exact: true }).fill("nas secret pass");
    await add.getByRole("button", { name: "Test and detect system" }).click();
    await expect(add.getByText(nas.fingerprint)).toBeVisible();
    await shot(page, "nas-certificate");
    await add.getByLabel("I compared the fingerprint and it is the right one").check();
    await add.getByRole("button", { name: "Trust this certificate" }).click();
    await expect(add.getByText("Connection works")).toBeVisible();
    await add.getByRole("button", { name: "Save and Connect" }).click();
    await expect(add).toBeHidden();
    const row = page.getByRole("row", { name: /Shelf/ });
    await expect(row.getByText("Connected")).toBeVisible();

    // An app knows nothing of it until the box is ticked, and nothing any more after that.
    const { token } = await call(page, "POST", "/keys", { name: "Assistant" });
    const ask = () => mcp(hub, "", token, "tools/call", { name: "synology_system", arguments: { action: "status", device_id: "Shelf" } }).then((r) => JSON.stringify(r));
    expect(await tools(hub, token)).toContain("synology_devices");
    expect(await ask()).toContain('"isError":true');
    await row.getByRole("checkbox", { name: "Allow MCP access to Shelf" }).click();
    await expect(page.getByText("AI apps may use Shelf now")).toBeVisible();
    expect(await ask()).not.toContain('"isError":true');

    await page.getByRole("link", { name: "Device Access" }).click();
    const there = page.getByRole("row", { name: /Shelf/ });
    await expect(there.getByRole("checkbox")).toBeChecked();
    await expect(there.getByText("Read-only")).toBeVisible();
    await shot(page, "device-access");
    await pick(page, "MCP access", "MCP access off");
    await expect(there).toHaveCount(0);
    await pick(page, "MCP access", "Any MCP access");
    await there.getByRole("checkbox").click();
    await expect(there.getByRole("checkbox")).not.toBeChecked();
    expect(await ask()).toContain('"isError":true');

    // Several at once ask first.
    await call(page, "POST", "/servers/native-ssh/enabled", { enabled: true });
    const box = await call(page, "POST", "/native/targets", { manager: "ssh", name: "Box", host: "192.0.2.10", username: "x", auth: "password", secret: { password: "not a real one" } });
    await page.reload();
    await page.getByRole("button", { name: "Allow all shown" }).click();
    await expect(page.getByRole("alertdialog")).toContainText("Let AI apps use 2 devices?");
    await page.getByRole("alertdialog").getByRole("button", { name: "Allow" }).click();
    await expect(page.getByRole("checkbox", { checked: true })).toHaveCount(2);
    await call(page, "DELETE", `/native/targets/${box.id}`);

    // The page of the NAS, with a change on it.
    await page.goto(`${hub.url}/synology?tab=devices`);
    await page.getByRole("link", { name: "Shelf" }).click();
    await expect(page.getByText("DS1522+")).toBeVisible();
    await page.getByRole("tab", { name: "Files" }).click();
    await page.getByText("docker", { exact: true }).click();
    await expect(page.getByText("/docker", { exact: true }).first()).toBeVisible();
    await page.getByRole("tab", { name: "Packages" }).click();
    await expect(page.getByRole("row", { name: /ContainerManager/ })).toBeVisible();
    await page.getByRole("tab", { name: "Containers" }).click();
    await expect(page.getByRole("row", { name: /web/ }).first()).toBeVisible();

    // Custom Mode: only what is ticked, without a restart.
    await page.goto(`${hub.url}/synology?tab=settings&section=tools`);
    await page.getByRole("radio", { name: /^Full Mode/ }).click();
    await page.getByRole("button", { name: "Save and apply" }).first().click();
    await expect.poll(() => tools(hub, token)).toContain("synology_list_disks");
    await page.getByRole("radio", { name: /^Custom Mode/ }).click();
    await page.getByRole("button", { name: "None of them" }).first().click();
    await page.getByPlaceholder("Search", { exact: true }).fill("synology_list_disks");
    await page.getByRole("checkbox", { name: /synology_list_disks/ }).click();
    await shot(page, "custom-mode");
    await page.getByRole("button", { name: "Save and apply" }).first().click();
    await expect.poll(async () => (await tools(hub, token)).filter((x) => x.startsWith("synology_"))).toEqual(["synology_list_disks"]);
    await page.getByRole("radio", { name: /^As set for all services/ }).click();
    await page.getByRole("button", { name: "Save and apply" }).first().click();
    await expect.poll(() => tools(hub, token)).toContain("synology_storage");

    const id = (await call(page, "GET", "/native/targets?manager=synology"))[0].id;
    await call(page, "DELETE", `/native/targets/${id}`);
  } finally {
    nas.stop();
  }
});

const common = { host: "127.0.0.1", auth: "password", rule: { profile: "administrator" }, mcp_enabled: true };
async function addDevice(page: Page, x: any): Promise<string> {
  const key = await call(page, "POST", "/native/test", x).then(() => null, (e) => /"key":"([^"]+)"/.exec(String(e).replaceAll('\\"', '"'))?.[1] ?? null);
  return (await call(page, "POST", "/native/targets", { ...x, host_key: key })).id;
}

test("the Synology pages fit everywhere", async ({ page, hub }) => {
  test.setTimeout(300_000);
  const nas = new Nas();
  await nas.start();
  try {
    await signIn(page, hub);
    await call(page, "POST", "/servers/native-synology/enabled", { enabled: true });
    const id = await addDevice(page, { ...common, manager: "synology", name: "A NAS with quite a long name", port: nas.port, username: "hub", secret: { password: "nas secret pass" } });
    await fits(page, hub, [
      "/devices",
      ...["overview", "devices", "work", "history", "settings", "settings&section=tools"].map((t) => `/synology?tab=${t}`),
      ...["overview", "storage", "files", "users", "packages", "containers", "backup", "network", "cameras", "drive", "photos", "downloads", "logs", "functions", "work", "history"].map((t) => `/synology/${id}?tab=${t}`),
    ]);
    await call(page, "DELETE", `/native/targets/${id}`);
  } finally {
    nas.stop();
  }
});

test("the ESXi and infrastructure pages fit everywhere", async ({ page, hub }) => {
  test.setTimeout(300_000);
  await signIn(page, hub);
  for (const s of ["esxi", "infrastructure"]) await call(page, "POST", `/servers/native-${s}/enabled`, { enabled: true });
  const pages = [...["overview", "backups", "work", "history", "settings"].map((t) => `/infrastructure?tab=${t}`), ...["overview", "hosts", "images", "profiles", "work", "history", "settings"].map((t) => `/esxi?tab=${t}`)];
  // VMware's simulator of a host, when it is there. See BUILD.md.
  const vcsim = process.env.HKMCP_TEST_VCSIM;
  const port = await freePort();
  const sim = vcsim ? spawn(vcsim, ["-esx", "-username", "root", "-password", "host secret pass", "-l", `127.0.0.1:${port}`], { stdio: "ignore" }) : undefined;
  try {
    let id = "";
    if (sim) {
      await page.waitForTimeout(1500);
      id = await addDevice(page, { ...common, manager: "esxi", name: "Host", port, username: "root", secret: { password: "host secret pass" } });
      pages.push(...["overview", "machines", "snapshots", "storage", "networks", "hardware", "isos", "backups", "work", "logs", "history"].map((t) => `/esxi/${id}?tab=${t}`));
    }
    await fits(page, hub, pages);
    if (id) await call(page, "DELETE", `/native/targets/${id}`);
    for (const s of ["esxi", "infrastructure"]) await call(page, "POST", `/servers/native-${s}/enabled`, { enabled: false });
  } finally {
    sim?.kill("SIGKILL");
  }
});
