import { csrfToken } from "./api";
import type { Monitor, Picture, PictureProfile, Status } from "./computer";

export type Hand =
  | { k: "move"; x: number; y: number }
  | { k: "button"; x: number; y: number; button: "left" | "right" | "middle"; down: boolean }
  | { k: "wheel"; x: number; y: number; dx: number; dy: number }
  | { k: "key"; code: string; down: boolean }
  | { k: "text"; text: string };
export type Told = { status: Status; latency_ms: number | null; manual: boolean; manual_by: string | null; monitors: Monitor[] };
export type Stats = { fps: number; kbps: number; capture: number; encode: number };
type Head = { seq: number; monitor: number; width: number; height: number; whole: boolean; capture_us: number; encode_us: number; tiles: [number, number, number, number, string, number][] };

/** The picture of a computer, drawn on a canvas, and the way back for mouse and keyboard. */
export class ScreenLink {
  private socket?: WebSocket;
  private stopped = false;
  private again?: ReturnType<typeof setTimeout>;
  private drawn = Promise.resolve();
  private hands: Hand[] = [];
  private sending = 0;
  private wish: Record<string, unknown> = {};
  private count = { frames: 0, bytes: 0, capture: 0, encode: 0, since: performance.now() };
  private timer: ReturnType<typeof setInterval>;

  constructor(
    private id: string,
    private canvas: HTMLCanvasElement,
    private on: { state: (s: "connecting" | "open" | "closed") => void; told: (t: Told) => void; stats: (s: Stats) => void },
  ) {
    this.open();
    this.timer = setInterval(() => {
      const c = this.count;
      const now = performance.now();
      const s = (now - c.since) / 1000;
      this.count = { frames: 0, bytes: 0, capture: 0, encode: 0, since: now };
      on.stats({ fps: c.frames / s, kbps: (c.bytes * 8) / 1000 / s, capture: c.frames ? c.capture / c.frames / 1000 : 0, encode: c.frames ? c.encode / c.frames / 1000 : 0 });
    }, 2000);
  }
  private open() {
    this.on.state("connecting");
    const u = new URL(`/api/v1/computers/${this.id}/screen`, location.href);
    u.protocol = u.protocol === "https:" ? "wss:" : "ws:";
    const s = new WebSocket(u);
    this.socket = s;
    s.binaryType = "arraybuffer";
    s.onopen = () => {
      s.send(JSON.stringify({ csrf: csrfToken() }));
      if (Object.keys(this.wish).length) s.send(JSON.stringify(this.wish));
      this.on.state("open");
    };
    s.onmessage = (m) => {
      // Pictures build on each other, so they are drawn one after the other.
      if (m.data instanceof ArrayBuffer) {
        const data = m.data;
        this.drawn = this.drawn.then(() => this.draw(s, data)).catch(() => s.close());
      } else this.on.told(JSON.parse(m.data as string) as Told);
    };
    s.onclose = () => {
      if (this.stopped || this.socket !== s) return;
      this.on.state("closed");
      this.again = setTimeout(() => this.open(), 2000);
    };
  }
  private async draw(s: WebSocket, data: ArrayBuffer) {
    if (this.socket !== s || this.stopped) return;
    const length = new DataView(data).getUint32(0, true);
    const head = JSON.parse(new TextDecoder().decode(new Uint8Array(data, 4, length))) as Head;
    let at = 4 + length;
    const tiles = head.tiles.map(([x, y, w, h, mime, size]) => {
      const blob = new Blob([new Uint8Array(data, at, size)], { type: mime });
      at += size;
      return createImageBitmap(blob).then((b) => ({ x, y, w, h, b }));
    });
    const ready = await Promise.all(tiles);
    const c = this.canvas;
    if (c.width !== head.width || c.height !== head.height) {
      c.width = head.width;
      c.height = head.height;
    }
    const g = c.getContext("2d", { alpha: false });
    for (const { x, y, w, h, b } of ready) {
      g?.drawImage(b, x, y, w, h);
      b.close();
    }
    const n = this.count;
    n.frames++;
    n.bytes += data.byteLength;
    n.capture += head.capture_us;
    n.encode += head.encode_us;
    this.send({ shown: head.seq });
  }
  private send(v: object) {
    if (this.socket?.readyState === WebSocket.OPEN) this.socket.send(JSON.stringify(v));
  }
  show(p: { monitor?: number; profile?: PictureProfile; picture?: Picture }) {
    Object.assign(this.wish, p);
    this.send(p);
  }
  /** Taking over is never repeated after a lost connection. */
  manual(on: boolean) {
    this.send({ manual: on });
  }
  hand(h: Hand) {
    const last = this.hands.at(-1);
    // Only the newest place of the mouse matters.
    if (h.k === "move" && last?.k === "move") this.hands.pop();
    else if (h.k === "wheel" && last?.k === "wheel") {
      this.hands.pop();
      h = { ...h, dx: h.dx + last.dx, dy: h.dy + last.dy };
    }
    this.hands.push(h);
    if (h.k !== "move" && h.k !== "wheel") return this.flush();
    this.sending ||= requestAnimationFrame(() => this.flush());
  }
  private flush() {
    cancelAnimationFrame(this.sending);
    this.sending = 0;
    if (this.hands.length) this.send({ hands: this.hands });
    this.hands = [];
  }
  close() {
    this.stopped = true;
    clearTimeout(this.again);
    clearInterval(this.timer);
    cancelAnimationFrame(this.sending);
    this.socket?.close();
  }
}
