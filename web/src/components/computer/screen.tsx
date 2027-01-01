import { ZoomIn, ZoomOut } from "lucide-react";
import { type PointerEvent, type RefObject, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import type { Hand, ScreenLink } from "@/lib/screen-link";
import { cn } from "@/lib/utils";

const MOST = 8;
const buttons = ["left", "middle", "right"] as const;
/** How much larger than fitting the picture is, and how far it is moved from its place on the page. */
type View = { z: number; x: number; y: number };
type Place = { clientX: number; clientY: number };
export type Zoom = ReturnType<typeof useZoom>;

export function useZoom(stage: RefObject<HTMLDivElement | null>, canvas: RefObject<HTMLCanvasElement | null>, shown: boolean) {
  const [view, setView] = useState<View>({ z: 1, x: 0, y: 0 });
  const now = useRef(view);
  /** Keeps the picture in its frame: never a gap on one side while something is hidden on the other. */
  const set = useCallback(
    (v: View) => {
      const [s, c] = [stage.current, canvas.current];
      if (!s || !c) return;
      const keep = (moved: number, at: number, size: number, room: number) => {
        const free = room - size * v.z;
        return (free >= 0 ? free / 2 : Math.min(0, Math.max(free, at + moved))) - at;
      };
      const next = v.z <= 1 ? { z: 1, x: 0, y: 0 } : { z: v.z, x: keep(v.x, c.offsetLeft, c.offsetWidth, s.clientWidth), y: keep(v.y, c.offsetTop, c.offsetHeight, s.clientHeight) };
      const old = now.current;
      if (next.z === old.z && next.x === old.x && next.y === old.y) return;
      now.current = next;
      setView(next);
    },
    [stage, canvas],
  );
  const zoom = useMemo(() => {
    const move = (dx: number, dy: number) => set({ ...now.current, x: now.current.x + dx, y: now.current.y + dy });
    /** What is under the given place stays there. Without one, that is the middle. */
    const by = (factor: number, place?: Place) => {
      const [s, c] = [stage.current, canvas.current];
      if (!s || !c) return;
      const v = now.current;
      const r = s.getBoundingClientRect();
      const px = (place ? place.clientX - r.left : r.width / 2) - c.offsetLeft;
      const py = (place ? place.clientY - r.top : r.height / 2) - c.offsetTop;
      const z = Math.min(MOST, Math.max(1, v.z * factor));
      set({ z, x: px - ((px - v.x) * z) / v.z, y: py - ((py - v.y) * z) / v.z });
    };
    return { now, move, by, fit: () => set({ z: 1, x: 0, y: 0 }) };
  }, [set, stage, canvas]);
  useEffect(() => {
    // Full screen, a turned phone or another monitor.
    if (!shown || !stage.current || !canvas.current) return;
    const size = new ResizeObserver(() => set({ ...now.current }));
    size.observe(stage.current);
    size.observe(canvas.current);
    return () => size.disconnect();
  }, [shown, set, stage, canvas]);
  return { ...zoom, view };
}

export function ZoomButtons({ zoom, className }: { zoom: Zoom; className?: string }) {
  const { t } = useI18n();
  const z = zoom.view.z;
  return (
    <div role="group" aria-label={t("Zoom")} className={cn("flex items-center", className)}>
      <Button size="icon-sm" variant="ghost" disabled={z <= 1} aria-label={t("Zoom out")} title={t("Zoom out")} onClick={() => zoom.by(1 / 1.5)}>
        <ZoomOut />
      </Button>
      <Button size="sm" variant="ghost" className="min-w-14 px-1 tabular-nums" aria-label={t("Show the whole screen")} title={t("Show the whole screen")} onClick={zoom.fit}>
        <span dir="ltr">{Math.round(z * 100)}%</span>
      </Button>
      <Button size="icon-sm" variant="ghost" disabled={z >= MOST} aria-label={t("Zoom in")} title={t("Zoom in")} onClick={() => zoom.by(1.5)}>
        <ZoomIn />
      </Button>
    </div>
  );
}

/** One finger of a hand that controls: not decided yet, pressing, or part of a movement with two fingers. */
type Touch = { mode: "waits" | "presses" | "zooms"; start: Place; timer?: ReturnType<typeof setTimeout> };

export function Screen({ canvas, zoom, manual, link, label }: { canvas: RefObject<HTMLCanvasElement | null>; zoom: Zoom; manual: boolean; link: RefObject<ScreenLink | null>; label: string }) {
  const held = useRef(new Set<string>());
  const fingers = useRef(new Map<number, Place>());
  const touch = useRef<Touch | null>(null);
  const edge = useRef<{ at: Place; timer: number } | null>(null);
  const { z, x, y } = zoom.view;
  const hand = (h: Hand) => link.current?.hand(h);
  const release = () => {
    held.current.forEach((code) => hand({ k: "key", code, down: false }));
    held.current.clear();
  };
  const place = (e: Place) => {
    const r = canvas.current!.getBoundingClientRect();
    const part = (v: number) => Math.min(1, Math.max(0, v));
    return { x: part((e.clientX - r.left) / r.width), y: part((e.clientY - r.top) / r.height) };
  };
  const press = (at: Place, down: boolean) => hand({ k: "button", ...place(at), button: "left", down });

  /** A mouse that controls cannot drag the picture, so the picture moves when the mouse is at its edge. */
  const stopEdge = () => {
    if (edge.current) cancelAnimationFrame(edge.current.timer);
    edge.current = null;
  };
  const atEdge = (at: Place) => {
    const r = canvas.current!.parentElement!.getBoundingClientRect();
    const push = (v: number, from: number, to: number) => {
      const zone = Math.min(32, (to - from) / 6);
      return v < from + zone ? Math.min(1, (from + zone - v) / zone) : v > to - zone ? -Math.min(1, (v - to + zone) / zone) : 0;
    };
    const [dx, dy] = [push(at.clientX, r.left, r.right), push(at.clientY, r.top, r.bottom)];
    if (zoom.now.current.z <= 1 || (!dx && !dy)) return stopEdge();
    if (edge.current) {
      edge.current.at = at;
      return;
    }
    const step = () => {
      const e = edge.current;
      if (!e) return;
      const before = zoom.now.current;
      const [dx, dy] = [push(e.at.clientX, r.left, r.right), push(e.at.clientY, r.top, r.bottom)];
      zoom.move(dx * 12, dy * 12);
      if (zoom.now.current === before) return stopEdge();
      hand({ k: "move", ...place(e.at) });
      e.timer = requestAnimationFrame(step);
    };
    edge.current = { at, timer: requestAnimationFrame(step) };
  };
  useEffect(() => stopEdge, [manual]);

  const down = (e: PointerEvent<HTMLCanvasElement>) => {
    const at = { clientX: e.clientX, clientY: e.clientY };
    if (e.pointerType !== "touch" && manual) {
      const which = buttons[e.button];
      if (!which) return;
      e.preventDefault();
      canvas.current!.focus();
      canvas.current!.setPointerCapture(e.pointerId);
      return hand({ k: "button", ...place(e), button: which, down: true });
    }
    if (e.button) return;
    canvas.current!.setPointerCapture(e.pointerId);
    fingers.current.set(e.pointerId, at);
    if (!manual) return;
    e.preventDefault();
    canvas.current!.focus({ preventScroll: true });
    const t = touch.current;
    if (fingers.current.size === 1) {
      // A second finger may follow, and then this was no click.
      const mine: Touch = { mode: "waits", start: at };
      mine.timer = setTimeout(() => {
        if (touch.current !== mine || mine.mode !== "waits") return;
        mine.mode = "presses";
        press(mine.start, true);
      }, 350);
      touch.current = mine;
    } else if (t) {
      clearTimeout(t.timer);
      if (t.mode === "presses") press(t.start, false);
      t.mode = "zooms";
    }
  };
  const move = (e: PointerEvent<HTMLCanvasElement>) => {
    const all = fingers.current;
    const old = all.get(e.pointerId);
    if (!old) {
      if (!manual || e.pointerType === "touch") return;
      hand({ k: "move", ...place(e) });
      return atEdge({ clientX: e.clientX, clientY: e.clientY });
    }
    const at = { clientX: e.clientX, clientY: e.clientY };
    if (all.size === 1) {
      const t = touch.current;
      if (manual && t) {
        if (t.mode === "waits" && Math.hypot(at.clientX - t.start.clientX, at.clientY - t.start.clientY) > 8) {
          clearTimeout(t.timer);
          t.mode = "presses";
          press(t.start, true);
        }
        if (t.mode === "presses") {
          t.start = at;
          hand({ k: "move", ...place(at) });
        }
      } else if (!manual) zoom.move(at.clientX - old.clientX, at.clientY - old.clientY);
    } else if (all.size === 2) {
      const other = [...all].find(([id]) => id !== e.pointerId)![1];
      const far = (p: Place) => Math.max(20, Math.hypot(p.clientX - other.clientX, p.clientY - other.clientY));
      zoom.move((at.clientX - old.clientX) / 2, (at.clientY - old.clientY) / 2);
      zoom.by(far(at) / far(old), { clientX: (at.clientX + other.clientX) / 2, clientY: (at.clientY + other.clientY) / 2 });
    }
    all.set(e.pointerId, at);
  };
  const up = (e: PointerEvent<HTMLCanvasElement>, lost = false) => {
    if (fingers.current.delete(e.pointerId)) {
      const t = touch.current;
      if (fingers.current.size || !t) return;
      clearTimeout(t.timer);
      touch.current = null;
      if (t.mode === "waits" && !lost) press(t.start, true);
      if (t.mode === "presses" || (t.mode === "waits" && !lost)) press(t.start, false);
      return;
    }
    const which = buttons[e.button];
    if (!manual || e.pointerType === "touch" || !which) return;
    e.preventDefault();
    hand({ k: "button", ...place(e), button: which, down: false });
  };

  const wheel = useRef<(e: WheelEvent) => void>(undefined);
  useEffect(() => {
    wheel.current = (e) => {
      // Browsers count in pixels, lines or pages; Windows counts notches.
      const unit = e.deltaMode === 1 ? 3 : e.deltaMode === 2 ? 1 : 100;
      if (manual) {
        e.preventDefault();
        hand({ k: "wheel", ...place(e), dx: e.deltaX / unit, dy: e.deltaY / unit });
      } else if (e.ctrlKey || e.metaKey) {
        // Two fingers on a touchpad arrive like this too, in many small steps.
        e.preventDefault();
        zoom.by(Math.exp(-Math.max(-0.25, Math.min(0.25, e.deltaY / unit))), e);
      }
    };
  });
  useEffect(() => {
    // React listens passively, and then the page would scroll or zoom too.
    const c = canvas.current;
    const turn = (e: WheelEvent) => wheel.current?.(e);
    const two = (e: TouchEvent) => e.touches.length > 1 && e.cancelable && e.preventDefault();
    c?.addEventListener("wheel", turn, { passive: false });
    c?.addEventListener("touchstart", two, { passive: false });
    c?.addEventListener("touchmove", two, { passive: false });
    return () => {
      c?.removeEventListener("wheel", turn);
      c?.removeEventListener("touchstart", two);
      c?.removeEventListener("touchmove", two);
    };
  }, [canvas]);
  return (
    <canvas
      ref={canvas}
      role="img"
      aria-label={label}
      tabIndex={manual ? 0 : -1}
      width={1280}
      height={720}
      style={z > 1 ? { transform: `translate(${x}px, ${y}px) scale(${z})` } : undefined}
      className={cn(
        "block h-auto max-h-[calc(100dvh-12rem)] max-w-full origin-top-left outline-none in-[:fullscreen]:max-h-dvh",
        manual ? "cursor-crosshair touch-none" : z > 1 ? "cursor-grab touch-none active:cursor-grabbing" : "touch-pan-y",
      )}
      onPointerDown={down}
      onPointerMove={move}
      onPointerUp={(e) => up(e)}
      onPointerCancel={(e) => up(e, true)}
      onPointerLeave={stopEdge}
      onContextMenu={(e) => manual && e.preventDefault()}
      onKeyDown={(e) => {
        if (!manual || !e.code) return;
        e.preventDefault();
        held.current.add(e.code);
        hand({ k: "key", code: e.code, down: true });
      }}
      onKeyUp={(e) => {
        if (!manual || !e.code) return;
        e.preventDefault();
        held.current.delete(e.code);
        hand({ k: "key", code: e.code, down: false });
      }}
      onBlur={release}
    />
  );
}
