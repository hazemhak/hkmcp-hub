import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import type { Terminal } from "@xterm/xterm";
import type { Page } from "@playwright/test";
import { call, expect, type Hub, shot, signIn, test } from "./hub";
import { Sshd } from "./sshd";

/** What the terminal in front has shown so far, without the empty lines at its end. */
const screen = (page: Page) =>
  page.locator("[data-terminal]:visible").evaluate((e) => {
    const b = (e as unknown as { terminal: Terminal }).terminal.buffer.active;
    return Array.from({ length: b.length }, (_, i) => b.getLine(i)!.translateToString(true)).join("\n").trimEnd();
  });
const shows = (page: Page, text: string | RegExp) => expect.poll(() => screen(page), { timeout: 15_000 }).toMatch(text);
async function type(page: Page, text: string) {
  await page.locator("[data-terminal]:visible .xterm-helper-textarea").focus();
  await page.keyboard.type(text);
}
async function ready(page: Page) {
  await expect(page.locator("[data-terminal]:visible")).toHaveAttribute("data-state", "open");
  await shows(page, /[$#] ?$/m);
}
async function begin(page: Page, hub: Hub, sshd: Sshd, name: string) {
  await signIn(page, hub);
  await call(page, "POST", "/servers/native-ssh/enabled", { enabled: true });
  const { id } = await call(page, "POST", "/native/targets", sshd.target(name));
  await page.goto(`${hub.url}/ssh/${id}?tab=terminal`);
  await page.getByRole("button", { name: "Open a terminal" }).click();
  await ready(page);
  return id as string;
}
const tabs = (page: Page) => page.getByRole("tablist", { name: "Open terminals" }).getByRole("tab");

test("several terminals, one of them keeps running without the browser", async ({ page, hub, context }) => {
  const sshd = new Sshd();
  await sshd.start();
  let id = "";
  try {
    id = await begin(page, hub, sshd, "Term");
    await type(page, "echo first-$((40+2)); stty size\n");
    await shows(page, /first-42/);
    // The server knows the real size of the window.
    const [, rows, cols] = (await screen(page)).match(/^(\d+) (\d+)$/m)!;
    expect(Number(rows)).toBeGreaterThan(15);
    expect(Number(cols)).toBeGreaterThan(100);
    // Bigger letters leave room for fewer, and the server hears of it.
    for (let i = 0; i < 4; i++) await page.getByRole("button", { name: "Larger text" }).click();
    await type(page, "clear; stty size\n");
    await expect.poll(async () => Number((await screen(page)).match(/^\d+ (\d+)$/m)?.[1] ?? 9999)).toBeLessThan(Number(cols));

    // A second one beside it, with its own shell.
    await page.getByRole("button", { name: "Open a terminal" }).click();
    await expect(tabs(page)).toHaveCount(2);
    await ready(page);
    await type(page, "echo second\n");
    await shows(page, /^second$/m);
    expect(await screen(page)).not.toContain("first-42");
    await tabs(page).last().dblclick();
    await page.getByRole("dialog").getByLabel("Name").fill("Builds");
    await page.getByRole("dialog").getByRole("button", { name: "Save" }).click();
    await expect(page.getByRole("tab", { name: /Builds/ })).toBeVisible();
    await page.getByRole("switch", { name: "Keep running in the background" }).click();
    await expect(page.getByRole("tab", { name: /Builds.*Background/ })).toBeVisible();
    const file = join(sshd.dir, "count");
    await type(page, `for i in $(seq 1 100); do echo tick-$i | tee ${file}; sleep 0.5; done\n`);
    await shows(page, /tick-2/);
    await shot(page, "terminal-tabs");

    // Close the browser window and wait until the terminal without the switch is gone.
    await page.close();
    const other = await context.newPage();
    await other.goto(`${hub.url}/health`);
    const at = readFileSync(file, "utf8");
    await expect.poll(async () => ((await call(other, "GET", "/native/terminals")) as { error: string | null }[]).filter((x) => !x.error).length, { timeout: 20_000 }).toBe(1);
    expect(readFileSync(file, "utf8")).not.toBe(at);
    await other.goto(`${hub.url}/ssh/${id}?tab=terminal`);
    await other.getByRole("tab", { name: /Builds/ }).click();
    // All of it is there, also what came while nobody looked, and only once.
    await shows(other, /tick-2\n/);
    const now = await screen(other);
    const ticks = [...now.matchAll(/^tick-(\d+)$/gm)].map((m) => Number(m[1]));
    expect(ticks).toEqual(ticks.map((_, i) => i + 1));
    expect(ticks.length).toBeGreaterThan(6);
    await type(other, "\x03");
    await other.keyboard.press("Control+c");
    await type(other, "echo still-$((1+1))\n");
    await shows(other, /still-2/);

    // "exit" closes the tab by itself.
    await type(other, "exit\n");
    await expect(other.getByRole("tab", { name: /Builds/ })).toHaveCount(0);
    // The other one ended for want of a browser, and says so.
    await expect(other.getByText("Closed, because no browser came back to it.")).toBeVisible();
    await shot(other, "terminal-ended");
    await other.getByRole("button", { name: "Close", exact: true }).click();
    await expect(other.getByText("No terminal is open")).toBeVisible();
    await call(other, "DELETE", `/native/targets/${id}`);
  } finally {
    sshd.stop();
  }
});

test("full-screen programs, colours and a second window", async ({ page, hub, context }) => {
  const sshd = new Sshd();
  await sshd.start();
  try {
    const id = await begin(page, hub, sshd, "Apps");
    if (existsSync("/usr/bin/mc")) {
      writeFileSync(join(sshd.dir, "a-file.txt"), "text inside the file\n");
      await type(page, `clear; cd ${sshd.dir}; mc .\n`);
      await shows(page, /1Help.*10Quit/);
      await shows(page, /a-file\.txt/);
      await shot(page, "mc");
      // F-keys from the keyboard, and from the buttons for phones.
      await page.keyboard.press("F9");
      await shows(page, /Left +File +Command +Options/);
      await page.keyboard.press("Escape");
      await page.keyboard.press("Escape");
      await page.getByRole("button", { name: "Extra keys" }).click();
      await page.getByRole("button", { name: "F1", exact: true }).click();
      await shows(page, /Help/);
      await page.getByRole("button", { name: "F10", exact: true }).click();
      // The mouse works in it: a click on the button bar opens a dialog.
      const box = (await page.locator("[data-terminal]:visible .xterm-screen").boundingBox())!;
      await page.mouse.click(box.x + box.width * 0.65, box.y + box.height - 6);
      await shows(page, /Create a new Directory|new directory/i);
      await page.keyboard.press("Escape");
      await page.keyboard.press("Escape");

      // Another window takes it over, with the program as it is.
      const other = await context.newPage();
      await other.setViewportSize({ width: 1000, height: 700 });
      await other.goto(`${hub.url}/ssh/${id}?tab=terminal`);
      await shows(other, /a-file\.txt/);
      await expect(page.getByText("This terminal is open in another window.")).toBeVisible();
      await page.getByRole("button", { name: "Use it here" }).click();
      await shows(page, /a-file\.txt/);
      await other.close();
      await page.locator("[data-terminal]:visible .xterm-helper-textarea").focus();
      await page.keyboard.press("F10");
      await shows(page, /[$#] ?$/m);
    }
    // Colours and size stay after a reload.
    await page.getByRole("button", { name: "Terminal appearance" }).click();
    await page.getByRole("combobox", { name: "Colours" }).click();
    await page.getByRole("option", { name: "Dracula" }).click();
    await page.getByRole("dialog").getByLabel("Text").fill("#00ffcc");
    await page.getByRole("dialog").getByLabel("Font size").fill("18");
    await page.getByRole("dialog").getByLabel("Font size").press("Enter");
    await shot(page, "terminal-look");
    await page.getByRole("button", { name: "Done" }).click();
    await page.reload();
    await ready(page);
    const look = await page.locator("[data-terminal]:visible").evaluate((e) => {
      const o = (e as unknown as { terminal: Terminal }).terminal.options;
      return [o.fontSize, o.theme!.background, o.theme!.foreground];
    });
    expect(look).toEqual([18, "#282a36", "#00ffcc"]);
    // A lot of output does not pile up, and its end arrives.
    await type(page, "clear; seq 1 300000; echo all-done\n");
    await shows(page, /299999\n300000\nall-done/);
    // The hub reaches it where WebSockets do not pass.
    await context.addInitScript(() => {
      window.WebSocket = class extends EventTarget {
        onclose?: () => void;
        close() {}
        constructor() {
          super();
          setTimeout(() => this.onclose?.(), 20);
        }
      } as unknown as typeof WebSocket;
    });
    await page.reload();
    await ready(page);
    await type(page, "clear; echo over-$((3*3))-requests\n");
    await shows(page, /over-9-requests/);
    await shot(page, "terminal-plain");
    await call(page, "DELETE", `/native/targets/${id}`);
  } finally {
    sshd.stop();
  }
});
