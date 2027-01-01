import { ClipboardList, Monitor, Pointer as Finger, Power, RotateCcw, Search, Settings2, Unplug, Volume2, VolumeX } from "lucide-react";
import { type PointerEvent, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { CopyButton, Field, Notice, PasswordInput, Row, useConfirm } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardHeader } from "@/components/ui/card";
import { Select, Switch } from "@/components/ui/controls";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import { Input, Textarea } from "@/components/ui/input";
import { api, errorText, useAction, useApi } from "@/lib/api";
import { DesktopLink, type Hand, type Over, type Pointer, type Size } from "@/lib/desktop-link";
import { mark, useI18n } from "@/lib/i18n";
import type { Key } from "@/lib/keys";
import type { Target } from "@/lib/native";
import { Touch } from "@/lib/touch";
import { cn } from "@/lib/utils";
import { FrameButton, type FrameState, ScreenFrame } from "./ScreenFrame";
import { FromServer } from "./shared";

type Setup = { enabled: boolean; port: number; username: string; has_password: boolean };
type There = { edition: string; supported: boolean; on: boolean; listens: boolean; port: number };

/** The Windows desktop of one computer, over Remote Desktop inside the SSH connection. */
export function RemoteDesktop({ target: x }: { target: Target }) {
  const { t } = useI18n();
  const q = useApi<Setup>(`/native/targets/${x.id}/desktop`);
  const [open, setOpen] = useState(false);
  const [edit, setEdit] = useState(false);
  return (
    <FromServer query={q}>
      {(s) => (
        <>
          {s.enabled && open ? (
            <Desktop target={x} setup={s} onLeave={() => setOpen(false)} onSettings={() => setEdit(true)} />
          ) : (
            <Card>
              <CardHeader
                title={t("Remote Desktop")}
                hint={t("See the Windows desktop of this computer here and use it with mouse, keyboard or touch. It runs inside the SSH connection, so the port of Remote Desktop can stay closed in the firewall.")}
                className="pb-4"
              />
              <div className="space-y-4 px-4 pb-4">
                <Notice>
                  <p>{t("While you are connected, the computer's own screen shows the sign-in page. Programs keep running when you disconnect.")}</p>
                  <p>{t("Windows Home cannot be reached this way. Only administrators of the hub can use this, each connection is recorded, and AI apps cannot use it.")}</p>
                </Notice>
                <div className="flex flex-wrap gap-2">
                  {s.enabled && (
                    <Button onClick={() => setOpen(true)}>
                      <Monitor /> {t("Open the desktop")}
                    </Button>
                  )}
                  <Button variant={s.enabled ? "outline" : "default"} onClick={() => setEdit(true)}>
                    <Settings2 /> {s.enabled ? t("Settings") : t("Set up Remote Desktop")}
                  </Button>
                </div>
              </div>
            </Card>
          )}
          {edit && <SetupDialog target={x} setup={s} onClose={() => setEdit(false)} />}
        </>
      )}
    </FromServer>
  );
}

function SetupDialog({ target: x, setup: s, onClose }: { target: Target; setup: Setup; onClose: () => void }) {
  const { t } = useI18n();
  const { run, busy } = useAction();
  const confirm = useConfirm();
  const [f, setF] = useState({ enabled: s.enabled, own: !!s.username || x.auth === "key", username: s.username, password: "", port: String(s.port) });
  const set = (v: Partial<typeof f>) => setF({ ...f, ...v });
  const [there, setThere] = useState<There | null>(null);
  const [trouble, setTrouble] = useState("");
  const [looking, setLooking] = useState(false);
  const look = async (turn_on: boolean) => {
    if (turn_on && !(await confirm({ title: t("Turn on Remote Desktop at {name}?", { name: x.name }), text: t("This changes a setting of Windows on that computer. Its firewall stays as it is, so only the hub can use it unless the firewall already allows others."), action: t("Turn on") }))) return;
    setLooking(true);
    setTrouble("");
    try {
      const v = await api<There>("POST", `/native/targets/${x.id}/desktop/state`, { turn_on });
      setThere(v);
      setF((f) => ({ ...f, port: String(v.port) }));
    } catch (e) {
      setTrouble(errorText(e));
    } finally {
      setLooking(false);
    }
  };
  const kept = s.has_password && f.username.trim() === s.username;
  const save = async () => {
    const body = { enabled: f.enabled, port: Number(f.port), username: f.own ? f.username.trim() : "", ...(f.own && f.password && { password: f.password }) };
    if (await run(() => api("PUT", `/native/targets/${x.id}/desktop`, body), t("Saved"))) onClose();
  };
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent
        title={t("Remote Desktop of {name}", { name: x.name })}
        footer={
          <>
            <Button variant="outline" onClick={onClose}>
              {t("Cancel")}
            </Button>
            <Button busy={busy} disabled={f.own && !f.username.trim() && !!f.password} onClick={save}>
              {t("Save")}
            </Button>
          </>
        }
      >
        <div className="space-y-4">
          <Row label={t("Allow Remote Desktop in the hub")} hint={t("Whoever gets into the hub as an administrator can then use this computer as if sitting in front of it.")}>
            {(id) => <Switch id={id} checked={f.enabled} onCheckedChange={(enabled) => set({ enabled })} />}
          </Row>
          <div className="space-y-3 rounded-lg border p-3">
            <p className="text-[13px] text-muted-foreground">{t("Remote Desktop also has to be on at the computer itself. The hub can look, and turn it on there.")}</p>
            {there && (
              <Notice tone={there.supported && there.on && there.listens ? "info" : "warning"}>
                {!there.supported ? t("This computer runs Windows Home, which cannot be reached with Remote Desktop.") : there.on && there.listens ? t("Remote Desktop is on at this computer, on port {port}.", { port: there.port }) : there.on ? t("Remote Desktop is on at this computer, but it does not answer yet. Restart the computer if this stays so.") : t("Remote Desktop is off at this computer.")}
              </Notice>
            )}
            {trouble && (
              <Notice tone="bad">
                <span dir="auto">{trouble}</span>
              </Notice>
            )}
            <div className="flex flex-wrap gap-2">
              <Button size="sm" variant="outline" busy={looking} onClick={() => void look(false)}>
                {!looking && <Search />} {t("Check the computer")}
              </Button>
              {there?.supported && !there.on && (
                <Button size="sm" disabled={looking} onClick={() => void look(true)}>
                  <Power /> {t("Turn on there")}
                </Button>
              )}
            </div>
          </div>
          <Field label={t("Windows account")}>
            {(id) => (
              <Select
                id={id}
                value={f.own ? "own" : "ssh"}
                onChange={(v) => set({ own: v === "own" })}
                options={[
                  { value: "ssh", label: t("The account of the SSH connection") },
                  { value: "own", label: t("Another account") },
                ]}
              />
            )}
          </Field>
          {f.own ? (
            <>
              <Field label={t("User name")} hint={t("For a Microsoft account, its e-mail address.")}>
                {(id) => <Input id={id} className="ltr" autoComplete="off" value={f.username} onChange={(e) => set({ username: e.target.value })} />}
              </Field>
              <Field label={t("Password")} hint={kept ? t("A password is stored. Leave this empty to keep it.") : t("Stored encrypted in the hub. Leave it empty to be asked each time. A PIN does not work.")}>
                {(id) => <PasswordInput id={id} autoComplete="new-password" value={f.password} onChange={(e) => set({ password: e.target.value })} />}
              </Field>
            </>
          ) : (
            x.auth === "key" && <Notice>{t("The SSH connection uses a key, so you are asked for the Windows password each time.")}</Notice>
          )}
          <Field label={t("Port")}>{(id) => <Input id={id} type="number" min={1} max={65535} className="ltr" value={f.port} onChange={(e) => set({ port: e.target.value })} />}</Field>
        </div>
      </DialogContent>
    </Dialog>
  );
}

const sizes: [string, string][] = [["auto", mark("Fits this window")], ["1280x720", "1280 × 720"], ["1600x900", "1600 × 900"], ["1920x1080", "1920 × 1080"], ["2560x1440", "2560 × 1440"]];
/** The size to ask Windows for. A phone gets a desktop with more room than its own, because Windows needs it, and zooms. */
function wanted(size: string, room: { w: number; h: number }): Size {
  if (size !== "auto") {
    const [width, height] = size.split("x").map(Number) as [number, number];
    return { width, height, scale: 100 };
  }
  const more = Math.max(1, 720 / room.w, 600 / room.h);
  const dense = Math.min(Math.max(1, devicePixelRatio / more), 3840 / (room.w * more), 2400 / (room.h * more));
  return { width: Math.round(room.w * more * dense), height: Math.round(room.h * more * dense), scale: Math.round(Math.max(1, dense) * 100) };
}
/** These do not pass by themselves. */
const final = ["password_needed", "auth_failed", "not_allowed", "unsupported", "taken", "signed_out", "idle", "disabled", "busy", "rdp_off", "changed", "no_forwarding"];
const coarse = () => matchMedia("(pointer: coarse)").matches;
type View = { scale: number; x: number; y: number };

function Desktop({ target: x, setup, onLeave, onSettings }: { target: Target; setup: Setup; onLeave: () => void; onSettings: () => void }) {
  const { t } = useI18n();
  const canvas = useRef<HTMLCanvasElement>(null);
  const mark = useRef<HTMLCanvasElement>(null);
  const link = useRef<DesktopLink | null>(null);
  const [state, setState] = useState<"connecting" | "signing_in" | "open" | "closed">("connecting");
  const [over, setOver] = useState<Over | null>(null);
  const [round, setRound] = useState(0);
  const [password, setPassword] = useState("");
  const [sound, setSound] = useState(() => localStorage.getItem("desktop-sound") === "on");
  const [size, setSize] = useState(() => localStorage.getItem("desktop-size") ?? "auto");
  const [pad, setPad] = useState(() => localStorage.getItem("desktop-pad") === "on");
  const [theirs, setTheirs] = useState("");
  const [board, setBoard] = useState(false);
  const [room, setRoom] = useState<{ w: number; h: number } | null>(null);
  const tries = useRef(0);
  const use = useRef("");

  // Everything that the picture and the fingers need at once, without drawing the page again.
  const s = useRef({ room: { w: 1, h: 1 }, view: { scale: 1, x: 0, y: 0 } as View, fitted: true, w: 0, h: 0, at: { x: 0, y: 0 }, pointer: "default" as Pointer | "default" | "none", pad, touched: false, buttons: new Set<number>() });
  useEffect(() => {
    s.current.pad = pad;
  }, [pad]);
  const paint = useCallback(() => {
    const { view: v, w, h, at, pointer, touched } = s.current;
    const [c, m] = [canvas.current, mark.current];
    if (!c || !m || !w) return;
    c.style.width = `${w * v.scale}px`;
    c.style.height = `${h * v.scale}px`;
    c.style.transform = `translate(${v.x}px, ${v.y}px)`;
    // Fingers hide the pointer and have none of their own, so it is drawn for them.
    const own = touched && pointer !== "none";
    m.style.display = own ? "" : "none";
    if (!own) return;
    const real = typeof pointer === "object" ? pointer : arrow();
    const k = typeof pointer === "object" ? Math.max(v.scale, 16 / Math.max(real.width, real.height)) : 1;
    if (m.dataset.of !== key(real)) {
      m.width = real.width;
      m.height = real.height;
      m.getContext("2d")!.drawImage(real.image, 0, 0);
      m.dataset.of = key(real);
    }
    m.style.width = `${real.width * k}px`;
    m.style.transform = `translate(${v.x + at.x * v.scale - real.x * k}px, ${v.y + at.y * v.scale - real.y * k}px)`;
  }, []);
  const cursor = useCallback(() => {
    const { pointer: p, view } = s.current;
    if (!canvas.current) return;
    if (typeof p === "string") canvas.current.style.cursor = p;
    else {
      // Browsers take pointers of up to 128 pixels, and the picture may be shown smaller than it is.
      const k = Math.min(view.scale, 128 / Math.max(p.width, p.height));
      const c = document.createElement("canvas");
      c.width = Math.max(1, Math.round(p.width * k));
      c.height = Math.max(1, Math.round(p.height * k));
      c.getContext("2d")!.drawImage(p.image, 0, 0, c.width, c.height);
      canvas.current.style.cursor = `url(${c.toDataURL()}) ${Math.floor(Math.min(p.x * k, c.width - 1))} ${Math.floor(Math.min(p.y * k, c.height - 1))}, default`;
    }
    paint();
  }, [paint]);
  const settle = useCallback(
    (v: View) => {
      const { room: r, w, h } = s.current;
      const fit = Math.min(r.w / w, r.h / h);
      const scale = Math.min(Math.max(v.scale, fit), Math.max(fit, 4));
      const side = (at: number, room: number, size: number) => (size <= room ? (room - size) / 2 : Math.min(0, Math.max(room - size, at)));
      s.current.fitted = scale <= fit * 1.001;
      s.current.view = { scale, x: side(v.x, r.w, w * scale), y: side(v.y, r.h, h * scale) };
      cursor();
    },
    [cursor],
  );
  /** Moves the picture so far that the pointer can be seen. */
  const follow = useCallback(() => {
    const { view: v, at, room: r } = s.current;
    const edge = 24;
    const [px, py] = [v.x + at.x * v.scale, v.y + at.y * v.scale];
    const by = (p: number, room: number) => (p < edge ? edge - p : p > room - edge ? room - edge - p : 0);
    settle({ ...v, x: v.x + by(px, r.w), y: v.y + by(py, r.h) });
  }, [settle]);

  const ready = !!room;
  const asked = useRef("");
  useEffect(() => {
    if (!ready || !canvas.current) return;
    const first = wanted(localStorage.getItem("desktop-size") ?? "auto", s.current.room);
    asked.current = JSON.stringify(first);
    let gone = false;
    let retry: ReturnType<typeof setTimeout> | undefined;
    const start = () => {
      const l = new DesktopLink(x.id, canvas.current!, { ...first, sound, ...(use.current && { password: use.current }) }, {
        state: (v) => {
          if (gone) return;
          setState(v);
          setOver(null);
          if (v !== "open") return;
          tries.current = 0;
          if (!coarse()) canvas.current?.focus({ preventScroll: true });
        },
        over: (o) => {
          if (gone) return;
          setOver(o);
          setState("closed");
          if (o && ["password_needed", "auth_failed"].includes(o.code)) use.current = "";
          // A phone cuts the connection while another app is in front, and Wi-Fi comes and goes.
          if (o && final.includes(o.code)) return;
          const again = () => {
            if (document.visibilityState !== "visible") return void document.addEventListener("visibilitychange", again, { once: true });
            if (!gone) setRound((n) => n + 1);
          };
          if (++tries.current <= 5) retry = setTimeout(again, Math.min(1000 * 2 ** tries.current, 15_000));
        },
        size: (w, h) => {
          s.current.w = w;
          s.current.h = h;
          settle({ scale: 0, x: 0, y: 0 });
        },
        pointer: (p) => {
          s.current.pointer = p;
          cursor();
        },
        at: (px, py) => {
          s.current.at = { x: px, y: py };
          paint();
        },
        clip: (text) => {
          setTheirs(text);
          // Works on https, while this page is in front. Otherwise the button for the clipboard has the text.
          void navigator.clipboard?.writeText(text).catch(() => undefined);
        },
      });
      link.current = l;
    };
    start();
    return () => {
      gone = true;
      clearTimeout(retry);
      link.current?.close();
      link.current = null;
    };
  }, [x.id, ready, round, sound, settle, cursor, paint]);

  // The desktop takes the size of the window once that stays as it is.
  const [rw, rh] = [room?.w, room?.h];
  useEffect(() => {
    if (!rw || !rh || state !== "open") return;
    const next = wanted(size, { w: rw, h: rh });
    if (JSON.stringify(next) === asked.current) return;
    const wait = setTimeout(() => {
      asked.current = JSON.stringify(next);
      link.current?.hand({ k: "size", ...next });
    }, 400);
    return () => clearTimeout(wait);
  }, [rw, rh, size, state]);
  const onRoom = useCallback(
    (w: number, h: number) => {
      if (!w || !h) return;
      const old = s.current.room;
      s.current.room = { w, h };
      // The keyboard of a phone only covers a part. The desktop keeps its size, and what was touched last stays in sight.
      const covered = coarse() && w === old.w && h < old.h && old.h > 1;
      if (!covered) setRoom((r) => (r?.w === w && r.h === h ? r : { w, h }));
      if (!s.current.w) return;
      if (covered) {
        const fit = Math.min(w / s.current.w, h / s.current.h);
        if (s.current.view.scale > fit) s.current.fitted = false;
        follow();
      } else settle(s.current.fitted ? { scale: 0, x: 0, y: 0 } : s.current.view);
    },
    [settle, follow],
  );

  const hand = useCallback((...h: Hand[]) => link.current?.hand(...h), []);
  const place = (p: { x: number; y: number }) => {
    const { view: v, w, h } = s.current;
    const r = canvas.current!.parentElement!.getBoundingClientRect();
    const part = (at: number, most: number) => Math.min(most - 1, Math.max(0, Math.floor(at / v.scale)));
    return { x: part(p.x - r.left - v.x, w), y: part(p.y - r.top - v.y, h) };
  };
  const go = (at: { x: number; y: number }) => {
    s.current.at = at;
    hand({ k: "move", ...at });
    paint();
  };
  const fingers = useRef<Touch | null>(null);
  useLayoutEffect(() => {
    const part = (v: number, most: number) => Math.min(most - 1, Math.max(0, v));
    const exact = { x: 0, y: 0 };
    const now = () => ({ x: Math.round(s.current.at.x), y: Math.round(s.current.at.y) });
    fingers.current ??= new Touch({
      pad: () => s.current.pad,
      zoomed: () => !s.current.fitted,
      move: (p) => go(place(p)),
      nudge: (dx, dy) => {
        const { at, view, w, h } = s.current;
        if (Math.round(exact.x) !== at.x || Math.round(exact.y) !== at.y) Object.assign(exact, at);
        // Fast fingers go further, as on a laptop.
        const fast = 1 + Math.min(1.5, Math.hypot(dx, dy) / 12);
        exact.x = part(exact.x + (dx * fast) / view.scale, w);
        exact.y = part(exact.y + (dy * fast) / view.scale, h);
        go({ x: Math.round(exact.x), y: Math.round(exact.y) });
        follow();
      },
      button: (button, down) => hand({ k: "button", ...now(), button, down }),
      wheel: (dx, dy) => hand({ k: "wheel", ...now(), dx: dx / 40, dy: dy / 40 }),
      pan: (dx, dy) => settle({ ...s.current.view, x: s.current.view.x + dx, y: s.current.view.y + dy }),
      zoom: (factor, p) => {
        const { view: v, room: r, w, h } = s.current;
        const box = canvas.current!.parentElement!.getBoundingClientRect();
        const fit = Math.min(r.w / w, r.h / h);
        const k = Math.min(Math.max(v.scale * factor, fit), Math.max(4, fit)) / v.scale;
        const [px, py] = [p.x - box.left, p.y - box.top];
        settle({ scale: v.scale * k, x: px - (px - v.x) * k, y: py - (py - v.y) * k });
      },
    });
    return () => fingers.current?.stop();
  });
  const point = (e: PointerEvent<HTMLCanvasElement>, what: "down" | "move" | "up" | "cancel") => {
    link.current?.wake();
    if (state !== "open") return;
    const p = { x: e.clientX, y: e.clientY };
    const touch = e.pointerType === "touch";
    if (s.current.touched !== touch) {
      s.current.touched = touch;
      paint();
    }
    if (what === "down") canvas.current!.setPointerCapture(e.pointerId);
    if (touch) {
      const f = fingers.current!;
      if (what === "down") f.down(e.pointerId, p);
      else if (what === "move") f.move(e.pointerId, p);
      else f.up(e.pointerId, what === "cancel");
      return;
    }
    const at = place(p);
    s.current.at = at;
    const down = s.current.buttons;
    if (what === "move") hand({ k: "move", ...at });
    // Further buttons of a mouse come as a move of the first, so what is pressed is compared.
    for (const [button, bit] of [[0, 1], [2, 2], [1, 4], [3, 8], [4, 16]] as const) {
      const on = what !== "cancel" && (e.buttons & bit) !== 0;
      if (on === down.has(button)) continue;
      if (on) down.add(button);
      else down.delete(button);
      hand({ k: "button", ...at, button, down: on });
    }
  };
  useEffect(() => {
    const c = canvas.current!;
    // React listens to the wheel without the right to keep the page from scrolling.
    const wheel = (e: WheelEvent) => {
      e.preventDefault();
      const part = e.deltaMode === 1 ? 3 : e.deltaMode === 2 ? 1 : 100;
      hand({ k: "wheel", ...s.current.at, dx: e.deltaX / part, dy: e.deltaY / part });
    };
    c.addEventListener("wheel", wheel, { passive: false });
    return () => c.removeEventListener("wheel", wheel);
  }, [hand]);

  const ctrl = useRef(false);
  const onKey = (k: Key, down: boolean) => {
    if (k.code.startsWith("Control")) ctrl.current = down;
    if (k.code) hand({ k: "key", code: k.code, down });
    else if (down && k.sym) hand({ k: "text", text: String.fromCodePoint(k.sym >= 0x1000000 ? k.sym - 0x1000000 : k.sym) });
  };
  const sent = useRef("");
  /** Gives Windows the text, and pastes it there. */
  const paste = (text: string | undefined) => {
    const fresh = text !== undefined && text !== "" && text !== sent.current;
    if (fresh) {
      sent.current = text;
      hand({ k: "clip", text });
    }
    // Windows hears about the new text a moment before the keys.
    setTimeout(
      () => {
        for (const [code, down] of [["ControlLeft", true], ["KeyV", true], ["KeyV", false]] as const) hand({ k: "key", code, down });
        if (!ctrl.current) hand({ k: "key", code: "ControlLeft", down: false });
      },
      fresh ? 200 : 0,
    );
  };
  const waiting = useRef<ReturnType<typeof setTimeout>>(undefined);
  const leave = (k: string, v: string) => localStorage.setItem(k, v);
  const again = () => {
    tries.current = 0;
    setRound((n) => n + 1);
  };
  const open = state === "open";
  const frame: FrameState = open ? "open" : state === "closed" ? "closed" : "connecting";
  const ask = !!over && ["password_needed", "auth_failed"].includes(over.code);
  return (
    <>
      <ScreenFrame
        state={frame}
        catchKeys
        onKey={onKey}
        onText={(text) => hand({ k: "text", text })}
        onRoom={onRoom}
        focus={() => canvas.current?.focus({ preventScroll: true })}
        before={
          <>
            <Badge tone={open ? "good" : state === "closed" ? "bad" : "neutral"}>{open ? t("Connected") : state === "closed" ? t("Disconnected") : t("Connecting")}</Badge>
            <Select
              aria-label={t("Size of the desktop")}
              className="h-9 w-40"
              value={size}
              onChange={(v) => (setSize(v), leave("desktop-size", v))}
              options={sizes.map(([value, label]) => ({ value, label: value === "auto" ? t(label) : label }))}
            />
          </>
        }
        buttons={
          <>
            <FrameButton name={t("Use the screen like a touchpad")} on={pad} onPress={() => (setPad(!pad), leave("desktop-pad", pad ? "off" : "on"))}>
              <Finger />
            </FrameButton>
            <FrameButton name={t("Clipboard")} onPress={() => setBoard(true)}>
              <ClipboardList />
            </FrameButton>
            <FrameButton name={sound ? t("Sound off") : t("Sound on")} on={sound} onPress={() => (setSound(!sound), leave("desktop-sound", sound ? "off" : "on"))}>
              {sound ? <Volume2 /> : <VolumeX />}
            </FrameButton>
            <FrameButton name={t("Close the desktop")} onPress={onLeave}>
              <Unplug />
            </FrameButton>
          </>
        }
        status={
          open ? undefined : state !== "closed" ? (
            <p>{state === "signing_in" ? t("Signing in to Windows") : t("Connecting")}</p>
          ) : (
            <>
              <p>{over?.message ?? t("The connection was lost.")}</p>
              {ask && (
                <form
                  className="flex flex-wrap items-center justify-center gap-2"
                  onSubmit={(e) => {
                    e.preventDefault();
                    use.current = password;
                    setPassword("");
                    again();
                  }}
                >
                  <PasswordInput className="w-64 text-foreground" aria-label={t("Password of {name}", { name: setup.username || x.username })} placeholder={t("Password of {name}", { name: setup.username || x.username })} autoComplete="off" autoFocus value={password} onChange={(e) => setPassword(e.target.value)} />
                  <Button type="submit" disabled={!password}>
                    {t("Sign in")}
                  </Button>
                </form>
              )}
              <div className="flex flex-wrap justify-center gap-2">
                {!ask && (
                  <Button variant="secondary" size="sm" onClick={again}>
                    <RotateCcw /> {t("Connect again")}
                  </Button>
                )}
                <Button variant="secondary" size="sm" onClick={onSettings}>
                  <Settings2 /> {t("Settings")}
                </Button>
              </div>
            </>
          )
        }
      >
        <canvas
          ref={canvas}
          tabIndex={0}
          role="application"
          aria-label={t("Desktop of {name}", { name: x.name })}
          className={cn("absolute start-0 top-0 origin-top-left touch-none outline-none select-none", !open && "opacity-40")}
          onPointerDown={(e) => {
            if (e.pointerType !== "touch") canvas.current!.focus({ preventScroll: true });
            point(e, "down");
          }}
          onPointerMove={(e) => point(e, "move")}
          onPointerUp={(e) => point(e, "up")}
          onPointerCancel={(e) => point(e, "cancel")}
          // The phone's keyboard stays open when the picture is touched.
          onMouseDown={(e) => e.preventDefault()}
          onContextMenu={(e) => e.preventDefault()}
          onFocus={() => hand({ k: "release" })}
          onKeyDown={(e) => {
            link.current?.wake();
            hand({ k: "locks", caps: e.getModifierState("CapsLock"), num: e.getModifierState("NumLock"), scroll: e.getModifierState("ScrollLock") });
            if (e.code !== "KeyV" || !e.ctrlKey || e.altKey || e.shiftKey || e.metaKey) return;
            // Not stopped here, so that the browser hands over what it has in the clipboard.
            e.stopPropagation();
            clearTimeout(waiting.current);
            waiting.current = setTimeout(() => paste(undefined), 120);
          }}
          onKeyUp={(e) => e.code === "KeyV" && ctrl.current && e.stopPropagation()}
          onPaste={(e) => {
            e.preventDefault();
            clearTimeout(waiting.current);
            paste(e.clipboardData.getData("text/plain"));
          }}
        />
        <canvas ref={mark} aria-hidden className="pointer-events-none absolute start-0 top-0 origin-top-left" style={{ display: "none" }} />
      </ScreenFrame>
      {board && (
        <Clipboard
          theirs={theirs}
          onClose={() => setBoard(false)}
          onPaste={(text) => {
            setBoard(false);
            paste(text);
          }}
        />
      )}
    </>
  );
}

/** For browsers that do not share their clipboard by themselves, such as on phones and without https. */
function Clipboard({ theirs, onClose, onPaste }: { theirs: string; onClose: () => void; onPaste: (text: string) => void }) {
  const { t } = useI18n();
  const [text, setText] = useState("");
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent
        title={t("Clipboard")}
        description={t("Text is shared with the computer. Pictures and files are not.")}
        footer={
          <Button disabled={!text} onClick={() => onPaste(text)}>
            {t("Paste on the computer")}
          </Button>
        }
      >
        <div className="space-y-4">
          <Field label={t("Text for the computer")}>{(id) => <Textarea id={id} dir="auto" rows={4} value={text} onChange={(e) => setText(e.target.value)} />}</Field>
          <Field label={t("Copied on the computer")} badge={theirs && <CopyButton text={theirs} />}>
            {(id) => <Textarea id={id} dir="auto" rows={4} readOnly value={theirs} placeholder={t("Nothing yet")} />}
          </Field>
        </div>
      </DialogContent>
    </Dialog>
  );
}

const key = (p: Pointer) => `${p.width}:${p.height}:${p.image.dataset.n ?? (p.image.dataset.n = String(++made))}`;
let made = 0;
let plain: Pointer | undefined;
/** The ordinary arrow, which the computer only names. */
function arrow(): Pointer {
  if (plain) return plain;
  const image = document.createElement("canvas");
  image.width = 16;
  image.height = 24;
  const g = image.getContext("2d")!;
  const line = [[1, 1], [1, 17], [5, 13.5], [8, 20.5], [11, 19], [8, 12.5], [13, 12.5]] as const;
  line.forEach(([x, y]) => g.lineTo(x, y));
  g.closePath();
  g.fillStyle = "#fff";
  g.fill();
  g.strokeStyle = "#000";
  g.stroke();
  return (plain = { width: 16, height: 24, x: 1, y: 1, image });
}
