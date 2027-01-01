import { existsSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { call, expect, fits, mcp, pick, shot, signIn, test } from "./hub";
import { Sshd } from "./sshd";

test("an administrator adds a server, checks its key and works on it", async ({ page, hub }) => {
  const sshd = new Sshd();
  await sshd.start();
  try {
    await signIn(page, hub);
    await page.getByRole("link", { name: "SSH Manager" }).click();
    await page.getByRole("button", { name: "Turn on" }).click();
    await page.getByRole("tab", { name: "Servers" }).click();
    await page.getByRole("button", { name: "Add server" }).first().click();
    const add = page.getByRole("dialog");
    await add.getByLabel("Server name").fill("Box");
    await add.getByLabel("IP address or hostname").fill("127.0.0.1");
    await add.getByLabel("SSH port").fill(String(sshd.port));
    await add.getByLabel("Username").fill(sshd.user);
    await pick(page, "Sign in with", "SSH private key");
    await add.getByLabel("SSH private key").fill(sshd.key);
    await add.getByRole("button", { name: "Test Connection" }).click();
    // Nothing is sent to a host that nobody has confirmed.
    await expect(add.getByText(sshd.fingerprint)).toBeVisible();
    expect(sshd.log).not.toContain("Accepted ");
    await shot(page, "add");
    await add.getByLabel("I compared the fingerprint and it is the right one").check();
    await add.getByRole("button", { name: "Trust this key" }).click();
    await expect(add.getByText("Connection works")).toBeVisible();
    await shot(page, "added");
    await add.getByRole("button", { name: "Save and Connect" }).click();
    await expect(add).toBeHidden();
    const row = page.getByRole("row", { name: /Box/ });
    await expect(row.getByText("Connected")).toBeVisible();
    await shot(page, "servers");

    await row.getByRole("link", { name: "Box" }).click();
    await expect(page.getByText("Kernel")).toBeVisible();
    await page.getByRole("tab", { name: "Processes" }).click();
    await expect(page.getByText("sshd").first()).toBeVisible();

    // Files: a new one, changed in the editor, renamed and deleted.
    await page.getByRole("tab", { name: "File Manager" }).click();
    await page.getByRole("button", { name: "Type a path" }).click();
    await page.getByRole("textbox", { name: "Folder" }).fill(sshd.dir);
    await page.getByRole("button", { name: "Open", exact: true }).click();
    await page.getByRole("button", { name: "New folder" }).click();
    await page.getByRole("dialog").getByLabel("Name").fill("work");
    await page.getByRole("dialog").getByRole("button", { name: "Create" }).click();
    await page.getByRole("button", { name: "work", exact: true }).click();
    await expect(page.getByText("This folder is empty")).toBeVisible();
    const file = join(sshd.dir, "work", "notes.conf");
    await page.getByRole("button", { name: "New file" }).click();
    await page.getByRole("dialog").getByLabel("Name").fill("notes.conf");
    await page.getByRole("button", { name: "Next" }).click();
    await page.getByLabel("Contents of notes.conf").fill("color = green\n");
    await page.getByRole("dialog").getByRole("button", { name: "Save" }).click();
    await expect.poll(() => existsSync(file) && readFileSync(file, "utf8")).toBe("color = green\n");
    await page.getByRole("button", { name: "notes.conf", exact: true }).click();
    await page.getByLabel("Contents of notes.conf").fill("color = blue\n");
    await shot(page, "editor");
    await page.getByRole("dialog").getByRole("button", { name: "Save" }).click();
    await page.getByRole("alertdialog").getByRole("button", { name: "Save" }).click();
    await expect.poll(() => readFileSync(file, "utf8")).toBe("color = blue\n");
    await expect(page.getByRole("dialog")).toHaveCount(0);
    await page.getByLabel("Files to upload").setInputFiles({ name: "big.bin", mimeType: "application/octet-stream", buffer: Buffer.alloc(3_000_000, 7) });
    await expect(page.getByRole("button", { name: "big.bin", exact: true })).toBeVisible();
    expect(statSync(join(sshd.dir, "work", "big.bin")).size).toBe(3_000_000);
    await page.getByRole("button", { name: "Actions for big.bin" }).click();
    const [download] = await Promise.all([page.waitForEvent("download"), page.getByRole("menuitem", { name: "Download" }).click()]);
    expect(statSync(await download.path()).size).toBe(3_000_000);
    expect(download.url()).toMatch(/^http/);
    await page.getByRole("button", { name: "Actions for big.bin" }).click();
    await page.getByRole("menuitem", { name: "Rename" }).click();
    await page.getByRole("dialog").getByLabel("New name").fill("small.bin");
    await page.getByRole("dialog").getByRole("button", { name: "Rename" }).click();
    await page.getByRole("button", { name: "Actions for small.bin" }).click();
    await page.getByRole("menuitem", { name: "Delete" }).click();
    await page.getByRole("alertdialog").getByRole("button", { name: "Delete" }).click();
    await expect(page.getByRole("button", { name: "small.bin", exact: true })).toHaveCount(0);
    expect(existsSync(join(sshd.dir, "work", "small.bin"))).toBe(false);

    await page.getByRole("tab", { name: "Commands" }).click();
    await page.getByLabel("Command", { exact: true }).fill("echo $((6 * 7)); exit 3");
    await page.getByRole("button", { name: "Run", exact: true }).click();
    await page.getByRole("alertdialog").getByRole("button", { name: "Run" }).click();
    await expect(page.getByText("42", { exact: true })).toBeVisible();
    await expect(page.getByText("Exit code 3")).toBeVisible();
    await shot(page, "command");

    // An app asks for a command. It runs only after somebody here has agreed.
    const { id } = (await call(page, "GET", "/native/targets"))[0];
    await call(page, "POST", `/native/targets/${id}/permissions`, { rule: { profile: "administrator" } });
    await page.goto(`${hub.url}/ssh?tab=servers`);
    await page.getByRole("checkbox", { name: "Allow MCP access to Box" }).click();
    await expect(page.getByText("AI apps may use Box now")).toBeVisible();
    const { token: key } = await call(page, "POST", "/keys", { name: "Assistant" });
    const ask = mcp(hub, "", key, "tools/call", { name: "ssh_execute", arguments: { action: "run", server_id: "Box", command: `touch ${sshd.dir}/agreed` } });
    await page.goto(`${hub.url}/ssh`);
    await expect(page.getByRole("link", { name: "SSH Manager" })).toContainText("1");
    await page.getByRole("button", { name: "View details" }).click();
    await expect(page.getByRole("dialog")).toContainText(`touch ${sshd.dir}/agreed`);
    expect(existsSync(join(sshd.dir, "agreed"))).toBe(false);
    await shot(page, "approval");
    await page.getByRole("dialog").getByRole("button", { name: "Approve once" }).click();
    expect((await ask).result.isError).not.toBe(true);
    expect(existsSync(join(sshd.dir, "agreed"))).toBe(true);
    await page.getByRole("tab", { name: "Command History" }).click();
    await expect(page.getByText("Approved and done")).toBeVisible();
    await shot(page, "history");

    // Full control: a warning first, then the same app is not asked any more, until it is off again.
    const make = (file: string) => mcp(hub, "", key, "tools/call", { name: "ssh_execute", arguments: { action: "run", server_id: "Box", command: `touch ${sshd.dir}/${file}` } });
    await page.goto(`${hub.url}/ssh/${id}`);
    const control = page.getByRole("switch", { name: "Full control for AI apps" });
    await expect(control).not.toBeChecked();
    await control.click();
    const warning = page.getByRole("dialog");
    await expect(warning).toContainText("Nobody is asked first");
    await expect(warning.getByRole("button", { name: "Turn on full control" })).toBeDisabled();
    await shot(page, "full-control-warning");
    await warning.getByRole("button", { name: "Cancel" }).click();
    await expect(control).not.toBeChecked();
    await control.click();
    await warning.getByLabel("I understand the risk").check();
    await warning.getByRole("button", { name: "Turn on full control" }).click();
    await expect(control).toBeChecked();
    await expect(page.getByText("Full control", { exact: true })).toBeVisible();
    await shot(page, "full-control-on");
    expect((await make("alone")).result.isError).not.toBe(true);
    expect(existsSync(join(sshd.dir, "alone"))).toBe(true);
    await page.goto(`${hub.url}/ssh?tab=servers`);
    await expect(page.getByRole("row", { name: /Box/ }).getByText("Full control")).toBeVisible();
    await shot(page, "full-control-list");
    await page.getByRole("button", { name: "Actions for Box" }).click();
    await page.getByRole("menuitem", { name: "Permissions" }).click();
    await control.click();
    await expect(control).not.toBeChecked();
    await shot(page, "full-control-permissions");
    await page.getByRole("dialog").getByRole("button", { name: "Cancel" }).click();
    await expect(page.getByRole("row", { name: /Box/ }).getByText("Full control")).toHaveCount(0);
    const { settings } = await call(page, "GET", "/settings");
    await call(page, "PUT", "/settings", { settings: { ...settings, native: { ...settings.native, approval_wait_secs: 0 } } });
    expect(JSON.stringify(await make("asks"))).toContain("approval_required");
    expect(existsSync(join(sshd.dir, "asks"))).toBe(false);
    await call(page, "PUT", "/settings", { settings });

    await page.getByRole("button", { name: "Actions for Box" }).click();
    await page.getByRole("menuitem", { name: "Remove" }).click();
    await page.getByRole("alertdialog").getByRole("button", { name: "Remove" }).click();
    await expect(page.getByRole("link", { name: "Box" })).toHaveCount(0);
  } finally {
    sshd.stop();
  }
});

test("the SSH pages fit in both languages, themes and on a phone", async ({ page, hub }) => {
  test.setTimeout(240_000);
  const sshd = new Sshd();
  await sshd.start();
  try {
    await signIn(page, hub);
    await call(page, "POST", "/servers/native-ssh/enabled", { enabled: true });
    const x = await call(page, "POST", "/native/targets", sshd.target("A server with quite a long name", { config: { allowed_paths: [sshd.dir] }, rule: { profile: "operator" }, tags: ["home", "test"] }));
    await call(page, "POST", `/native/targets/${x.id}/full-control`, { on: true, understood: true });
    await call(page, "POST", "/native/presets", { manager: "ssh", name: "Newest log lines", description: "Reads the log of a service", command: "journalctl -u {service} -n 50 --no-pager", approval: true });
    await call(page, "POST", "/native/groups", { manager: "ssh", name: "Home", rule: { profile: "monitoring" } });
    await call(page, "POST", "/native/run", { op: "ssh_system_status", params: { server_id: x.id } });
    const pages = [
      ...["overview", "servers", "files", "connections", "history", ...["limits", "tools", "clients", "credentials", "groups", "presets"].map((s) => `settings&section=${s}`)].map((t) => `/ssh?tab=${t}`),
      ...["overview", "processes", "services", "logs", "packages", "files", "commands", "history"].map((t) => `/ssh/${x.id}?tab=${t}`),
    ];
    await fits(page, hub, pages);
    for (const p of await call(page, "GET", "/native/presets")) await call(page, "DELETE", `/native/presets/${p.id}`);
    await call(page, "DELETE", `/native/targets/${x.id}`);
    for (const g of await call(page, "GET", "/native/groups")) await call(page, "DELETE", `/native/groups/${g.id}`);
  } finally {
    sshd.stop();
  }
});
