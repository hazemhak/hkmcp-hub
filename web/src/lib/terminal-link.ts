import { ApiError, api, csrfToken } from "./api";

export type Hello = {
  /** Position of the first byte that follows. */
  from: number;
  /** Start with an empty screen. */
  reset: boolean;
  /** Output up to here was made before anybody looked. */
  old_until: number;
  /** The beginning of the output is no longer there. */
  cut: boolean;
  before: string;
  cols: number;
  rows: number;
};
export type Over = { taken?: boolean; ended?: boolean; gone?: boolean; exit_code?: number | null; error?: string | null };
type Handlers = { hello: (h: Hello) => void; data: (b: Uint8Array) => void; over: (o: Over) => void; state: (s: "connecting" | "open") => void };

/** Set when a proxy in between does not pass WebSockets on. Then output comes as events and input goes in requests. */
let plain = false;
const bytes = (b64: string) => Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
function base64(b: Uint8Array) {
  let s = "";
  for (let i = 0; i < b.length; i += 8192) s += String.fromCharCode(...b.subarray(i, i + 8192));
  return btoa(s);
}

/** The way between a terminal in the hub and its screen here. Comes back by itself, without losing or repeating output. */
export class TerminalLink {
  private at: number | null = null;
  private socket?: WebSocket;
  private events?: EventSource;
  private retry?: ReturnType<typeof setTimeout>;
  private tries = 0;
  private heard = 0;
  private stopped = false;
  private queue: Uint8Array[] = [];
  private size?: [number, number];
  private sending = false;
  private acked = 0;
  private watch = setInterval(() => this.check(), 10_000);

  constructor(
    private id: string,
    private on: Handlers,
  ) {
    document.addEventListener("visibilitychange", this.check);
    window.addEventListener("online", this.check);
    this.open();
  }

  /** The hub says something every 20 seconds. After a longer silence the connection is dead, as after standby. */
  private check = () => {
    if ((this.socket || this.events) && Date.now() - this.heard > 45_000) this.lost();
  };

  private open() {
    if (this.stopped) return;
    this.heard = Date.now();
    this.on.state("connecting");
    if (plain) this.openEvents();
    else this.openSocket();
  }
  private openSocket() {
    const u = new URL(`/api/v1/native/terminals/${this.id}/socket`, location.href);
    u.protocol = u.protocol === "https:" ? "wss:" : "ws:";
    const s = new WebSocket(u);
    let greeted = false;
    this.socket = s;
    s.binaryType = "arraybuffer";
    s.onopen = () => s.send(JSON.stringify({ csrf: csrfToken(), from: this.at }));
    s.onmessage = (m) => {
      this.heard = Date.now();
      if (m.data instanceof ArrayBuffer) return this.take(new Uint8Array(m.data));
      const v = JSON.parse(m.data as string) as { hello?: Hello; over?: Over; ping?: boolean };
      if (v.ping) s.send("{}");
      if (v.hello) {
        greeted = true;
        this.greet(v.hello);
      }
      if (v.over) this.finish(v.over);
    };
    s.onclose = () => {
      if (this.socket !== s) return;
      this.socket = undefined;
      void this.lost(!greeted);
    };
  }
  private openEvents() {
    const e = new EventSource(`/api/v1/native/terminals/${this.id}/stream${this.at === null ? "" : `?from=${this.at}`}`);
    this.events = e;
    const hear = <T,>(name: string, f: (v: T) => void, parse: (s: string) => T) =>
      e.addEventListener(name, (m) => {
        this.heard = Date.now();
        f(parse((m as MessageEvent<string>).data));
      });
    hear<Hello>("hello", (h) => this.greet(h), JSON.parse);
    hear("data", (b) => this.take(b), bytes);
    hear<Over>("over", (o) => this.finish(o), JSON.parse);
    hear("ping", () => {}, String);
    // Its own way to come back would ask for the old position again.
    e.onerror = () => {
      if (this.events === e) void this.lost();
    };
  }

  private greet(h: Hello) {
    this.tries = 0;
    this.at = h.from;
    this.acked = h.from;
    this.on.hello(h);
    this.on.state("open");
    void this.send();
  }
  private take(b: Uint8Array) {
    this.at = (this.at ?? 0) + b.length;
    this.on.data(b);
  }
  /** Tells the hub how much is on the screen, so that endless output does not pile up here. */
  drawn(to: number) {
    if (to - this.acked < 128 * 1024 || !this.socket || this.socket.readyState !== WebSocket.OPEN) return;
    this.acked = to;
    this.socket.send(JSON.stringify({ drawn: to }));
  }

  type(b: Uint8Array) {
    if (this.stopped) return;
    this.queue.push(b);
    void this.send();
  }
  resize(cols: number, rows: number) {
    this.size = [cols, rows];
    void this.send();
  }
  private async send() {
    if (this.stopped || this.sending) return;
    if (this.socket) {
      // Typed text waits until the hub has said that this window has the terminal.
      if (this.socket.readyState !== WebSocket.OPEN || !this.heardHello) return;
      if (this.size) this.socket.send(JSON.stringify({ size: this.size }));
      this.size = undefined;
      for (const b of this.queue) for (let i = 0; i < b.length; i += 65536) this.socket.send(b.slice(i, i + 65536));
      this.queue = [];
      return;
    }
    if (!this.events || !this.heardHello) return;
    this.sending = true;
    try {
      // One request at a time keeps the order. What is typed meanwhile goes with the next one.
      while ((this.queue.length || this.size) && !this.stopped) {
        const { size } = this;
        this.size = undefined;
        const all = new Uint8Array(await new Blob(this.queue.splice(0) as BlobPart[]).arrayBuffer());
        const part = all.subarray(0, 512 * 1024);
        if (all.length > part.length) this.queue.unshift(all.subarray(part.length));
        await api("POST", `/native/terminals/${this.id}/input`, { data: base64(part), ...(size && { size }) });
      }
    } catch {
      // It is not known whether the text arrived. Sending it twice would be worse.
      this.queue = [];
    } finally {
      this.sending = false;
    }
  }
  private get heardHello() {
    return this.tries === 0 && this.at !== null;
  }

  private drop() {
    const { socket, events } = this;
    this.socket = undefined;
    this.events = undefined;
    socket?.close();
    events?.close();
    clearTimeout(this.retry);
  }
  private async lost(refused = false) {
    this.drop();
    if (this.stopped) return;
    this.tries++;
    this.on.state("connecting");
    // An ordinary request tells what is wrong: the hub is away, the session ended, or only the socket does not work.
    try {
      const all = await api<{ id: string }[]>("GET", "/native/terminals");
      if (this.stopped) return;
      if (!all.some((t) => t.id === this.id)) return this.finish({ gone: true });
      if (refused) plain = true;
    } catch (e) {
      if (e instanceof ApiError && (e.status === 401 || e.status === 403)) return this.stop();
    }
    clearTimeout(this.retry);
    if (!this.stopped) this.retry = setTimeout(() => this.open(), refused && plain ? 0 : Math.min(8000, 250 * 2 ** Math.min(this.tries, 6)));
  }
  private finish(o: Over) {
    this.stop();
    this.on.over(o);
  }
  stop() {
    this.stopped = true;
    this.drop();
    clearInterval(this.watch);
    document.removeEventListener("visibilitychange", this.check);
    window.removeEventListener("online", this.check);
  }
}
