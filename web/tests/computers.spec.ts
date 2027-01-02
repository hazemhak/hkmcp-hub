import { type ChildProcess, spawn } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { Page } from "@playwright/test";
import { call, expect, type Hub, mock, pick, signIn, test } from "./hub";

// The stand-in speaks the agent's real protocol. The agent itself is tested on Windows: tests/agent.rs.
class Agent {
  dir = mkdtempSync(join(tmpdir(), "hkcua-"));
  proc: ChildProcess;
  constructor(hub: Hub, name: string, code: string, of?: Agent) {
    // The service of a computer uses the token of its agent.
    if (of) this.dir = of.dir;
    this.proc = spawn(mock.replace("mock-mcp", "mock-agent"), [`ws://127.0.0.1:${hub.port}/api/v1/computers/agent`, join(this.dir, "token"), name, code], { stdio: "ignore" });
  }
  stop() {
    this.proc.kill("SIGKILL");
    rmSync(this.dir, { recursive: true, force: true });
  }
}
const clean = async (page: Page) => {
  for (const c of (await call(page, "GET", "/computers")).computers) await call(page, "DELETE", `/computers/${c.id}`);
  for (const w of await call(page, "GET", "/computers/workflows")) await call(page, "DELETE", `/computers/workflows/${w.id}`);
  await call(page, "POST", "/servers/native-computer/enabled", { enabled: false });
};
const tab = (page: Page, name: string) => page.getByRole("tab", { name, exact: true }).click();
/** The colour in the middle of a small place on the live picture. */
const colour = (page: Page, x: number, y: number) =>
  page.locator("canvas").evaluate((c, [x, y]) => [...(c as HTMLCanvasElement).getContext("2d")!.getImageData(x!, y!, 1, 1).data].slice(0, 3).join(), [x, y]);

test("add a computer, watch it, take over, and set its limits", async ({ page, hub }) => {
  await signIn(page, hub);
  await page.getByRole("link", { name: "Computer Use Manager" }).click();
  await expect(page.getByText("Computer Use Manager is off")).toBeVisible();
  await page.getByRole("button", { name: "Turn on" }).click();
  await expect(page.getByText("No computers yet")).toBeVisible();

  // Pairing, as somebody at the computer does it.
  await page.getByRole("button", { name: "Add a computer" }).first().click();
  const dialog = page.getByRole("dialog");
  const code = await dialog.getByText(/^[A-Z0-9]{4}-?[A-Z0-9]{4}/).innerText();
  const agent = new Agent(hub, "Office PC", code);
  try {
    await expect(dialog.getByText("Office PC is connected")).toBeVisible();
    await dialog.getByRole("button", { name: "Done" }).click();
    const card = page.getByLabel("Office PC", { exact: true });
    await expect(card.getByText("Ready")).toBeVisible();
    await expect(card.getByText("notepad.exe · Untitled - Notepad")).toBeVisible();

    // Emergency stop and going on.
    await card.getByRole("button", { name: "Emergency stop" }).click();
    await expect(card.getByText("Emergency stop")).toBeVisible();
    await card.getByRole("button", { name: "Resume" }).click();
    await expect(card.getByText("Ready")).toBeVisible();

    // The live picture is drawn, also its later parts, and somebody can take over.
    await card.getByRole("button", { name: "Live view" }).click();
    await expect.poll(() => colour(page, 5, 5)).toBe("32,74,122");
    await expect.poll(() => colour(page, 100, 90)).toBe("240,171,0");
    await pick(page, "Monitor", "2: 1280 × 720");
    await pick(page, "Picture", "Low Bandwidth");
    await page.getByRole("button", { name: "Take control" }).click();
    await expect(page.getByText("You control the mouse and keyboard.")).toBeVisible();
    await page.locator("canvas").click({ position: { x: 100, y: 100 } });
    await page.keyboard.press("Shift+A");
    await page.getByLabel("Text to type there").fill("مرحبا");
    await page.getByRole("button", { name: "Type it" }).click();
    await page.getByRole("button", { name: "Give control back" }).click();
    await expect(page.getByText("You control the mouse and keyboard.")).toBeHidden();
    await expect.poll(() => colour(page, 5, 5)).toBe("32,74,122");

    // Limits are kept by the hub.
    await tab(page, "Permissions");
    await page.getByRole("switch", { name: "Clipboard" }).click();
    await page.getByLabel("Never these programs").click();
    await page.getByPlaceholder("keepass.exe").fill("KeePass");
    await page.getByRole("radio", { name: /^Always/ }).click();
    await page.getByRole("button", { name: "Save and apply" }).click();
    await expect(page.getByText("Saved and in use")).toBeVisible();
    await expect(page.getByPlaceholder("keepass.exe")).toHaveValue("keepass.exe");
    const { rules } = (await call(page, "GET", "/computers")).computers[0];
    expect([rules.permissions.clipboard, rules.blocked_apps, rules.approval]).toEqual([false, ["keepass.exe"], "always"]);

    // A workflow with a blank to fill in.
    await tab(page, "Workflows");
    await page.getByRole("button", { name: "New workflow" }).click();
    await page.getByLabel("Name").fill("Write a note");
    await page.getByLabel("Actions").fill('[{"action":"format_disk"}]');
    await page.getByRole("button", { name: "Save" }).click();
    await expect(page.getByRole("dialog").getByRole("alert")).toContainText("format_disk");
    await page.getByLabel("Actions").fill('[{"action":"open_app","name":"notepad"},{"action":"type","text":"{{text}}"}]');
    await page.getByRole("button", { name: "Save" }).click();
    await page.getByRole("button", { name: "Run", exact: true }).click();
    await page.getByLabel("text", { exact: true }).fill("Hello");
    await page.getByRole("dialog").getByRole("button", { name: "Run" }).click();
    await expect(page.getByRole("dialog").getByText("Done", { exact: true })).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.getByText("Run 1 times")).toBeVisible();

    await tab(page, "Performance");
    await expect(page.getByRole("row", { name: /One mouse or keyboard event/ })).toContainText("Met: under");
    await tab(page, "Activity History");
    await expect(page.getByText("computer_live_view")).toBeVisible();
    await tab(page, "Settings");
    await page.getByRole("radio", { name: /^Full Mode/ }).click();
    await page.getByRole("button", { name: "Save and apply" }).first().click();
    await expect.poll(async () => (await call(page, "GET", "/settings")).settings.tools.computer.mode).toBe("full");
    await page.getByRole("radio", { name: /^As set for all services/ }).click();
    await page.getByRole("button", { name: "Save and apply" }).first().click();
    await tab(page, "Agent Downloads");
    await expect(page.getByText("Install it in six steps")).toBeVisible();

    // Its access ends at once.
    await tab(page, "Connected Computers");
    await page.getByRole("button", { name: "Actions for Office PC" }).click();
    await page.getByRole("menuitem", { name: "Take access away" }).click();
    await page.getByRole("button", { name: "Take access away" }).click();
    await expect(page.getByRole("cell", { name: "Access taken away" })).toBeVisible();
  } finally {
    agent.stop();
    await clean(page);
  }
});

test("unlock a computer, once it is allowed", async ({ page, hub }) => {
  await signIn(page, hub);
  await call(page, "POST", "/servers/native-computer/enabled", { enabled: true });
  const { code } = await call(page, "POST", "/computers/pairing");
  const agent = new Agent(hub, "Unlockable PC", code);
  try {
    await page.goto(`${hub.url}/computers`);
    const card = page.getByLabel("Unlockable PC", { exact: true });
    await expect(card.getByText("Locked by Windows")).toBeVisible();
    await expect(card.getByRole("button", { name: "Unlock", exact: true })).toHaveCount(0);
    await card.getByRole("button", { name: "Set up remote unlock" }).click();
    await page.getByRole("switch", { name: "Unlock and sign in from the hub" }).click();
    await expect(page.getByText("Unlocking is set up at the computer.")).toBeVisible();
    await expect(page.getByRole("switch", { name: "Ask me each time" })).toBeChecked();
    await page.getByLabel("Lock again after").fill("60");
    if (process.env.HKMCP_LOOK) {
      for (const [width, language, theme] of [[390, "ar", "dark"], [1360, "en", "light"]] as const) {
        await page.getByRole("button", { name: "Save and apply" }).or(page.getByRole("button", { name: "حفظ وتطبيق" })).click().catch(() => undefined);
        await page.setViewportSize({ width, height: 860 });
        await page.evaluate(([l, th]) => (localStorage.setItem("language", l), localStorage.setItem("theme", th)), [language, theme] as const);
        for (const x of ["permissions", "overview"]) {
          await page.goto(`${hub.url}/computers?tab=${x}`);
          await expect(page.locator("main [role=status][aria-label]")).toHaveCount(0);
          await page.waitForTimeout(500);
          await page.screenshot({ path: join(process.env.HKMCP_LOOK, `unlock-${x}-${language}-${theme}.png`), fullPage: true });
        }
      }
      await page.goto(`${hub.url}/computers`);
    } else {
      await page.getByRole("button", { name: "Save and apply" }).click();
      await expect(page.getByText("Saved and in use")).toBeVisible();
      await tab(page, "Overview");
    }
    await card.getByRole("button", { name: "Unlock", exact: true }).click();
    await expect(card.getByText("Ready")).toBeVisible();
    await tab(page, "Connected Computers");
    await page.getByRole("button", { name: "Actions for Unlockable PC" }).click();
    await page.getByRole("menuitem", { name: "Lock", exact: true }).click();
    await expect(page.getByRole("cell", { name: "Locked by Windows" })).toBeVisible();
    await tab(page, "Activity History");
    await expect(page.getByText("computer_unlock")).toBeVisible();
    await expect(page.getByText("computer_lock", { exact: true })).toBeVisible();
  } finally {
    agent.stop();
    await clean(page);
  }
});

test("sign an account in while nobody is there", async ({ page, hub }) => {
  await signIn(page, hub);
  await call(page, "POST", "/servers/native-computer/enabled", { enabled: true });
  const { code } = await call(page, "POST", "/computers/pairing");
  const first = new Agent(hub, "Home PC", code);
  const computer = async () => (await call(page, "GET", "/computers")).computers[0];
  let service: Agent | undefined;
  let later: Agent | undefined;
  try {
    await expect.poll(async () => (await computer())?.online).toBe(true);
    service = new Agent(hub, "service", "", first);
    await expect.poll(async () => (await computer()).service?.accounts.length).toBe(3);
    first.proc.kill("SIGKILL");
    await page.goto(`${hub.url}/computers`);
    const card = page.getByLabel("Home PC", { exact: true });
    await expect(card.getByText("Nobody is signed in")).toBeVisible();
    // Not before an administrator allows it.
    await expect(card.getByRole("button", { name: /^Sign in/ })).toHaveCount(0);
    await card.getByRole("button", { name: "Permissions" }).click();
    await page.getByRole("switch", { name: "Unlock and sign in from the hub" }).click();
    await expect(page.getByText("TESTPC\\bob")).toBeVisible();
    await expect(page.getByText("Needs its new password")).toBeVisible();
    await page.getByRole("button", { name: "Save and apply" }).click();
    await expect(page.getByText("Saved and in use")).toBeVisible();
    if (process.env.HKMCP_LOOK) {
      for (const [width, language, theme] of [[390, "ar", "dark"], [1360, "en", "light"]] as const) {
        await page.setViewportSize({ width, height: 860 });
        await page.evaluate(([l, th]) => (localStorage.setItem("language", l), localStorage.setItem("theme", th)), [language, theme] as const);
        for (const x of ["permissions", "overview", "live", "computers"]) {
          await page.goto(`${hub.url}/computers?tab=${x}`);
          await expect(page.locator("main [role=status][aria-label]")).toHaveCount(0);
          await page.waitForTimeout(500);
          if (x === "overview") await page.locator("[aria-label='Home PC'] [aria-haspopup=menu]").click();
          await page.screenshot({ path: join(process.env.HKMCP_LOOK, `signin-${x}-${language}-${theme}.png`) });
        }
      }
    }
    await page.goto(`${hub.url}/computers`);
    await card.getByRole("button", { name: "Sign in an account" }).click();
    await expect(page.getByRole("menuitem")).toHaveText(["TESTPC\\tester", "TESTPC\\bob"]);
    await page.getByRole("menuitem", { name: "tester" }).click();
    // What the real service does: it starts the agent there.
    later = new Agent(hub, "Home PC", "", first);
    await expect(page.getByText("Signed in", { exact: true })).toBeVisible();
    await expect(card.getByText("Ready")).toBeVisible();
    await tab(page, "Activity History");
    await expect(page.getByText("computer_sign_in")).toBeVisible();
  } finally {
    later?.proc.kill("SIGKILL");
    service?.proc.kill("SIGKILL");
    first.stop();
    await clean(page);
  }
});

test("every page fits a phone, in both languages and both themes", async ({ page, hub }) => {
  await signIn(page, hub);
  await call(page, "POST", "/servers/native-computer/enabled", { enabled: true });
  const { code } = await call(page, "POST", "/computers/pairing");
  const agent = new Agent(hub, "A computer with quite a long name", code);
  try {
    await expect.poll(async () => (await call(page, "GET", "/computers")).computers[0]?.online).toBe(true);
    const id = (await call(page, "GET", "/computers")).computers[0].id;
    await call(page, "POST", "/computers/workflows", { name: "Write a note", description: "Opens Notepad and writes", actions: [{ action: "open_app", name: "notepad" }, { action: "type", text: "{{text}}" }] });
    await call(page, "POST", `/computers/${id}/execute`, { workflow: "Write a note", inputs: { text: "Hello" } });
    for (const [width, height, language, theme] of [[390, 844, "ar", "dark"], [390, 844, "en", "light"], [1360, 860, "ar", "light"], [1360, 860, "en", "dark"]] as const) {
      await page.setViewportSize({ width, height });
      await page.evaluate(([l, th]) => (localStorage.setItem("language", l), localStorage.setItem("theme", th)), [language, theme] as const);
      for (const x of ["overview", "computers", "live", "workflows", "permissions", "history", "performance", "settings", "downloads"]) {
        await page.goto(`${hub.url}/computers?tab=${x}`);
        await expect(page.locator("main [role=tab][data-state=active]")).toBeVisible();
        await expect(page.locator("main [role=status][aria-label]")).toHaveCount(0);
        if (x === "live") await expect.poll(() => colour(page, 5, 5)).toBe("32,74,122");
        expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth), `${x} at ${width}`).toBeLessThanOrEqual(0);
        if (process.env.HKMCP_LOOK) await page.screenshot({ path: join(process.env.HKMCP_LOOK, `${x}-${language}-${theme}-${width}.png`), fullPage: true });
      }
    }
  } finally {
    agent.stop();
    await clean(page);
  }
});

test("zoom the live view with the buttons, the wheel and two fingers, and still click the right place", async ({ browser, hub }) => {
  const context = await browser.newContext({ hasTouch: true, viewport: { width: 390, height: 800 }, baseURL: hub.url });
  const page = await context.newPage();
  const sent: any[] = [];
  page.on("websocket", (w) => w.on("framesent", (f) => sent.push(...(JSON.parse(String(f.payload)).hands ?? []))));
  await signIn(page, hub);
  await call(page, "POST", "/servers/native-computer/enabled", { enabled: true });
  const { code } = await call(page, "POST", "/computers/pairing", {});
  const agent = new Agent(hub, "Zoom PC", code);
  try {
    await expect.poll(async () => (await call(page, "GET", "/computers")).computers.length).toBe(1);
    const [{ id }] = (await call(page, "GET", "/computers")).computers;
    await page.goto(`${hub.url}/computers?tab=live&id=${id}`);
    await expect.poll(() => colour(page, 5, 5)).toBe("32,74,122");
    const canvas = page.locator("canvas");
    const stage = canvas.locator("..");
    const box = async (l = canvas) => (await l.boundingBox())!;
    const whole = await box();
    const frame = await box(stage);
    /** Nothing of the frame is empty on a side where the picture could fill it. */
    const fills = async () => {
      const [b, f] = [await box(), await box(stage)];
      expect(b.x).toBeLessThanOrEqual(f.x + 1);
      expect(b.x + b.width).toBeGreaterThanOrEqual(f.x + f.width - 1);
    };
    const group = page.getByRole("group", { name: "Zoom" }).first();
    await expect(group.getByRole("button", { name: "Zoom out" })).toBeDisabled();
    await group.getByRole("button", { name: "Zoom in" }).click();
    expect((await box()).width / whole.width).toBeCloseTo(1.5, 1);
    await fills();
    await group.getByRole("button", { name: "Show the whole screen" }).click();
    expect(await box()).toEqual(whole);

    // Ctrl and the wheel keep what is under the mouse in its place.
    const [mx, my] = [whole.x + whole.width * 0.75, whole.y + whole.height / 2];
    const under = async () => ((await box()).x - mx) / (await box()).width;
    const before = await under();
    await page.mouse.move(mx, my);
    await page.keyboard.down("Control");
    for (let i = 0; i < 4; i++) await page.mouse.wheel(0, -100);
    await page.keyboard.up("Control");
    await expect.poll(async () => (await box()).width / whole.width).toBeGreaterThan(2);
    expect(await under()).toBeCloseTo(before, 1);
    // Dragging moves it, but not out of its frame.
    await page.mouse.down();
    await page.mouse.move(mx + 2000, my, { steps: 4 });
    await page.mouse.up();
    expect((await box()).x).toBeCloseTo(frame.x, 0);
    await group.getByRole("button", { name: "Show the whole screen" }).click();

    // Two fingers.
    const cdp = await context.newCDPSession(page);
    const touch = (type: string, ...at: [number, number][]) => cdp.send("Input.dispatchTouchEvent", { type: type as "touchStart", touchPoints: at.map(([x, y], id) => ({ x, y, id })) });
    const pinch = async () => {
      const [x, y] = [whole.x + whole.width / 2, whole.y + whole.height / 2];
      await touch("touchStart", [x - 30, y]);
      await touch("touchStart", [x - 30, y], [x + 30, y]);
      for (let i = 1; i <= 6; i++) await touch("touchMove", [x - 30 - i * 10, y], [x + 30 + i * 10, y]);
      await touch("touchEnd");
    };
    await pinch();
    expect((await box()).width / whole.width).toBeCloseTo(3, 0);
    await fills();
    expect(sent).toEqual([]);

    // In control: a pinch is no click, and a tap lands where the finger is on the larger picture.
    await page.getByRole("button", { name: "Take control" }).click();
    await expect(page.getByText("You control the mouse and keyboard.")).toBeVisible();
    await group.getByRole("button", { name: "Show the whole screen" }).click();
    await canvas.scrollIntoViewIfNeeded();
    Object.assign(whole, await box());
    await pinch();
    expect((await box()).width / whole.width).toBeCloseTo(3, 0);
    expect(sent.filter((h) => h.k === "button")).toEqual([]);
    const [b, f] = [await box(), await box(stage)];
    const at: [number, number] = [f.x + 60, f.y + f.height / 2];
    await touch("touchStart", at);
    await touch("touchEnd");
    await expect.poll(() => sent.filter((h) => h.k === "button").map((h) => h.down)).toEqual([true, false]);
    const hit = sent.find((h) => h.k === "button");
    expect(hit.x).toBeCloseTo((at[0] - b.x) / b.width, 2);
    expect(hit.y).toBeCloseTo((at[1] - b.y) / b.height, 2);
    // A mouse at the edge moves the picture on, until the edge of the screen is there.
    await page.mouse.move(f.x + f.width / 2, at[1]);
    await page.mouse.move(f.x + f.width - 3, at[1]);
    await expect.poll(async () => Math.abs((await box()).x + (await box()).width - f.x - f.width)).toBeLessThan(1);
  } finally {
    agent.stop();
    await clean(page);
    await context.close();
  }
});
