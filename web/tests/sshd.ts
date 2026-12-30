import { type ChildProcess, execFileSync, spawn } from "node:child_process";
import { closeSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, openSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir, userInfo } from "node:os";
import { join } from "node:path";
import { expect } from "@playwright/test";
import { freePort } from "./hub";

/** A real OpenSSH server for one test, as the account that runs the test. */
export class Sshd {
  dir = mkdtempSync(join(tmpdir(), "hkmcp-sshd-"));
  port = 0;
  user = userInfo().username;
  proc?: ChildProcess;
  async start() {
    for (const k of ["host", "user"]) execFileSync("ssh-keygen", ["-q", "-t", "ed25519", "-N", "", "-C", "test", "-f", join(this.dir, k)]);
    copyFileSync(join(this.dir, "user.pub"), join(this.dir, "allowed"));
    // Root's sshd wants this folder. It never exists in a fresh container.
    if (this.user === "root" && !existsSync("/run/sshd")) mkdirSync("/run/sshd");
    this.port = await freePort();
    writeFileSync(
      join(this.dir, "config"),
      `Port ${this.port}\nListenAddress 127.0.0.1\nHostKey ${this.dir}/host\nAuthorizedKeysFile ${this.dir}/allowed\nPidFile none\nStrictModes no\nPermitRootLogin yes\nUsePAM no\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nMaxSessions 20\nAcceptEnv LANG LC_*\nSubsystem sftp internal-sftp\n`,
    );
    const log = openSync(join(this.dir, "log"), "a");
    this.proc = spawn("/usr/sbin/sshd", ["-D", "-e", "-f", join(this.dir, "config")], { stdio: ["ignore", "ignore", log] });
    closeSync(log);
    await expect.poll(() => this.log).toContain("Server listening");
  }
  get log() {
    return readFileSync(join(this.dir, "log"), "utf8");
  }
  get key() {
    return readFileSync(join(this.dir, "user"), "utf8");
  }
  get fingerprint() {
    return execFileSync("ssh-keygen", ["-lf", join(this.dir, "host.pub")], { encoding: "utf8" }).split(" ")[1]!;
  }
  /** What the API needs to add it. */
  target(name: string, more: object = {}) {
    return { manager: "ssh", name, host: "127.0.0.1", port: this.port, username: this.user, auth: "key", secret: { key: this.key }, host_key: readFileSync(join(this.dir, "host.pub"), "utf8").split(" ").slice(0, 2).join(" "), ...more };
  }
  stop() {
    this.proc?.kill();
    rmSync(this.dir, { recursive: true, force: true });
  }
}
