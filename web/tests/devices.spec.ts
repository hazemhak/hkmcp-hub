import { type ChildProcess, spawn } from "node:child_process";
import { join } from "node:path";
import type { Page } from "@playwright/test";
import { call, expect, fits, freePort, type Hub, mcp, pick, shot, signIn, test } from "./hub";

const example = (name: string) => join(import.meta.dirname, "../../target", process.env.HKMCP_PROFILE ?? "debug", "examples", process.platform === "win32" ? `${name}.exe` : name);

/** The stand-in NAS of the hub's own tests: a few of DSM's functions, with a certificate that nobody signed. */
class Nas {
  proc?: ChildProcess;
  port = 0;
  fingerprint = "";
  async start() {
    this.proc = spawn(example("mock-nas"), [], { stdio: ["ignore", "pipe", "inherit"] });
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

test("the screen of a virtual machine is seen and used", async ({ page, hub, browser }) => {
  const vcsim = process.env.HKMCP_TEST_VCSIM;
  test.skip(!vcsim, "needs VMware's simulator of a host, see BUILD.md");
  test.setTimeout(120_000);
  const behind = await freePort();
  const sim = spawn(vcsim!, ["-esx", "-username", "root", "-password", "host secret pass", "-l", `127.0.0.1:${behind}`], { stdio: "ignore" });
  // In front of it, with a small VNC server of its own, or the real one that HKMCP_TEST_VNC names.
  const real = process.env.HKMCP_TEST_VNC;
  const front = spawn(example("mock-esxi"), [String(behind), ...(real ? [real] : [])], { stdio: ["ignore", "pipe", "inherit"] });
  let out = "";
  front.stdout.on("data", (d) => (out += String(d)));
  const said = () => out.split(/\r?\n/).slice(1).filter(Boolean);
  try {
    await expect.poll(() => out).toContain("\n");
    await signIn(page, hub);
    await call(page, "POST", "/servers/native-esxi/enabled", { enabled: true });
    const id = await addDevice(page, { ...common, manager: "esxi", name: "Host", port: Number(out.split("\n")[0]), username: "root", secret: { password: "host secret pass" } });
    await page.goto(`${hub.url}/esxi/${id}?tab=machines`);
    await page.getByRole("row", { name: /ha-host_VM0/ }).getByRole("button", { name: /^Actions|^More/ }).click();
    await page.getByRole("menuitem", { name: "Screen" }).click();

    // Off for each host until somebody allows it.
    await page.getByRole("switch", { name: "Screens of the virtual machines" }).click();
    const frame = page.getByRole("group", { name: "Screen" });
    await expect(frame.getByText("Connected", { exact: true })).toBeVisible();
    await expect(page.getByRole("heading", { name: "ha-host_VM0" })).toBeVisible();
    const canvas = frame.locator("canvas");
    await page.waitForTimeout(real ? 3000 : 300);
    await shot(page, "machine-screen");
    if (real) return;
    const blue = () => canvas.evaluate((c: HTMLCanvasElement) => c.getContext("2d")!.getImageData(c.width / 2, c.height / 2, 1, 1).data[2]);
    expect(await blue()).toBe(200);

    // The mouse hits the same place there, also when the picture is made larger.
    const box = (await canvas.boundingBox())!;
    await page.mouse.click(box.x + box.width / 2, box.y + box.height / 4);
    await expect.poll(said).toContainEqual(expect.stringMatching(/^mouse 1 (159|160) (49|50)$/));
    // Keys go there, and what they change is seen.
    await page.keyboard.press("a");
    await expect.poll(said).toContain("key 1 61");
    await expect.poll(blue).toBe(160);

    // Keys that a browser or a phone cannot send.
    if (!(await frame.getByRole("toolbar", { name: "Extra keys" }).isVisible())) await frame.getByRole("button", { name: "Extra keys" }).click();
    const since = async (act: () => Promise<void>, want: string[]) => {
      const before = said().length;
      await act();
      await expect.poll(() => said().slice(before).filter((x) => x.startsWith("key"))).toEqual(want);
    };
    await since(async () => {
      await frame.getByRole("button", { name: "More keys" }).click();
      await page.getByRole("menuitem", { name: "Ctrl+Alt+Del" }).click();
    }, ["key 1 ffe3", "key 1 ffe9", "key 1 ffff", "key 0 ffff", "key 0 ffe9", "key 0 ffe3"]);
    await since(() => frame.getByRole("button", { name: "Down" }).click(), ["key 1 ff54", "key 0 ff54"]);

    // The phone's keyboard: text, a word it changes afterwards, and Ctrl for one key.
    await frame.getByRole("button", { name: "Keyboard of the phone" }).click();
    await since(() => page.keyboard.insertText("aB"), ["key 1 61", "key 0 61", "key 1 ffe1", "key 1 42", "key 0 42", "key 0 ffe1"]);
    await since(() => page.keyboard.press("Backspace"), ["key 1 ff08", "key 0 ff08"]);
    await since(() => page.keyboard.press("Enter"), ["key 1 ff0d", "key 0 ff0d"]);
    await since(async () => {
      await frame.getByRole("button", { name: "Ctrl", exact: true }).click();
      await page.keyboard.insertText("c");
    }, ["key 1 ffe3", "key 1 63", "key 0 63", "key 0 ffe3"]);
    await expect(frame.getByRole("button", { name: "Ctrl", exact: true })).toHaveAttribute("aria-pressed", "false");

    // Only watching sends nothing.
    await frame.getByRole("button", { name: "Only watch" }).click();
    await since(async () => {
      await frame.getByRole("button", { name: "Down" }).click();
      await canvas.click();
      await page.waitForTimeout(300);
    }, []);
    await frame.getByRole("button", { name: "Only watch" }).click();

    await frame.getByRole("button", { name: "Show in real size" }).click();
    await expect.poll(async () => (await canvas.boundingBox())!.width).toBe(320);
    await frame.getByRole("button", { name: "Full screen" }).click();
    await expect(frame.getByRole("button", { name: "Leave full screen" })).toBeVisible();
    await frame.getByRole("button", { name: "Leave full screen" }).click();

    // On a phone: fingers are the mouse, and the keys it does not have are there from the start.
    const pocket = await browser.newContext({ viewport: { width: 412, height: 840 }, isMobile: true, hasTouch: true, storageState: await page.context().storageState() });
    const phone = await pocket.newPage();
    await phone.goto(`${hub.url}/esxi/${id}/screen/ha-host_VM0`);
    const small = phone.getByRole("group", { name: "Screen" });
    await expect(small.getByText("Connected", { exact: true })).toBeVisible();
    await expect(small.getByRole("toolbar", { name: "Extra keys" })).toBeVisible();
    const at = (await small.locator("canvas").boundingBox())!;
    expect(at.x).toBeGreaterThanOrEqual(0);
    expect(at.width).toBeLessThanOrEqual(412);
    const taps = said().length;
    await phone.touchscreen.tap(at.x + at.width / 4, at.y + at.height / 2);
    await expect.poll(() => said().slice(taps)).toContainEqual(expect.stringMatching(/^mouse 1 (79|80|81) (99|100|101)$/));
    await shot(phone, "machine-screen-phone");
    await small.getByRole("button", { name: "Show in real size" }).tap();
    await expect(small.getByRole("button", { name: "Move the picture" })).toHaveAttribute("aria-pressed", "true");
    await pocket.close();

    // Turning it off ends it at once.
    await call(page, "POST", `/native/targets/${id}/screens`, { on: false });
    const allow = page.getByRole("switch", { name: "Screens of the virtual machines" });
    await expect(allow).not.toBeChecked();
    await expect.poll(said).toContain("closed");
    // A machine that is off can be started from here.
    await call(page, "POST", "/native/run", { op: "esxi_stop_vm", params: { device_id: id, vm: "ha-host_VM0", force: true }, confirm: true });
    await allow.click();
    await frame.getByRole("button", { name: "Connect again" }).click();
    await frame.getByRole("button", { name: "Start the machine" }).click();
    await expect(frame.getByText("Connected", { exact: true })).toBeVisible();
    // Deleting the host while a page still connects to it would be an error in the console of the browser.
    await fits(page, hub, [`/esxi/${id}/screen/ha-host_VM0`], () => expect(page.getByText(/^(Connected|متصل)$/)).toBeVisible());
    await call(page, "DELETE", `/native/targets/${id}`);
    await call(page, "POST", "/servers/native-esxi/enabled", { enabled: false });
  } finally {
    front.kill("SIGKILL");
    sim.kill("SIGKILL");
  }
});
