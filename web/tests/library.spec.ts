import { type ChildProcess, spawn } from "node:child_process";
import type { Page } from "@playwright/test";
import { call, expect, freePort, mock, signIn, test } from "./hub";

/** The mock is a server with its own login page, which agrees at once. GitLab stands for it, because people run GitLab themselves. */
let login: ChildProcess;
let address = "";
test.beforeAll(async () => {
  const port = await freePort();
  address = `http://127.0.0.1:${port}/mcp`;
  login = spawn(mock, ["--login", String(port)], { stdio: "ignore" });
  await expect.poll(() => fetch(address).then(() => true, () => false)).toBe(true);
});
test.afterAll(() => void login.kill("SIGKILL"));

async function fillGitlab(page: Page, name: string) {
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("textbox", { name: "Name" }).fill(name);
  await dialog.getByRole("textbox", { name: "Address" }).fill(address);
  await dialog.getByLabel("It is on my home network").click();
  return dialog;
}

test("services are in sections and can be searched and filtered", async ({ page, hub }) => {
  await signIn(page, hub);
  await page.getByRole("link", { name: "Services Library" }).click();
  const section = (name: string) => page.getByRole("region", { name: new RegExp(`^${name}`) });
  await expect(section("Communication").getByRole("heading", { name: "Gmail" })).toBeVisible();
  await expect(section("Productivity").getByRole("heading", { name: "Notion" })).toBeVisible();

  await page.getByRole("button", { name: /^Databases/ }).click();
  await expect(section("Databases").getByRole("heading", { name: "Supabase" })).toBeVisible();
  await expect(section("Communication")).toHaveCount(0);
  await page.getByRole("button", { name: /^All categories/ }).click();

  await page.getByPlaceholder("Search services").fill("figma");
  await expect(page.getByText("Not open to this hub")).toBeVisible();
  await expect(page.getByRole("button", { name: "Connect Figma" })).toHaveCount(0);
  await page.getByPlaceholder("Search services").fill("no such service");
  await page.getByRole("button", { name: "Show all services" }).click();

  // Gmail needs its setup first, so the steps and the address to register are shown.
  await page.getByRole("button", { name: "Connect Gmail", exact: true }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByText("One-time setup at Google")).toBeVisible();
  await expect(dialog.getByText(`${hub.url}/api/v1/oauth/callback`)).toBeVisible();
  await expect(dialog.getByRole("button", { name: "Go to sign-in" })).toBeDisabled();
});

test("a login that returns to the hub connects the service", async ({ page, hub }) => {
  await signIn(page, hub);
  await page.goto(`${hub.url}/library`);
  await page.getByRole("button", { name: "Connect GitLab", exact: true }).click();
  const dialog = await fillGitlab(page, "Work code");
  await dialog.getByRole("button", { name: "Go to sign-in" }).click();
  await expect(page.getByText(/Signed in\. \d+ tools are ready\./)).toHaveCount(1);
  await expect(page).toHaveURL(`${hub.url}/library`);
  const accounts = page.getByRole("region", { name: /^Your accounts/ });
  await expect(accounts.getByRole("listitem").filter({ hasText: "Work code" })).toContainText("Online");
  await expect(page.getByText("1 connected")).toBeVisible();
  // It is not a marketplace server, so it has no version to update.
  await page.goto(`${hub.url}/installed`);
  await expect(page.getByRole("status", { name: "Loading" })).toHaveCount(0);
  await expect(page.getByRole("heading", { name: "Installed MCPs" })).toBeVisible();
  await expect(page.locator("main").getByText("Work code")).toHaveCount(0);
  // Other files share this hub.
  const all: { id: string; name: string }[] = await call(page, "GET", "/servers");
  await call(page, "DELETE", `/servers/${all.find((s) => s.name === "Work code")!.id}`);
});

test("a pasted address finishes the login, also for a service that is not listed", async ({ page, hub }) => {
  await signIn(page, hub);
  await page.goto(`${hub.url}/library`);
  await page.getByRole("button", { name: "Another service" }).click();
  const form = await fillGitlab(page, "My server");
  await form.getByText("More options").click();
  await form.getByLabel("Return to localhost and paste the address").click();
  await form.getByRole("button", { name: "Go to sign-in" }).click();

  const dialog = page.getByRole("dialog", { name: "Sign in and paste the address" });
  const url = (await dialog.getByRole("link", { name: "Open the login page" }).getAttribute("href"))!;
  const back = (await fetch(url, { redirect: "manual" })).headers.get("location")!;
  expect(back).toContain("http://localhost:");

  await dialog.getByLabel("Address of the page").fill("http://localhost/");
  await dialog.getByRole("button", { name: "Finish sign-in" }).click();
  await expect(page.getByText(/Paste the whole address/)).toBeVisible();
  await dialog.getByLabel("Address of the page").fill(back);
  await dialog.getByRole("button", { name: "Finish sign-in" }).click();
  await expect(page.getByText(/Signed in\. \d+ tools are ready\./)).toBeVisible();

  const row = page.getByRole("region", { name: /^Your accounts/ }).getByRole("listitem").filter({ hasText: "My server" });
  await expect(row.getByRole("button", { name: "Sign in again" })).toBeVisible();
  await row.getByRole("button", { name: "Remove My server" }).click();
  await page.getByRole("alertdialog").getByRole("button", { name: "Remove" }).click();
  await expect(row).toHaveCount(0);
  expect((await call(page, "GET", "/servers")).some((s: { name: string }) => s.name === "My server")).toBe(false);
});

test("the page tells why a login failed", async ({ page, hub }) => {
  await signIn(page, hub);
  await page.goto(`${hub.url}/library?oauth_error=access_denied`);
  await expect(page.getByText("The sign-in did not work: access_denied")).toHaveCount(1);
  await expect(page).toHaveURL(`${hub.url}/library`);
});
