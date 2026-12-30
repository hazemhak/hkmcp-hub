import { ChevronDown, ChevronUp, Eraser, Keyboard, Maximize2, Minimize2, Minus, MoreHorizontal, Palette, Pencil, Plus, Search, SquareTerminal, X } from "lucide-react";
import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Empty, Field, Loading, useConfirm } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Select, Switch, Tip } from "@/components/ui/controls";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Menu, MenuContent, MenuItem, MenuTrigger } from "@/components/ui/menu";
import { ApiError, api, useAction, useApi } from "@/lib/api";
import { mark, useI18n } from "@/lib/i18n";
import type { Target, Terminal } from "@/lib/native";
import type { Over } from "@/lib/terminal-link";
import { clampSize, colorsOf, cursors, fonts, type Look, largest, resetLook, schemes, setLook, smallest, theme, useLook } from "@/lib/terminal-look";
import { cn } from "@/lib/utils";
import { FromServer, Problem } from "./shared";
import type { Handle } from "./terminal-screen";

const Screen = lazy(() => import("./terminal-screen"));
const list = "/native/terminals";

function LookDialog({ onClose }: { onClose: () => void }) {
  const { t } = useI18n();
  const look = useLook();
  const c = colorsOf(look);
  const p = theme(look) as Record<string, string>;
  const own = (["foreground", "background", "cursor"] as const).map((k) => [k, { foreground: t("Text"), background: t("Background"), cursor: t("Cursor") }[k]] as const);
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent
        title={t("Terminal appearance")}
        description={t("Saved in this browser, for all servers.")}
        footer={
          <>
            <Button variant="outline" className="me-auto" onClick={resetLook}>
              {t("Reset")}
            </Button>
            <Button onClick={onClose}>{t("Done")}</Button>
          </>
        }
      >
        <div className="space-y-4">
          <pre className="ltr overflow-hidden rounded-lg border p-3 leading-tight" style={{ background: c.background, color: c.foreground, fontFamily: fonts[look.font], fontSize: look.size }}>
            <span style={{ color: p.green }}>user@server</span>:<span style={{ color: p.blue }}>~</span>$ ls{"\n"}
            <span style={{ color: p.cyan }}>music</span> <span style={{ color: p.red }}>old.zip</span> <span style={{ color: p.yellow }}>notes</span> <span style={{ color: p.magenta }}>photo.png</span>
            {"\n"}$ <span style={{ background: c.cursor }}> </span>
          </pre>
          <div className="grid gap-4 sm:grid-cols-2">
            <Field label={t("Colours")}>
              {(id) => (
                <Select
                  id={id}
                  value={look.scheme}
                  onChange={(scheme) => setLook({ scheme, background: undefined, foreground: undefined, cursor: undefined })}
                  options={Object.entries(schemes).map(([value, s]) => ({
                    value,
                    label: (
                      <span className="flex items-center gap-2">
                        <span className="flex overflow-hidden rounded border" aria-hidden>
                          {[s.background, s.foreground, ...s.ansi.slice(1, 5)].map((v, i) => (
                            <span key={i} className="h-3.5 w-2" style={{ background: v }} />
                          ))}
                        </span>
                        {t(s.name)}
                      </span>
                    ),
                  }))}
                />
              )}
            </Field>
            <Field label={t("Font size")}>{(id) => <Input id={id} type="number" min={smallest} max={largest} key={look.size} defaultValue={look.size} onBlur={(e) => setLook({ size: clampSize(Number(e.target.value) || look.size) })} onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()} />}</Field>
            {own.map(([key, label]) => (
              <Field key={key} label={label}>
                {(id) => <input id={id} type="color" value={c[key]} className="h-9 w-full cursor-pointer rounded-lg border border-input bg-card p-1" onChange={(e) => setLook({ [key]: e.target.value } as Partial<Look>)} />}
              </Field>
            ))}
            <Field label={t("Font")}>
              {(id) => (
                <Select
                  id={id}
                  value={look.font}
                  onChange={(font) => setLook({ font })}
                  options={[
                    { value: "plex", label: "IBM Plex Mono" },
                    { value: "system", label: t("Font of this device") },
                    { value: "courier", label: "Courier New" },
                  ]}
                />
              )}
            </Field>
            <Field label={t("Cursor shape")}>
              {(id) => <Select id={id} value={look.shape} onChange={(v) => setLook({ shape: v as Look["shape"] })} options={cursors.map((v) => ({ value: v, label: t({ block: "Block", bar: "Line", underline: "Underline" }[v]) }))} />}
            </Field>
          </div>
          <label className="flex items-center gap-2 text-sm">
            <Switch checked={look.blink} onCheckedChange={(blink) => setLook({ blink })} /> {t("Blinking cursor")}
          </label>
          <label className="flex items-center gap-2 text-sm">
            <Switch checked={look.keep} onCheckedChange={(keep) => setLook({ keep })} /> {t("New terminals keep running in the background")}
          </label>
        </div>
      </DialogContent>
    </Dialog>
  );
}
export const shapeTexts = [mark("Block"), mark("Line"), mark("Underline")];

function RenameDialog({ terminal, onClose }: { terminal: Terminal; onClose: () => void }) {
  const { t } = useI18n();
  const { run, busy } = useAction();
  const [name, setName] = useState(terminal.name);
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent title={t("Rename the terminal")}>
        <form
          className="flex items-end gap-2"
          onSubmit={async (e) => {
            e.preventDefault();
            if (await run(() => api("PATCH", `${list}/${terminal.id}`, { name }))) onClose();
          }}
        >
          <div className="flex-1">
            <Field label={t("Name")} hint={t("Empty shows the title that programs set.")}>
              {(id) => <Input id={id} autoFocus maxLength={60} value={name} onChange={(e) => setName(e.target.value)} />}
            </Field>
          </div>
          <Button type="submit" busy={busy}>
            {t("Save")}
          </Button>
        </form>
      </DialogContent>
    </Dialog>
  );
}

const arrows: [string, string][] = [
  ["←", "D"],
  ["↓", "B"],
  ["↑", "A"],
  ["→", "C"],
];
const others: [string, string][] = [
  ["Home", "\x1b[H"],
  ["End", "\x1b[F"],
  ["PgUp", "\x1b[5~"],
  ["PgDn", "\x1b[6~"],
  ["F1", "\x1bOP"],
  ["F2", "\x1bOQ"],
  ["F3", "\x1bOR"],
  ["F4", "\x1bOS"],
  ["F5", "\x1b[15~"],
  ["F6", "\x1b[17~"],
  ["F7", "\x1b[18~"],
  ["F8", "\x1b[19~"],
  ["F9", "\x1b[20~"],
  ["F10", "\x1b[21~"],
  ["F11", "\x1b[23~"],
  ["F12", "\x1b[24~"],
];
/** Keys that phones do not have and browsers keep for themselves. */
function Keys({ to, held, hold }: { to: () => Handle | null; held: { ctrl: boolean; alt: boolean }; hold: (k: "ctrl" | "alt") => void }) {
  const { t } = useI18n();
  const key = (label: string, press: () => void, on?: boolean) => (
    <button
      key={label}
      type="button"
      aria-pressed={on}
      className={cn("h-8 min-w-9 shrink-0 rounded-md border bg-card px-2 text-xs font-medium outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring", on && "border-primary bg-primary text-primary-foreground hover:bg-primary")}
      // The terminal keeps the focus, so a phone's keyboard stays open.
      onPointerDown={(e) => e.preventDefault()}
      onClick={press}
    >
      {label}
    </button>
  );
  const type = (s: string) => () => to()?.type(s);
  return (
    <div className="ltr flex gap-1 overflow-x-auto border-b p-1.5" role="toolbar" aria-label={t("Extra keys")}>
      {key("Esc", type("\x1b"))}
      {key("Tab", type("\t"))}
      {key("Ctrl", () => hold("ctrl"), held.ctrl)}
      {key("Alt", () => hold("alt"), held.alt)}
      {key("^C", type("\x03"))}
      {arrows.map(([l, c]) => key(l, () => to()?.type(`\x1b${to()?.application() ? "O" : "["}${c}`)))}
      {others.map(([l, s]) => key(l, type(s)))}
    </div>
  );
}

const plain = { ctrl: false, alt: false };
type LockableKeyboard = { lock?: (keys?: string[]) => Promise<void>; unlock?: () => void };
const keyboard = () => (navigator as Navigator & { keyboard?: LockableKeyboard }).keyboard;

export function Terminals({ target }: { target: Target }) {
  const { t } = useI18n();
  const qc = useQueryClient();
  const confirm = useConfirm();
  const look = useLook();
  const { run, busy } = useAction();
  const q = useApi<Terminal[]>(list);
  const mine = useMemo(() => (q.data ?? []).filter((x) => x.target_id === target.id), [q.data, target.id]);
  const [active, setActive] = useState("");
  const [titles, setTitles] = useState<Record<string, string>>({});
  const [news, setNews] = useState<Record<string, boolean>>({});
  const [error, setError] = useState<ApiError | null>(null);
  const [opening, setOpening] = useState(false);
  const [dialog, setDialog] = useState<"look" | "rename" | "">("");
  const [keys, setKeys] = useState(() => matchMedia("(pointer: coarse)").matches);
  const [held, setHeld] = useState(plain);
  const [full, setFull] = useState(false);
  const [finding, setFinding] = useState(false);
  const [text, setText] = useState("");
  const handles = useRef(new Map<string, Handle | null>());
  const now = mine.find((x) => x.id === active) ?? mine.at(-1);
  const front = () => (now ? (handles.current.get(now.id) ?? null) : null);

  // Terminals that another window shows stay there until they are chosen here.
  const [elsewhere, setElsewhere] = useState<Set<string> | null>(null);
  if (q.data && !elsewhere) setElsewhere(new Set(q.data.filter((x) => x.watched).map((x) => x.id)));
  if (now && elsewhere?.has(now.id)) setElsewhere(new Set([...elsewhere].filter((id) => id !== now.id)));

  // The Ctrl and Alt buttons count for one key.
  const state = useRef(held);
  const change = useRef((s: string) => {
    const { ctrl, alt } = state.current;
    if (!ctrl && !alt) return s;
    // Answers of the terminal itself are longer than one key.
    if ([...s].length !== 1) return s;
    state.current = plain;
    setHeld(plain);
    const c = ctrl && /[@-_a-z ]/i.test(s) ? String.fromCharCode(s.toUpperCase().charCodeAt(0) & 31) : s;
    return alt ? `\x1b${c}` : c;
  });
  const hold = (k: "ctrl" | "alt") => {
    state.current = { ...state.current, [k]: !state.current[k] };
    setHeld(state.current);
    front()?.focus();
  };

  const forget = useCallback((id: string) => qc.setQueryData<Terminal[]>([list, list], (old) => old?.filter((x) => x.id !== id)), [qc]);
  const open = async () => {
    setOpening(true);
    setError(null);
    try {
      const x = await api<Terminal>("POST", `/native/targets/${target.id}/terminals`, { cols: 100, rows: 30, keep: look.keep });
      qc.setQueryData<Terminal[]>([list, list], (old) => [...(old ?? []).filter((o) => o.id !== x.id), x]);
      setActive(x.id);
    } catch (e) {
      setError(e instanceof ApiError ? e : new ApiError(0, "error", String(e)));
    } finally {
      setOpening(false);
    }
  };
  const remove = async (x: Terminal) => {
    try {
      await api("DELETE", `${list}/${x.id}`);
    } catch (e) {
      if (!(e instanceof ApiError && e.status === 404)) return setError(e as ApiError);
    }
    const i = mine.findIndex((o) => o.id === x.id);
    if (now?.id === x.id) setActive((mine[i + 1] ?? mine[i - 1])?.id ?? "");
    handles.current.delete(x.id);
    forget(x.id);
  };
  const close = async (x: Terminal) => {
    if (!x.ended_at && !(await confirm({ title: t("Close {name}?", { name: label(x) }), text: t("What runs in it ends."), action: t("Close"), danger: true }))) return;
    await remove(x);
  };
  const over = (x: Terminal, o: Over, live: boolean) => {
    // Someone typed "exit": there is nothing left to see.
    if (o.ended && !o.error && live) void remove(x);
    else void qc.invalidateQueries({ queryKey: [list] });
  };
  const label = (x: Terminal) => x.name || titles[x.id] || t("Terminal {number}", { number: mine.indexOf(x) + 1 });

  useEffect(() => {
    const left = () => {
      if (!document.fullscreenElement) {
        keyboard()?.unlock?.();
        setFull(false);
      }
    };
    document.addEventListener("fullscreenchange", left);
    return () => {
      document.removeEventListener("fullscreenchange", left);
      keyboard()?.unlock?.();
      if (document.fullscreenElement) void document.exitFullscreen();
    };
  }, []);
  const toggleFull = async () => {
    if (full) {
      setFull(false);
      if (document.fullscreenElement) await document.exitFullscreen();
    } else {
      setFull(true);
      try {
        await document.documentElement.requestFullscreen();
        // Then Esc, Ctrl+W and the like reach the server too. Only on https and in some browsers.
        await keyboard()?.lock?.();
      } catch {
        /* it still fills the window */
      }
    }
    front()?.focus();
  };

  const button = (name: string, icon: React.ReactNode, press: () => void, on?: boolean) => (
    <Tip text={name}>
      <Button size="icon" variant="ghost" aria-label={name} aria-pressed={on} className={cn("size-8", on && "bg-accent text-accent-foreground")} onClick={press}>
        {icon}
      </Button>
    </Tip>
  );
  return (
    <FromServer query={q}>
      {() => (
        <div className="space-y-4">
          {error && <Problem error={error} />}
          {!now ? (
            <Card>
              <Empty icon={SquareTerminal} title={t("No terminal is open")}>
                <p>{t("A full terminal on this server, for programs such as mc, htop or vim. Open as many as you need, and let any of them keep running when you close the browser.")}</p>
                <Button busy={opening} onClick={() => void open()}>
                  {!opening && <Plus />} {t("Open a terminal")}
                </Button>
              </Empty>
            </Card>
          ) : (
            <Card className={cn("flex flex-col overflow-hidden", full ? "fixed inset-0 z-40 rounded-none border-0" : "h-[max(24rem,calc(100dvh-17rem))]")}>
              <div className="flex items-stretch border-b">
                <div className="flex min-w-0 flex-1 overflow-x-auto" role="tablist" aria-label={t("Open terminals")}>
                  {mine.map((x) => (
                    <div key={x.id} className={cn("flex shrink-0 items-center border-e text-sm", x.id === now.id ? "bg-muted font-medium" : "text-muted-foreground")}>
                      <button
                        type="button"
                        role="tab"
                        aria-selected={x.id === now.id}
                        className="flex h-10 max-w-52 items-center gap-2 ps-3 pe-1 outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset"
                        onClick={() => {
                          setActive(x.id);
                          setNews({ ...news, [x.id]: false });
                          handles.current.get(x.id)?.focus();
                        }}
                        onDoubleClick={() => setDialog("rename")}
                      >
                        {news[x.id] && x.id !== now.id && <span className="size-1.5 shrink-0 rounded-full bg-primary" title={t("New output")} />}
                        <span className="truncate" dir="auto">
                          {label(x)}
                        </span>
                        {x.ended_at ? <Badge>{t("Ended")}</Badge> : x.keep && <Badge tone="accent">{t("Background")}</Badge>}
                      </button>
                      <button type="button" aria-label={t("Close {name}", { name: label(x) })} className="me-1 rounded p-1 text-muted-foreground outline-none hover:bg-border hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring" onClick={() => void close(x)}>
                        <X className="size-3.5" />
                      </button>
                    </div>
                  ))}
                </div>
                <div className="flex items-center border-s px-1">{opening ? <Button size="icon" variant="ghost" busy className="size-8" aria-label={t("Open a terminal")} /> : button(t("Open a terminal"), <Plus />, () => void open())}</div>
              </div>
              <div className="flex flex-wrap items-center gap-1 border-b px-2 py-1">
                <label className="flex items-center gap-2 px-1 text-[13px]">
                  <Switch
                    checked={now.keep}
                    disabled={busy || !!now.ended_at}
                    onCheckedChange={(keep) => {
                      void run(() => api("PATCH", `${list}/${now.id}`, { keep }));
                      front()?.focus();
                    }}
                  />
                  {t("Keep running in the background")}
                </label>
                <div className="ms-auto flex items-center">
                  {button(t("Smaller text"), <Minus />, () => setLook({ size: clampSize(look.size - 1) }))}
                  <span className="w-6 text-center text-xs tabular-nums" aria-label={t("Font size")}>
                    {look.size}
                  </span>
                  {button(t("Larger text"), <Plus />, () => setLook({ size: clampSize(look.size + 1) }))}
                  {button(t("Terminal appearance"), <Palette />, () => setDialog("look"))}
                  {button(t("Extra keys"), <Keyboard />, () => setKeys(!keys), keys)}
                  {button(full ? t("Leave full screen") : t("Full screen"), full ? <Minimize2 /> : <Maximize2 />, () => void toggleFull())}
                  <Menu>
                    <MenuTrigger asChild>
                      <Button size="icon" variant="ghost" className="size-8" aria-label={t("More")}>
                        <MoreHorizontal />
                      </Button>
                    </MenuTrigger>
                    <MenuContent>
                      <MenuItem onSelect={() => setDialog("rename")}>
                        <Pencil /> {t("Rename")}
                      </MenuItem>
                      <MenuItem onSelect={() => setFinding(true)}>
                        <Search /> {t("Find in the output")}
                      </MenuItem>
                      <MenuItem onSelect={() => front()?.clear()}>
                        <Eraser /> {t("Clear the output")}
                      </MenuItem>
                    </MenuContent>
                  </Menu>
                </div>
              </div>
              {finding && (
                <form
                  className="flex items-center gap-1 border-b p-1.5"
                  onSubmit={(e) => {
                    e.preventDefault();
                    front()?.find(text, true);
                  }}
                >
                  <Input autoFocus value={text} aria-label={t("Find in the output")} placeholder={t("Find in the output")} className="h-8 max-w-72" onChange={(e) => setText(e.target.value)} onKeyDown={(e) => e.key === "Escape" && setFinding(false)} />
                  {button(t("Previous match"), <ChevronUp />, () => front()?.find(text, true))}
                  {button(t("Next match"), <ChevronDown />, () => front()?.find(text))}
                  {button(t("Close search"), <X />, () => {
                    setFinding(false);
                    front()?.focus();
                  })}
                </form>
              )}
              {keys && <Keys to={front} held={held} hold={hold} />}
              <div className="relative min-h-0 flex-1" style={{ background: colorsOf(look).background }}>
                <Suspense fallback={<Loading />}>
                  {mine
                    .filter((x) => x.id === now.id || !elsewhere?.has(x.id))
                    .map((x) => (
                      <Screen
                        key={x.id}
                        id={x.id}
                        shown={x.id === now.id}
                        onHandle={(h) => handles.current.set(x.id, h)}
                        change={change}
                        onOver={(o, live) => over(x, o, live)}
                        onTitle={(s) => setTitles((old) => ({ ...old, [x.id]: s.slice(0, 60) }))}
                        onNews={() => setNews((old) => (old[x.id] ? old : { ...old, [x.id]: true }))}
                        onReopen={async () => {
                          await open();
                          await remove(x);
                        }}
                        onClose={() => void remove(x)}
                      />
                    ))}
                </Suspense>
              </div>
            </Card>
          )}
          {dialog === "look" && <LookDialog onClose={() => setDialog("")} />}
          {dialog === "rename" && now && <RenameDialog terminal={now} onClose={() => setDialog("")} />}
        </div>
      )}
    </FromServer>
  );
}

/** How many terminals are open on a server. */
export function TerminalCount({ target }: { target: Target }) {
  const { t } = useI18n();
  const n = (useApi<Terminal[]>(list).data ?? []).filter((x) => x.target_id === target.id && !x.ended_at).length;
  return n ? (
    <Badge tone="accent" className="ms-1.5" title={t("Open terminals")}>
      <SquareTerminal className="size-3" /> {n}
    </Badge>
  ) : null;
}
