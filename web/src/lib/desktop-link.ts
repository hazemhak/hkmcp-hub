import { csrfToken } from "./api";

/** What goes to the computer. Places are in its own pixels. */
export type Hand =
  | { k: "move"; x: number; y: number }
  | { k: "button"; x: number; y: number; button: number; down: boolean }
  | { k: "wheel"; x: number; y: number; dx: number; dy: number }
  | { k: "key"; code: string; down: boolean }
  | { k: "text"; text: string }
  | { k: "locks"; caps: boolean; num: boolean; scroll: boolean }
  | { k: "release" }
  | { k: "clip"; text: string }
  | { k: "size"; width: number; height: number; scale: number };
export type Size = { width: number; height: number; scale: number };
export type Pointer = { width: number; height: number; x: number; y: number; image: HTMLCanvasElement };
export type Over = { code: string; message: string };
type Handlers = {
  state: (s: "connecting" | "signing_in" | "open") => void;
  /** The connection is over. Nothing is given when it was simply lost. */
  over: (o: Over | null) => void;
  size: (width: number, height: number) => void;
  pointer: (p: Pointer | "default" | "none") => void;
  at: (x: number, y: number) => void;
  clip: (text: string) => void;
};
const PICTURE = 1;
const RATE = 44_100;

/** A Remote Desktop connection of the hub: its picture goes on a canvas, its sound to the speakers, and hands go back. */
export class DesktopLink {
  private socket: WebSocket;
  private stopped = false;
  private opened = false;
  private drawn = Promise.resolve();
  private hands: Hand[] = [];
  private frame = 0;
  private audio?: AudioContext;
  private until = 0;

  constructor(
    id: string,
    private canvas: HTMLCanvasElement,
    first: Size & { password?: string; sound: boolean },
    private on: Handlers,
  ) {
    const u = new URL(`/api/v1/native/targets/${id}/desktop/socket`, location.href);
    u.protocol = u.protocol === "https:" ? "wss:" : "ws:";
    const s = new WebSocket(u);
    this.socket = s;
    s.binaryType = "arraybuffer";
    on.state("connecting");
    if (first.sound) this.audio = new AudioContext({ sampleRate: RATE, latencyHint: "interactive" });
    s.onopen = () => s.send(JSON.stringify({ csrf: csrfToken(), ...first }));
    s.onmessage = (m) => {
      if (typeof m.data === "string") return this.told(JSON.parse(m.data) as Record<string, unknown>);
      const v = new DataView(m.data as ArrayBuffer);
      if (v.getUint8(0) !== PICTURE) return this.play(v);
      // Pictures build on each other, so they are drawn one after the other.
      this.drawn = this.drawn.then(() => this.draw(v)).catch(() => s.close());
    };
    s.onclose = () => this.end(null);
  }
  private end(o: Over | null) {
    if (this.stopped) return;
    this.close();
    this.on.over(o);
  }
  private told(v: Record<string, unknown>) {
    if (v.state === "open" || v.state === "signing_in") {
      this.opened = v.state === "open";
      this.on.state(v.state);
    } else if (v.over) this.end(v.over as Over);
    else if (typeof v.clip === "string") this.on.clip(v.clip);
    else if (v.at) this.on.at(...(v.at as [number, number]));
    else if (typeof v.pointer === "string") this.on.pointer(v.pointer as "default" | "none");
    else if (v.pointer) {
      const p = v.pointer as { width: number; height: number; x: number; y: number; rgba: string };
      if (!p.width || !p.height) return this.on.pointer("none");
      const image = document.createElement("canvas");
      image.width = p.width;
      image.height = p.height;
      image.getContext("2d")!.putImageData(new ImageData(Uint8ClampedArray.from(atob(p.rgba), (c) => c.charCodeAt(0)), p.width, p.height), 0, 0);
      this.on.pointer({ width: p.width, height: p.height, x: p.x, y: p.y, image });
    }
  }
  /** One picture: its number, the size of the screen, and the parts that changed. */
  private async draw(v: DataView) {
    if (this.stopped) return;
    const [seq, width, height, count] = [v.getUint32(1, true), v.getUint16(5, true), v.getUint16(7, true), v.getUint16(9, true)];
    const parts: Promise<{ x: number; y: number; b: ImageBitmap }>[] = [];
    for (let n = 0, at = 11; n < count; n++) {
      const [x, y, format, length] = [v.getUint16(at, true), v.getUint16(at + 2, true), v.getUint8(at + 8), v.getUint32(at + 9, true)];
      at += 13;
      const blob = new Blob([new Uint8Array(v.buffer as ArrayBuffer, at, length)], { type: format ? "image/jpeg" : "image/webp" });
      at += length;
      parts.push(createImageBitmap(blob).then((b) => ({ x, y, b })));
    }
    const ready = await Promise.all(parts);
    if (this.stopped) return ready.forEach(({ b }) => b.close());
    const c = this.canvas;
    if (c.width !== width || c.height !== height) {
      c.width = width;
      c.height = height;
      this.on.size(width, height);
    }
    const g = c.getContext("2d", { alpha: false })!;
    for (const { x, y, b } of ready) {
      g.drawImage(b, x, y);
      b.close();
    }
    this.send([{ k: "shown", seq }]);
  }
  private play(v: DataView) {
    const a = this.audio;
    const count = (v.byteLength - 1) >> 2;
    if (!a || a.state !== "running" || !count) return;
    const sound = a.createBuffer(2, count, RATE);
    for (let c = 0; c < 2; c++) {
      const to = sound.getChannelData(c);
      for (let i = 0; i < count; i++) to[i] = v.getInt16(1 + i * 4 + c * 2, true) / 32768;
    }
    // A short store evens out the network. When it grows too long, the sound would lag behind the picture.
    if (this.until < a.currentTime) this.until = a.currentTime + 0.06;
    if (this.until > a.currentTime + 0.6) return;
    const s = a.createBufferSource();
    s.buffer = sound;
    s.connect(a.destination);
    s.start(this.until);
    this.until += sound.duration;
  }
  /** Browsers only play sound after somebody touched the page. */
  wake() {
    if (this.audio?.state === "suspended") void this.audio.resume();
  }
  private send(v: object[]) {
    if (this.socket.readyState === WebSocket.OPEN) this.socket.send(JSON.stringify(v));
  }
  hand(...all: Hand[]) {
    if (!this.opened) return;
    for (let h of all) {
      const last = this.hands.at(-1);
      // Only the newest place of the mouse matters.
      if (h.k === "move" && last?.k === "move") this.hands.pop();
      else if (h.k === "wheel" && last?.k === "wheel") {
        this.hands.pop();
        h = { ...h, dx: h.dx + last.dx, dy: h.dy + last.dy };
      }
      this.hands.push(h);
    }
    if (all.some((h) => h.k !== "move" && h.k !== "wheel")) return this.flush();
    this.frame ||= requestAnimationFrame(() => this.flush());
  }
  private flush() {
    cancelAnimationFrame(this.frame);
    this.frame = 0;
    if (this.hands.length) this.send(this.hands);
    this.hands = [];
  }
  close() {
    this.stopped = true;
    cancelAnimationFrame(this.frame);
    void this.audio?.close();
    this.audio = undefined;
    this.socket.close();
  }
}
