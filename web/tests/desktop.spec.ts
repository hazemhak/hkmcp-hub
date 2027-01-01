import type { Locator, Page } from "@playwright/test";
import { call, expect, type Hub, shot, signIn, test } from "./hub";
import { Rdp } from "./rdp";
import { Sshd } from "./sshd";

test.skip(process.platform !== "linux", "needs FreeRDP's server; tests/windows.rs uses Windows itself");
const sshd = new Sshd();
const rdp = new Rdp();
test.beforeAll(async () => void (await Promise.all([sshd.start(), rdp.start()])));
test.afterAll(() => (sshd.stop(), rdp.stop()));

async function add(page: Page, hub: Hub, name: string) {
  await signIn(page, hub);
  await call(page, "POST", "/servers/native-windows/enabled", { enabled: true });
  const { id } = await call(page, "POST", "/native/targets", sshd.target(name, { manager: "windows" }));
  await page.goto(`${hub.url}/windows/${id}?tab=desktop`);
  return id as string;
}
// Other files use the same hub and count its devices.
test.afterEach(async ({ page }) => {
  for (const x of await call(page, "GET", "/native/targets")) if (["Desk", "Pocket"].includes(x.name)) await call(page, "DELETE", `/native/targets/${x.id}`);
});
const colour = (screen: Locator, x: number, y: number) => screen.evaluate((c, [x, y]) => [...(c as HTMLCanvasElement).getContext("2d")!.getImageData(x!, y!, 1, 1).data].slice(0, 3), [x, y]);
const near = (a: number[], b: number[]) => a.every((v, i) => Math.abs(v - b[i]!) < 12);

/** What the page sends from now on. */
const listen = (page: Page) =>
  page.evaluateHandle(() => {
    const all: string[] = [];
    const send = WebSocket.prototype.send;
    WebSocket.prototype.send = function (d) {
      if (typeof d === "string" && !d.includes('"shown"')) all.push(d);
      return send.call(this, d);
    };
    return all;
  });

test("the desktop of a computer: set up, sign in, mouse, keys and clipboard", async ({ page, hub, context }) => {
  const id = await add(page, hub, "Desk");
  await page.getByRole("button", { name: "Set up Remote Desktop" }).click();
  await shot(page, "desktop-setup");
  await page.getByRole("switch", { name: "Allow Remote Desktop in the hub" }).click();
  await page.getByLabel("User name").fill("sam");
  await page.getByLabel("Port").fill(String(rdp.port));
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await page.getByRole("button", { name: "Open the desktop" }).click();

  // No password is stored, so it is asked for. Keys go into that field and not to the computer.
  const word = page.getByRole("textbox", { name: "Password of sam" });
  await word.pressSequentially("wrong");
  await word.press("Enter");
  await expect(page.getByText("Windows did not accept")).toBeVisible();
  await shot(page, "desktop-password");
  await word.pressSequentially("a good password");
  await page.getByRole("button", { name: "Sign in" }).click();
  await expect(page.getByText("Connected", { exact: true })).toBeVisible();
  const screen = page.getByRole("application", { name: "Desktop of Desk" });
  await expect.poll(async () => near(await colour(screen, 800, 500), [0x20, 0x60, 0xa0])).toBe(true);
  expect(near(await colour(screen, 300, 200), [255, 255, 255])).toBe(true);

  const spot = async (x: number, y: number) => screen.evaluate((c: HTMLCanvasElement, [x, y]) => {
    const r = c.getBoundingClientRect();
    return { x: r.left + (x! * r.width) / c.width, y: r.top + (y! * r.height) / c.height };
  }, [x, y]);
  const at = await spot(300, 180);
  await page.mouse.click(at.x, at.y);
  await page.keyboard.type("echo ", { delay: 15 });
  await page.keyboard.press("Shift+KeyH");
  await page.keyboard.type("i", { delay: 15 });
  await page.keyboard.press("Enter");
  await expect.poll(() => rdp.typed).toContain("echo Hi\n");
  await shot(page, "desktop-open");

  // Everything that is pressed is let go when the keyboard goes elsewhere.
  await page.getByRole("button", { name: "Extra keys" }).click();
  await page.getByRole("button", { name: "Shift" }).click();
  await screen.focus();
  await page.keyboard.press("a");
  await page.keyboard.press("b");
  await page.keyboard.press("Enter");
  await expect.poll(() => rdp.typed).toContain("Ab\n");

  // Ctrl+V gives the text of the browser to the computer first. What arrives there is checked with Windows itself.
  await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin: hub.url });
  await page.evaluate(() => navigator.clipboard.writeText("from the browser"));
  const sent = await listen(page);
  await page.keyboard.press("Control+v");
  await expect.poll(async () => (await sent.jsonValue()).join("")).toMatch(/"clip","text":"from the browser".*KeyV","down":true.*KeyV","down":false.*ControlLeft","down":false/);

  await call(page, "PUT", `/native/targets/${id}/desktop`, { enabled: true, port: rdp.port, username: "sam", password: "a good password" });
  await expect(page.getByText("The settings of this computer were changed.")).toBeVisible();
  await page.getByRole("button", { name: "Connect again" }).click();
  await expect(page.getByText("Connected", { exact: true })).toBeVisible();
  await page.getByRole("button", { name: "Close the desktop" }).click();
  await expect(page.getByRole("button", { name: "Open the desktop" })).toBeVisible();
});

test.describe("on a phone", () => {
  test.use({ viewport: { width: 390, height: 800 }, hasTouch: true, isMobile: true });
  test("fingers work as a mouse, and the phone's keyboard types", async ({ page, hub }) => {
    const id = await add(page, hub, "Pocket");
    await call(page, "PUT", `/native/targets/${id}/desktop`, { enabled: true, port: rdp.port, username: "sam", password: "a good password" });
    await page.evaluate(() => (localStorage.setItem("language", "ar"), localStorage.setItem("theme", "dark")));
    await page.reload();
    await page.getByRole("button", { name: "فتح سطح المكتب" }).click();
    const screen = page.getByRole("application");
    await expect.poll(async () => (await screen.getAttribute("class"))?.includes("opacity")).toBe(false);
    await expect.poll(() => screen.evaluate((c: HTMLCanvasElement) => c.width)).toBe(1280);
    const wide = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
    expect(wide).toBeLessThanOrEqual(0);

    const cdp = await page.context().newCDPSession(page);
    const touch = (type: string, ...p: [number, number][]) => cdp.send("Input.dispatchTouchEvent", { type: type as "touchStart", touchPoints: p.map(([x, y], id) => ({ x, y, id })) });
    const box = () => screen.evaluate((c) => c.getBoundingClientRect().toJSON() as DOMRect);
    const b = await box();
    const room = await screen.evaluate((c) => c.parentElement!.getBoundingClientRect().toJSON() as DOMRect);
    const [mx, my] = [b.x + b.width * 0.2, b.y + b.height / 4];
    // Two fingers apart make the picture larger around them.
    await touch("touchStart", [mx - 20, my], [mx + 20, my]);
    for (let d = 24; d <= 60; d += 4) await touch("touchMove", [mx - d, my], [mx + d, my]);
    await touch("touchEnd");
    const big = await box();
    expect(big.width).toBeGreaterThan(b.width * 1.8);
    await shot(page, "desktop-phone");
    // One finger moves it, but not past its edge.
    await touch("touchStart", [room.x + 100, room.y + 100]);
    for (let d = 10; d <= 300; d += 20) await touch("touchMove", [room.x + 100 + d, room.y + 100]);
    await touch("touchEnd");
    expect((await box()).x).toBeCloseTo(room.x, 0);

    const c = await box();
    await page.touchscreen.tap(c.x + (300 * c.width) / 1280, c.y + (180 * c.height) / 720);
    const sent = await listen(page);
    await page.getByRole("button", { name: "لوحة مفاتيح الهاتف" }).tap();
    await cdp.send("Input.insertText", { text: "phone" });
    await cdp.send("Input.insertText", { text: "\n" });
    // FreeRDP's server does not take letters by themselves. tests/windows.rs types them into Windows.
    await expect.poll(async () => (await sent.jsonValue()).join("")).toMatch(/"text","text":"phone".*Enter","down":true.*Enter","down":false/);
    await expect.poll(() => rdp.typed).toMatch(/\n$/);
  });
});
