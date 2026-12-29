import { createHmac } from "node:crypto";
import { addMock, call, expect, mcp, pick, signIn, test } from "./hub";

test("an endpoint with chosen tools, a key for it, and its end", async ({ page, hub }) => {
  await signIn(page, hub);
  await addMock(page, "Desk");
  await page.goto(`${hub.url}/endpoints`);
  await page.getByRole("button", { name: "Create an endpoint" }).click();
  const sheet = page.getByRole("dialog");
  await sheet.getByLabel("Name", { exact: true }).fill("My work");
  await expect(sheet.getByLabel("Address")).toHaveValue("my-work");
  await sheet.getByRole("checkbox", { name: "Desk" }).click();
  await sheet.getByRole("button", { name: /^Desk/ }).click();
  await pick(page, "Tools", "Only the tools chosen here");
  for (const name of ["sleep", "crash", "fail"]) await sheet.getByRole("checkbox", { name, exact: true }).click();
  await sheet.getByRole("button", { name: "Create" }).click();
  await expect(page.getByText("Endpoint created")).toBeVisible();
  const card = page.getByRole("listitem").filter({ has: page.getByRole("heading", { name: "My work" }) });
  await card.getByRole("button", { name: "Connect a client" }).click();
  await sheet.getByRole("button", { name: "Create a key" }).click();
  await page.getByRole("dialog", { name: "Create an API key" }).getByLabel("Name", { exact: true }).fill("Desk laptop");
  await page.getByRole("button", { name: "Create key" }).click();
  const code = sheet.getByText(/Bearer hkm_/).first();
  await expect(code).toBeVisible();
  const token = (await code.textContent())!.match(/hkm_[A-Za-z0-9_-]+/)![0];
  for (const c of ["Claude (web, desktop, phone)", "ChatGPT", "Hermes Agent", "Cursor", "VS Code", "Another client", "Claude Code"]) await pick(page, "Client", c);
  const list = await mcp(hub, "/my-work", token, "tools/list");
  const names = list.result.tools.map((t: { name: string }) => t.name);
  expect(names).toContain("desk__echo");
  expect(names).not.toContain("desk__sleep");
  expect((await mcp(hub, "", token, "tools/list")).status).toBe(403);
  await page.keyboard.press("Escape");

  // Turned off, then removed.
  await page.getByRole("switch", { name: "My work: on or off" }).click();
  await expect(page.getByRole("switch", { name: "My work: on or off" })).not.toBeChecked();
  expect((await mcp(hub, "/my-work", token, "tools/list")).status).toBeGreaterThanOrEqual(400);
  await page.getByRole("switch", { name: "My work: on or off" }).click();
  await expect(page.getByRole("switch", { name: "My work: on or off" })).toBeChecked();
  expect((await mcp(hub, "/my-work", token, "tools/list")).status).toBe(200);

  await page.goto(`${hub.url}/keys`);
  await page.getByRole("row", { name: /Desk laptop/ }).getByRole("button", { name: "Revoke" }).click();
  await page.getByRole("alertdialog").getByRole("button", { name: /Revoke/ }).click();
  await expect(page.getByText("Key revoked")).toBeVisible();
  expect((await mcp(hub, "/my-work", token, "tools/list")).status).toBe(401);
  await page.goto(`${hub.url}/endpoints`);
  await card.getByRole("button", { name: "Delete My work?" }).click();
  await page.getByRole("button", { name: "Delete", exact: true }).click();
  await expect(page.getByText("Endpoint deleted")).toBeVisible();
});

test("a viewer sees little and can change nothing", async ({ page, hub, browser }) => {
  await signIn(page, hub);
  await addMock(page, "Shared");
  await page.goto(`${hub.url}/users`);
  await page.getByRole("button", { name: "Create a user" }).click();
  await page.getByLabel("User name").fill("sam");
  await page.getByLabel("First password").fill("sams first password");
  await pick(page, "Role", "Viewer");
  await page.getByRole("button", { name: "Create user" }).click();
  await expect(page.getByText("User created")).toBeVisible();
  await page.getByRole("button", { name: "More actions for sam" }).click();
  await page.getByRole("menuitem", { name: "Block tools" }).click();
  await page.getByRole("dialog").getByRole("checkbox", { name: /echo/ }).first().click();
  await page.getByRole("dialog").getByRole("button", { name: "Save" }).click();
  await expect(page.getByText("1 tool blocked")).toBeVisible();

  const other = await browser.newContext();
  const sam = await other.newPage();
  await sam.goto(hub.url);
  await sam.getByLabel("User name").fill("sam");
  await sam.getByLabel("Password", { exact: true }).fill("sams first password");
  await sam.getByRole("button", { name: "Sign in" }).click();
  await expect(sam.getByRole("heading", { name: "Overview" })).toBeVisible();
  const menu = sam.getByRole("navigation");
  await expect(menu.getByRole("link", { name: "Settings" })).toHaveCount(0);
  await expect(menu.getByRole("link", { name: "Users and Permissions" })).toHaveCount(0);
  await sam.goto(`${hub.url}/settings`);
  await expect(sam.getByText("Your role cannot open this page.")).toBeVisible();
  await sam.goto(`${hub.url}/servers`);
  await expect(sam.getByText("Shared")).toBeVisible();
  await expect(sam.getByRole("button", { name: "Add a server" })).toHaveCount(0);
  await expect(call(sam, "POST", "/users", {})).rejects.toThrow(/403|forbidden/);

  // Disabling ends the session at once.
  await page.getByRole("button", { name: "More actions for sam" }).click();
  await page.getByRole("menuitem", { name: "Disable" }).click();
  await expect(page.getByText("Disabled")).toBeVisible();
  await sam.reload();
  await expect(sam.getByRole("button", { name: "Sign in" })).toBeVisible();
  await other.close();
});

function totp(secret: string) {
  const bits = [...secret.replace(/\s|=/g, "")].map((c) => "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567".indexOf(c).toString(2).padStart(5, "0")).join("");
  const key = Buffer.from(bits.match(/.{8}/g)!.map((b) => parseInt(b, 2)));
  const step = Buffer.alloc(8);
  step.writeBigUInt64BE(BigInt(Math.floor(Date.now() / 30000)));
  const h = createHmac("sha1", key).update(step).digest();
  return String((h.readUInt32BE(h[19]! & 15) & 0x7fffffff) % 1_000_000).padStart(6, "0");
}

test("two-factor sign-in", async ({ page, hub, browser }) => {
  await signIn(page, hub);
  await call(page, "POST", "/users", { username: "kim", password: "kims first password", role: "operator" });
  const context = await browser.newContext();
  const p = await context.newPage();
  const enter = async () => {
    await p.goto(hub.url);
    await p.getByLabel("User name").fill("kim");
    await p.getByLabel("Password", { exact: true }).fill("kims first password");
    await p.getByRole("button", { name: "Sign in" }).click();
  };
  await enter();
  await p.getByRole("button", { name: "Your account" }).click();
  await p.getByRole("menuitem", { name: "Your account" }).click();
  await p.getByRole("button", { name: "Set up" }).click();
  await p.getByRole("dialog").getByLabel("Current password").fill("kims first password");
  await p.getByRole("button", { name: "Continue" }).click();
  await expect(p.getByRole("img", { name: /QR code/ })).toBeVisible();
  const secret = (await p.getByRole("dialog").textContent())!.match(/[A-Z2-7]{32}/)![0];
  await p.getByLabel("Code").fill(totp(secret));
  await p.getByRole("button", { name: "Turn on" }).click();
  await expect(p.getByText("Two-factor sign-in is on")).toBeVisible();
  await p.getByRole("button", { name: "Your account" }).click();
  await p.getByRole("menuitem", { name: "Sign out" }).click();
  await enter();
  await expect(p.getByLabel("Code from your authenticator app")).toBeVisible();
  await p.getByLabel("Code from your authenticator app").fill("000000");
  await p.getByRole("button", { name: "Sign in" }).click();
  await expect(p.getByRole("alert").first()).toBeVisible();
  await context.close();
});

test("an app signs in with OAuth and is approved here", async ({ page, hub }) => {
  await signIn(page, hub);
  const back = "http://127.0.0.1:9/callback";
  const client = await (await fetch(`${hub.url}/oauth/register`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ client_name: "Test app", redirect_uris: [back], token_endpoint_auth_method: "none" }) })).json();
  const verifier = "v".repeat(50);
  const challenge = Buffer.from(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(verifier))).toString("base64url");
  const query = new URLSearchParams({ response_type: "code", client_id: client.client_id, redirect_uri: back, code_challenge: challenge, code_challenge_method: "S256", state: "s1", resource: `${hub.url}/mcp` });
  let landed = "";
  await page.route(`${back}*`, (r) => ((landed = r.request().url()), r.fulfill({ body: "ok" })));
  await page.goto(`${hub.url}/oauth/authorize?${query}`);
  await expect(page.getByRole("heading", { name: "Connect Test app?" })).toBeVisible();
  // No tool is confirmed as read-only yet, so read-only access would show the app nothing.
  await expect(page.getByText(/It will be able to use 0 tools/)).toBeVisible();
  await expect(page.getByText(/would connect but see no tools/)).toBeVisible();
  await expect(page.getByRole("button", { name: "Approve" })).toBeDisabled();
  await page.getByLabel("Read-only").click();
  await expect(page.getByText(/It will be able to use [1-9]\d* tools/)).toBeVisible();
  await page.getByRole("button", { name: "Approve" }).click();
  await expect.poll(() => landed).toContain("code=");
  const token = await (await fetch(`${hub.url}/oauth/token`, { method: "POST", body: new URLSearchParams({ grant_type: "authorization_code", code: new URL(landed).searchParams.get("code")!, redirect_uri: back, client_id: client.client_id, code_verifier: verifier, resource: `${hub.url}/mcp` }) })).json();
  expect((await mcp(hub, "", token.access_token, "tools/list")).status).toBe(200);
  await page.goto(`${hub.url}/connections`);
  await page.getByRole("button", { name: "Limit to read-only" }).click();
  await expect(page.getByText("It sees no tools, because none is confirmed as read-only.")).toBeVisible();
  await page.getByRole("button", { name: "Allow all tools" }).click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Allow all tools" }).click();
  await expect(page.getByRole("button", { name: "Limit to read-only" })).toBeVisible();
  await page.getByRole("button", { name: /Disconnect/ }).click();
  await page.getByRole("button", { name: "Disconnect", exact: true }).last().click();
  await expect(page.getByText("No app has signed in yet")).toBeVisible();
  expect((await mcp(hub, "", token.access_token, "tools/list")).status).toBe(401);
});
