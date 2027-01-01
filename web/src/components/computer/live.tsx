import { Hand as Take, Keyboard, Maximize, MonitorOff, Send } from "lucide-react";
import { type PointerEvent, type RefObject, useEffect, useRef, useState } from "react";
import { Empty, Notice } from "@/components/common";
import { Facts, Meter, used } from "@/components/native/shared";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Select } from "@/components/ui/controls";
import { Input } from "@/components/ui/input";
import { Menu, MenuContent, MenuItem, MenuTrigger } from "@/components/ui/menu";
import { canSignIn, type Computer, moodOf, moods, pictureProfiles, type PictureProfile } from "@/lib/computer";
import { ms, number } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { type Hand, ScreenLink, type Stats, type Told } from "@/lib/screen-link";
import { cn } from "@/lib/utils";
import { Controls, SignIn } from "./shared";

const buttons = ["left", "middle", "right"] as const;
/** Keys that the browser or this computer keep for themselves. */
const chords: [string, string[]][] = [
  ["Alt+Tab", ["AltLeft", "Tab"]],
  ["Win", ["MetaLeft"]],
  ["Win+D", ["MetaLeft", "KeyD"]],
  ["Alt+F4", ["AltLeft", "F4"]],
  ["Ctrl+W", ["ControlLeft", "KeyW"]],
  ["Ctrl+T", ["ControlLeft", "KeyT"]],
  ["Esc", ["Escape"]],
];

export function Live({ computer: c }: { computer: Computer }) {
  const { t } = useI18n();
  const canvas = useRef<HTMLCanvasElement>(null);
  const stage = useRef<HTMLDivElement>(null);
  const link = useRef<ScreenLink | null>(null);
  const [state, setState] = useState<"connecting" | "open" | "closed">("connecting");
  const [told, setTold] = useState<Told | null>(null);
  const [stats, setStats] = useState<Stats | null>(null);
  const [monitor, setMonitor] = useState<number | null>(null);
  const [profile, setProfile] = useState<PictureProfile>(c.rules.profile);
  const [text, setText] = useState("");
  const allowed = c.rules.permissions.view && c.info.permissions.view;
  const input = c.rules.permissions.input && c.info.permissions.input;
  const watching = c.online && allowed;
  useEffect(() => {
    if (!watching || !canvas.current) return;
    const l = new ScreenLink(c.id, canvas.current, { state: setState, told: setTold, stats: setStats });
    link.current = l;
    return () => {
      l.close();
      link.current = null;
    };
  }, [c.id, watching]);
  if (!watching)
    return (
      <Card>
        <Empty icon={MonitorOff} title={c.online ? t("Looking at the screen is not allowed") : moodOf(c) === "signed_out" ? t("Nobody is signed in") : t("This computer is not connected")}>
          <p>{c.online ? t("It is turned off under Permissions or at the computer itself.") : t("The agent connects by itself once the computer is on and somebody is signed in to Windows.")}</p>
          {!!canSignIn(c).length && <SignIn computer={c} />}
        </Empty>
      </Card>
    );
  const manual = !!told?.manual;
  const monitors = told?.monitors ?? c.info.monitors;
  const s = told?.status ?? c.status;
  const press = (codes: string[]) => {
    codes.forEach((code) => link.current?.hand({ k: "key", code, down: true }));
    [...codes].reverse().forEach((code) => link.current?.hand({ k: "key", code, down: false }));
    canvas.current?.focus();
  };
  const full = async () => {
    await stage.current?.requestFullscreen();
    // Where the browser allows it, keys such as Alt+Tab then go to the other computer too.
    await (navigator as { keyboard?: { lock?: () => Promise<void> } }).keyboard?.lock?.().catch(() => undefined);
    canvas.current?.focus();
  };
  return (
    <div className="grid items-start gap-4 xl:grid-cols-[minmax(0,1fr)_20rem]">
      <Card className="overflow-hidden">
        <div className="flex flex-wrap items-center gap-2 border-b p-3">
          <Button size="sm" variant={manual ? "default" : "outline"} aria-pressed={manual} disabled={state !== "open" || !input || (!manual && !!told?.manual_by)} onClick={() => (link.current?.manual(!manual), canvas.current?.focus())}>
            <Take /> {manual ? t("Give control back") : t("Take control")}
          </Button>
          <Controls computer={{ ...c, status: s }} />
          {monitors.length > 1 && (
            <Select
              aria-label={t("Monitor")}
              className="h-8 w-44"
              value={String(monitor ?? monitors.find((m) => m.primary)?.index ?? 0)}
              onChange={(v) => {
                setMonitor(Number(v));
                link.current?.show({ monitor: Number(v) });
              }}
              options={monitors.map((m) => ({ value: String(m.index), label: `${m.index + 1}: ${m.width} × ${m.height}` }))}
            />
          )}
          <Select
            aria-label={t("Picture")}
            className="h-8 w-40"
            value={profile}
            onChange={(v) => {
              setProfile(v as PictureProfile);
              link.current?.show({ profile: v as PictureProfile, picture: c.rules.picture });
            }}
            options={pictureProfiles.map((p) => ({ value: p.key, label: t(p.label) }))}
          />
          <Button size="icon-sm" variant="ghost" className="ms-auto" aria-label={t("Full screen")} title={t("Full screen")} onClick={() => void full()}>
            <Maximize />
          </Button>
        </div>
        <div ref={stage} dir="ltr" className={cn("relative grid min-h-48 place-items-center bg-black", manual && "ring-2 ring-[var(--brand)] ring-inset")}>
          <Screen canvas={canvas} manual={manual} link={link} label={t("Screen of {name}", { name: c.name })} />
          {state !== "open" && (
            <p role="status" className="absolute rounded-lg bg-black/70 px-3 py-1.5 text-sm text-white" dir="auto">
              {state === "connecting" ? t("Connecting") : t("The connection was lost. Trying again.")}
            </p>
          )}
        </div>
        {manual && (
          <form
            className="flex flex-wrap items-center gap-2 border-t p-3"
            onSubmit={(e) => {
              e.preventDefault();
              if (text) link.current?.hand({ k: "text", text });
              setText("");
            }}
          >
            <Input dir="auto" className="min-w-40 flex-1" value={text} onChange={(e) => setText(e.target.value)} aria-label={t("Text to type there")} placeholder={t("Text to type there, in any language")} />
            <Button type="submit" size="sm" variant="outline" disabled={!text}>
              <Send className="rtl:-scale-x-100" /> {t("Type it")}
            </Button>
            <Menu>
              <MenuTrigger asChild>
                <Button size="sm" variant="outline">
                  <Keyboard /> {t("Send keys")}
                </Button>
              </MenuTrigger>
              <MenuContent>
                {chords.map(([label, codes]) => (
                  <MenuItem key={label} onSelect={() => press(codes)}>
                    <span className="ltr font-mono">{label}</span>
                  </MenuItem>
                ))}
              </MenuContent>
            </Menu>
          </form>
        )}
      </Card>
      <div className="space-y-4">
        {manual ? (
          <Notice>{t("You control the mouse and keyboard. AI apps wait until you give control back. Click the picture to type.")}</Notice>
        ) : told?.manual_by ? (
          <Notice tone="warning">{t("Controlled by {name}", { name: told.manual_by })}</Notice>
        ) : !input ? (
          <Notice>{t("Mouse and keyboard are turned off for this computer.")}</Notice>
        ) : null}
        <Card className="p-4 [&_dl]:grid-cols-2! [&_dl]:gap-x-4">
          <Facts
            items={[
              [t("Status"), s && <Badge tone={moods[s.mood].tone}>{t(moods[s.mood].label)}</Badge>],
              [t("Active program"), s?.app && `${s.app}${s.title ? ` · ${s.title}` : ""}`],
              [t("Current task"), s?.task ?? t("None")],
              [t("Delay"), ms(told?.latency_ms ?? c.latency_ms)],
              [t("Processor"), <Meter value={s?.cpu} label={t("Processor")} />],
              [t("Memory"), used(s?.memory_used, s?.memory_total)],
              [t("Pictures a second"), stats ? number(stats.fps, 1) : "–"],
              [t("Data"), stats ? <span dir="ltr">{number(stats.kbps)} kbit/s</span> : "–"],
              [t("Taking a picture"), stats?.capture ? ms(stats.capture) : "–"],
              [t("Compressing it"), stats?.encode ? ms(stats.encode) : "–"],
              [t("Agent"), c.info.agent_version],
              [t("Address"), c.address],
            ]}
          />
          <p className="mt-3 text-[13px] text-muted-foreground">{t("Pictures are only sent when something changes on the screen.")}</p>
        </Card>
      </div>
    </div>
  );
}

function Screen({ canvas, manual, link, label }: { canvas: RefObject<HTMLCanvasElement | null>; manual: boolean; link: RefObject<ScreenLink | null>; label: string }) {
  const held = useRef(new Set<string>());
  const hand = (h: Hand) => link.current?.hand(h);
  const release = () => {
    held.current.forEach((code) => hand({ k: "key", code, down: false }));
    held.current.clear();
  };
  const place = (e: { clientX: number; clientY: number }) => {
    const r = canvas.current!.getBoundingClientRect();
    const part = (v: number) => Math.min(1, Math.max(0, v));
    return { x: part((e.clientX - r.left) / r.width), y: part((e.clientY - r.top) / r.height) };
  };
  const button = (e: PointerEvent<HTMLCanvasElement>, down: boolean) => {
    const which = buttons[e.button];
    if (!manual || !which) return;
    e.preventDefault();
    if (down) {
      canvas.current!.focus();
      canvas.current!.setPointerCapture(e.pointerId);
    }
    hand({ k: "button", ...place(e), button: which, down });
  };
  const wheel = useRef<(e: WheelEvent) => void>(undefined);
  useEffect(() => {
    wheel.current = (e) => {
      if (!manual) return;
      e.preventDefault();
      // Browsers count in pixels, lines or pages; Windows counts notches.
      const unit = e.deltaMode === 1 ? 3 : e.deltaMode === 2 ? 1 : 100;
      hand({ k: "wheel", ...place(e), dx: e.deltaX / unit, dy: e.deltaY / unit });
    };
  });
  useEffect(() => {
    // React listens passively, and then the page would scroll too.
    const c = canvas.current;
    const f = (e: WheelEvent) => wheel.current?.(e);
    c?.addEventListener("wheel", f, { passive: false });
    return () => c?.removeEventListener("wheel", f);
  }, [canvas]);
  return (
    <canvas
      ref={canvas}
      role="img"
      aria-label={label}
      tabIndex={manual ? 0 : -1}
      width={1280}
      height={720}
      className={cn("block h-auto max-h-[calc(100dvh-12rem)] max-w-full outline-none in-[:fullscreen]:max-h-dvh", manual && "cursor-crosshair touch-none")}
      onPointerMove={(e) => manual && hand({ k: "move", ...place(e) })}
      onPointerDown={(e) => button(e, true)}
      onPointerUp={(e) => button(e, false)}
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
