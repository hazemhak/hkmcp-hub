import { type ChildProcess, execFileSync, spawn, spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { connect } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect } from "@playwright/test";
import { freePort } from "./hub";

/** FreeRDP's server with a virtual screen, as in tests/desktop.rs: one colour, and a terminal that writes down what it gets. */
export class Rdp {
  dir = mkdtempSync(join(tmpdir(), "hkmcp-rdp-"));
  port = 0;
  display = "";
  private procs: ChildProcess[] = [];
  private run(program: string, ...args: string[]) {
    this.procs.push(spawn(program, args, { stdio: "ignore", env: { ...process.env, DISPLAY: this.display, HOME: this.dir } }));
  }
  async start() {
    this.port = await freePort();
    const n = 1000 + (this.port % 5000);
    this.display = `:${n}`;
    this.run("Xvfb", this.display, "-screen", "0", "1280x720x24", "-nolisten", "tcp", "-noreset");
    // The X server needs a moment until it lets programs in.
    await expect.poll(() => spawnSync("xsetroot", ["-display", this.display, "-solid", "#2060A0"]).status).toBe(0);
    this.run("xterm", "-geometry", "60x10+100+100", "-e", "sh", "-c", `cat > ${this.dir}/typed`);
    writeFileSync(join(this.dir, "sam"), execFileSync("winpr-hash3", ["-u", "sam", "-p", "a good password", "-f", "sam"]));
    await expect.poll(() => existsSync(join(this.dir, "typed"))).toBe(true);
    this.run("freerdp-shadow-cli3", `/port:${this.port}`, "/bind-address:127.0.0.1", `/sam-file:${this.dir}/sam`, "/sec:nla");
    await expect
      .poll(() => new Promise((ok) => connect(this.port, "127.0.0.1").on("connect", function () { this.destroy(); ok(true); }).on("error", () => ok(false))))
      .toBe(true);
  }
  get typed() {
    return readFileSync(join(this.dir, "typed"), "utf8");
  }
  stop() {
    this.procs.reverse().forEach((p) => p.kill());
    rmSync(this.dir, { recursive: true, force: true });
  }
}
