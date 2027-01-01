import { createServer } from "node:http";
import { readFileSync } from "node:fs";
import type { AddressInfo } from "node:net";
import { addMock, allowMock, call, expect, mock, pick, signIn, test } from "./hub";

test("a local server: test, add, change, tools, restart, go back, remove", async ({ page, hub }) => {
  await signIn(page, hub);
  await allowMock(page);
  await page.goto(`${hub.url}/servers`);
  await page.getByRole("button", { name: "Add a server" }).first().click();
  const sheet = page.getByRole("dialog");
  await sheet.getByLabel("Name", { exact: true }).fill("Home lights");
  await sheet.getByLabel("Program").fill("bash");
  await sheet.getByRole("button", { name: "Test connection" }).click();
  await expect(sheet.getByText(/the hub never starts it/)).toBeVisible();
  await sheet.getByLabel("Program").fill(mock);
  await sheet.getByRole("button", { name: "Add variable" }).click();
  await sheet.getByLabel("API_KEY").fill("MOCK_SECRET");
  await sheet.getByLabel("Value", { exact: true }).fill("open-sesame");
  await sheet.getByRole("button", { name: "Test connection" }).click();
  await expect(sheet.getByText(/It works: .* offers 13 tools/)).toBeVisible();
  await sheet.getByRole("button", { name: "Add server" }).click();
  await expect(page.getByRole("heading", { name: /Home lights/ })).toBeVisible();
  await expect(page.getByText("Returns its text")).toBeVisible();
  // The saved secret never comes back to the browser.
  await page.getByRole("button", { name: "Change" }).click();
  await expect(sheet.getByLabel("Value", { exact: true })).toHaveValue("");
  await expect(sheet.getByPlaceholder("Saved. Type to replace it.")).toBeVisible();
  await sheet.getByRole("button", { name: "Show advanced options" }).click();
  await sheet.getByLabel("Description").fill("Lamps");
  await sheet.getByLabel("Request timeout (seconds)").fill("77");
  await sheet.getByRole("button", { name: "Save" }).click();
  await expect(page.getByText("Lamps", { exact: true })).toBeVisible();

  await page.getByRole("switch", { name: "echo: on or off" }).click();
  await expect(page.getByRole("switch", { name: "echo: on or off" })).not.toBeChecked();
  await page.getByLabel("Select add").click();
  await page.getByRole("button", { name: "Confirm read-only" }).click();
  await page.getByRole("button", { name: "They only read" }).click();
  await expect(page.getByRole("row", { name: /^Select add/ }).getByText("Confirmed")).toBeVisible();

  await page.getByRole("button", { name: "Restart" }).click();
  await expect(page.getByText("Home lights was restarted")).toBeVisible();
  await page.getByRole("tab", { name: "Prompts (1)" }).click();
  await page.getByRole("tab", { name: "Resources (2)" }).click();
  await page.getByRole("tab", { name: "Details" }).click();
  await expect(page.getByText("Added by hand")).toBeVisible();
  await page.getByRole("button", { name: "Go back to the earlier setup" }).click();
  await page.getByRole("button", { name: "Go back", exact: true }).click();
  await expect(page.getByText("The earlier setup is back")).toBeVisible();
  await page.getByRole("button", { name: "Change" }).click();
  await sheet.getByRole("button", { name: "Show advanced options" }).click();
  await expect(sheet.getByLabel("Request timeout (seconds)")).toHaveValue("");
  await sheet.getByRole("button", { name: "Cancel" }).click();

  await page.getByRole("switch", { name: "Home lights: on or off" }).click();
  await expect(page.getByText("Off", { exact: true }).first()).toBeVisible();
  await page.getByRole("button", { name: "Remove", exact: true }).click();
  await page.getByRole("button", { name: "Remove", exact: true }).last().click();
  await expect(page.getByText("Home lights was removed")).toBeVisible();
  await expect(page).toHaveURL(/\/servers$/);
});

test("import and export a client file", async ({ page, hub }) => {
  await signIn(page, hub);
  await allowMock(page);
  await page.goto(`${hub.url}/servers`);
  await page.getByRole("button", { name: "Import", exact: true }).click();
  await page.getByLabel("Or paste the text").fill(JSON.stringify({ mcpServers: { alpha: { command: mock, args: [] }, shell: { command: "bash", args: ["-c", "true"] } } }));
  await page.getByRole("button", { name: "Review" }).click();
  await expect(page.getByText("Cannot be added")).toBeVisible();
  await page.getByRole("button", { name: /Approve and add 1 server/ }).click();
  await expect(page.getByText("1 server added")).toBeVisible();
  await expect(page.getByRole("link", { name: "alpha" })).toBeVisible();
  const download = page.waitForEvent("download");
  await page.getByRole("button", { name: "Export" }).click();
  const file = JSON.parse(readFileSync(await (await download).path(), "utf8"));
  expect(file.mcpServers.alpha.command).toBe(mock);
});

test("a web service becomes tools", async ({ page, hub }) => {
  const web = createServer((q, r) => {
    r.setHeader("content-type", "application/json");
    r.end(JSON.stringify({ path: q.url, key: q.headers["x-key"] ?? null }));
  });
  await new Promise<void>((ok) => web.listen(0, "127.0.0.1", ok));
  const base = `http://127.0.0.1:${(web.address() as AddressInfo).port}`;
  await signIn(page, hub);
  await page.goto(`${hub.url}/servers`);
  await page.getByRole("button", { name: "Add a server" }).first().click();
  const sheet = page.getByRole("dialog");
  await sheet.getByRole("radio", { name: /REST API/ }).click();
  await sheet.getByLabel("Or paste it here (JSON or YAML)").fill(
    JSON.stringify({ openapi: "3.0.0", info: { title: "Shop", version: "1" }, servers: [{ url: base }], paths: { "/items/{id}": { get: { operationId: "getItem", summary: "One item", parameters: [{ name: "id", in: "path", required: true, schema: { type: "string" } }], responses: {} } } } }),
  );
  await sheet.getByRole("button", { name: "Read the document" }).click();
  await expect(sheet.getByText("Tools (1 of 1 on)")).toBeVisible();
  await sheet.getByLabel("Allow private network addresses").click();
  await sheet.getByRole("button", { name: "Add server" }).click();
  await expect(sheet).toBeHidden();
  await expect(page.getByText("One item")).toBeVisible();
  await page.goto(`${hub.url}/playground`);
  await page.getByRole("button", { name: /shop__getItem/i }).click();
  await page.getByLabel("id", { exact: true }).fill("7");
  await page.getByRole("button", { name: "Run", exact: true }).click();
  await expect(page.getByText("/items/7").first()).toBeVisible();
  web.close();
});

test("playground shows results, failures and cancels", async ({ page, hub }) => {
  await signIn(page, hub);
  await addMock(page, "Play");
  await page.goto(`${hub.url}/playground`);
  await page.getByPlaceholder("Find by name").fill("play__");
  await page.getByRole("button", { name: /play__add/ }).click();
  await page.getByLabel("a", { exact: true }).fill("2");
  await page.getByLabel("b", { exact: true }).fill("40");
  await page.getByRole("button", { name: "Run" }).click();
  await expect(page.getByText("42").first()).toBeVisible();
  await page.getByRole("button", { name: "Raw JSON" }).click();
  await page.getByRole("button", { name: /play__fail/ }).click();
  await page.getByRole("button", { name: "Run" }).click();
  await expect(page.getByText("it failed")).toBeVisible();
  await page.getByRole("button", { name: /play__sleep/ }).click();
  await page.getByRole("spinbutton").first().fill("20000");
  await page.getByRole("button", { name: "Run" }).click();
  await page.getByRole("button", { name: "Cancel" }).click();
  await expect(page.getByRole("button", { name: "Run" })).toBeEnabled();
  await page.getByRole("tab", { name: "Prompts" }).click();
  await page.getByRole("tab", { name: "Resources" }).click();
  await expect(page.getByText(/mock:|file:|note/).first()).toBeVisible();
  // Tools Explorer filters.
  await page.goto(`${hub.url}/tools`);
  await pick(page, "Server", "Play");
  await page.getByPlaceholder("Find a tool").fill("adds two");
  await expect(page.getByText("1 tool", { exact: true })).toBeVisible();
});

test("the address in an error can be opened", async ({ page, hub }) => {
  await signIn(page, hub);
  const link = "https://console.cloud.google.com/flows/enableapi?apiid=gmailmcp.googleapis.com,gmail.googleapis.com,docsmcp.googleapis.com,docs.googleapis.com&project=123456";
  const error = `docs, gmail: Google refused (403 Forbidden). Turn the service on in your Google Cloud project: ${link} If it is on already, sign in again and allow every permission.`;
  const { id } = await call(page, "POST", "/servers", { name: "Refused", kind: "http", enabled: false, config: { url: "https://example.com/mcp" } });
  await page.route(`**/api/v1/servers/${id}`, async (r) => {
    const s = await (await r.fetch()).json();
    await r.fulfill({ json: { ...s, enabled: true, status: { ...s.status, state: "error", error } } });
  });
  await page.goto(`${hub.url}/servers/${id}`);
  await expect(page.getByRole("link", { name: link })).toHaveAttribute("href", link);
  await expect(page.getByText("If it is on already")).toBeVisible();
  await call(page, "DELETE", `/servers/${id}`);
});
