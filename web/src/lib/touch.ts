/** Fingers on a remote screen, turned into a mouse. It knows places in the window, and nothing about the screen behind it. */
type Point = { x: number; y: number };
export type Mouse = {
  /** A finger is a pointer itself, or moves one around like the touchpad of a laptop. */
  pad: () => boolean;
  /** The picture is larger than its room, so one finger moves it. */
  zoomed: () => boolean;
  move: (p: Point) => void;
  /** Moves the pointer by a distance in window pixels. */
  nudge: (dx: number, dy: number) => void;
  button: (button: 0 | 2, down: boolean) => void;
  wheel: (dx: number, dy: number) => void;
  pan: (dx: number, dy: number) => void;
  zoom: (factor: number, at: Point) => void;
};
const SLOP = 9;
const LONG = 450;

export class Touch {
  private fingers = new Map<number, Point>();
  private start = new Map<number, Point>();
  private mode: "" | "wait" | "one" | "drag" | "scroll" | "pinch" | "done" = "";
  private most = 0;
  private timer?: ReturnType<typeof setTimeout>;
  private tapped = 0;
  private again = false;
  private last: Point = { x: 0, y: 0 };
  private middle: Point = { x: 0, y: 0 };
  private apart = 0;
  /** Whether the left button is down for a drag. Until the finger moves, holding it still means the right button. */
  private held = false;
  constructor(private m: Mouse) {}

  private spread() {
    const [a, b] = [...this.fingers.values()] as [Point, Point];
    return { middle: { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 }, apart: Math.hypot(a.x - b.x, a.y - b.y) || 1 };
  }
  down(id: number, p: Point) {
    this.fingers.set(id, p);
    this.start.set(id, p);
    this.most = Math.max(this.most, this.fingers.size);
    clearTimeout(this.timer);
    if (this.fingers.size === 1) {
      this.mode = "wait";
      // The second tap of a double click belongs to the same place, where a finger hardly ever lands twice.
      const twice = performance.now() - this.tapped < 350 && Math.hypot(p.x - this.last.x, p.y - this.last.y) < 30;
      if (!this.m.pad() && !twice) this.m.move(p);
      this.last = p;
      // Touchpads drag with a tap and then a finger that stays. A finger on the picture itself drags after a while.
      this.again = this.m.pad() && performance.now() - this.tapped < 300;
      this.timer = setTimeout(() => {
        if (this.mode !== "wait") return;
        this.mode = "drag";
        this.held = false;
        navigator.vibrate?.(15);
      }, LONG);
    } else if (this.fingers.size === 2 && this.mode !== "drag") {
      this.mode = "wait";
      Object.assign(this, this.spread());
    } else if (this.fingers.size > 2) this.mode = "done";
  }
  move(id: number, p: Point) {
    const old = this.fingers.get(id);
    if (!old) return;
    this.fingers.set(id, p);
    const [dx, dy] = [p.x - old.x, p.y - old.y];
    if (this.fingers.size === 1) {
      const s = this.start.get(id)!;
      const far = Math.hypot(p.x - s.x, p.y - s.y) > SLOP;
      if (this.mode === "wait" && this.most === 1 && far) {
        clearTimeout(this.timer);
        this.mode = this.again ? "drag" : "one";
        this.held = false;
      }
      if (this.mode === "drag") {
        if (!this.held) {
          if (!far) return;
          this.held = true;
          this.m.button(0, true);
        }
        if (this.m.pad()) this.m.nudge(dx, dy);
        else this.m.move(p);
      } else if (this.mode === "one") {
        if (this.m.pad()) this.m.nudge(dx, dy);
        else if (this.m.zoomed()) this.m.pan(dx, dy);
        else this.m.wheel(-dx, -dy);
      }
      return;
    }
    if (this.fingers.size !== 2 || (this.mode !== "wait" && this.mode !== "scroll" && this.mode !== "pinch")) return;
    const { middle, apart } = this.spread();
    if (this.mode === "wait") {
      if (Math.abs(apart - this.apart) > SLOP * 2) this.mode = "pinch";
      else if (Math.hypot(middle.x - this.middle.x, middle.y - this.middle.y) > SLOP) this.mode = "scroll";
      else return;
    } else if (this.mode === "pinch") {
      this.m.pan(middle.x - this.middle.x, middle.y - this.middle.y);
      this.m.zoom(apart / this.apart, middle);
    } else this.m.wheel(this.middle.x - middle.x, this.middle.y - middle.y);
    this.middle = middle;
    this.apart = apart;
  }
  up(id: number, cancelled = false) {
    if (!this.fingers.delete(id)) return;
    this.start.delete(id);
    clearTimeout(this.timer);
    if (this.fingers.size) {
      // The finger that is left does not start something new.
      if (this.mode !== "wait") this.mode = this.mode === "drag" ? "drag" : "done";
      return;
    }
    if (this.mode === "drag") {
      if (this.held) this.m.button(0, false);
      else if (!cancelled) this.click(2);
    } else if (this.mode === "wait" && !cancelled && this.most < 3) {
      this.click(this.most === 2 ? 2 : 0);
      this.tapped = this.most === 1 ? performance.now() : 0;
    }
    this.mode = "";
    this.held = false;
    this.most = 0;
  }
  private click(button: 0 | 2) {
    this.m.button(button, true);
    this.m.button(button, false);
  }
  stop() {
    clearTimeout(this.timer);
  }
}
