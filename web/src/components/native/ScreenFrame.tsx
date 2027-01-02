import { ArrowDown, ArrowLeft, ArrowRight, ArrowUp, Keyboard, type LucideIcon, Maximize2, Minimize2, MoreHorizontal, PanelTopClose, PanelTopOpen, Scaling } from "lucide-react";
import { type ReactNode, type RefObject, useCallback, useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Menu, MenuContent, MenuItem, MenuTrigger } from "@/components/ui/menu";
import { mark, stored, useI18n } from "@/lib/i18n";
import { type Key, keyAt, keyFor, keyOf } from "@/lib/keys";
import { cn } from "@/lib/utils";

export type FrameState = "connecting" | "open" | "closed";
/** Keys that the browser, the phone or this computer keep for themselves. */
const chords: [string, string[]][] = [
  ["Ctrl+Alt+Del", ["ControlLeft", "AltLeft", "Delete"]],
  ["Alt+Tab", ["AltLeft", "Tab"]],
  ["Alt+F4", ["AltLeft", "F4"]],
  ["Win", ["MetaLeft"]],
  ["Win+R", ["MetaLeft", "KeyR"]],
  ["Ctrl+Shift+Esc", ["ControlLeft", "ShiftLeft", "Escape"]],
  ["Ctrl+Alt+F1", ["ControlLeft", "AltLeft", "F1"]],
  ["Ctrl+Alt+F2", ["ControlLeft", "AltLeft", "F2"]],
  ...["F1", "F2", "F8", "F10", "F11", "F12", "Delete", "Home", "End", "PageUp", "PageDown"].map((k): [string, string[]] => [k, [k]]),
];
const latches: [string, string][] = [["Ctrl", "ControlLeft"], ["Alt", "AltLeft"], ["Shift", "ShiftLeft"]];
const arrows: [string, string, LucideIcon][] = [[mark("Left"), "ArrowLeft", ArrowLeft], [mark("Up"), "ArrowUp", ArrowUp], [mark("Down"), "ArrowDown", ArrowDown], [mark("Right"), "ArrowRight", ArrowRight]];
const codeKey = (code: string): Key => (code.startsWith("Key") ? { code, sym: code.charCodeAt(3) + 32 } : keyAt(code));
// Buttons do not take the keyboard away, so that the phone's stays where it is.
const stay = { onPointerDown: (e: React.PointerEvent) => e.preventDefault(), onMouseDown: (e: React.MouseEvent) => e.preventDefault() };
/** A button in the row above a screen. */
export function FrameButton({ name, on, onPress, children }: { name: string; on?: boolean; onPress: () => void; children: ReactNode }) {
  return (
    <Button size="icon" variant="ghost" aria-label={name} title={name} aria-pressed={on} className={cn("size-9", on && "bg-accent text-accent-foreground")} {...stay} onClick={onPress}>
      {children}
    </Button>
  );
}
/** The phone's keyboard deletes what is in its field, so something always has to be there. */
const PAD = "\u00a0".repeat(40);

/**
 * What surrounds the screen of another computer: full screen, size, the phone's keyboard, and keys that the browser keeps.
 * It knows nothing about the protocol. The picture is its child, which also handles mouse and touch itself.
 */
export function ScreenFrame({
  state,
  status,
  onKey,
  onText,
  fit,
  onFit,
  onRoom,
  catchKeys = false,
  focus,
  before,
  buttons,
  children,
}: {
  state: FrameState;
  /** Shown over the picture, for example why it is not there. */
  status?: ReactNode;
  onKey: (key: Key, down: boolean) => void;
  /** Text of the phone's keyboard. Backspace and Enter come as keys. */
  onText: (text: string) => void;
  /** Whether the whole picture is made to fit, or shown in its real size. Without `onFit` there is no button for it. */
  fit?: boolean;
  onFit?: (fit: boolean) => void;
  /** The room for the picture, in CSS pixels. */
  onRoom?: (width: number, height: number) => void;
  /** Listens to the keyboard itself, for a picture that does not. */
  catchKeys?: boolean;
  /** Gives the keyboard back to the picture after a button was pressed. */
  focus?: () => void;
  before?: ReactNode;
  buttons?: ReactNode;
  children: ReactNode;
}) {
  const { t } = useI18n();
  const room = useRef<HTMLDivElement>(null);
  const field = useRef<HTMLTextAreaElement>(null);
  const [full, setFull] = useState(false);
  const [hidden, setHidden] = useState(() => stored("screen-bar") === "hidden");
  const [height, setHeight] = useState<number>();
  const [keys, setKeys] = useState(() => matchMedia("(pointer: coarse)").matches);
  const [typing, setTyping] = useState(false);
  const [latched, setLatched] = useState<string[]>([]);
  const live = useRef({ onKey, onText, onRoom });
  useEffect(() => {
    live.current = { onKey, onText, onRoom };
  });

  /** What is down there now, so that nothing stays pressed when this window loses the keyboard. */
  const down = useRef(new Map<string, Key>());
  const held = useRef<string[]>([]);
  const send = useCallback((k: Key, on: boolean) => {
    if (on) down.current.set(k.code || String(k.sym), k);
    else down.current.delete(k.code || String(k.sym));
    live.current.onKey(k, on);
  }, []);
  const unlatch = useCallback(() => {
    held.current.forEach((code) => send(keyAt(code), false));
    held.current = [];
    setLatched([]);
  }, [send]);
  const release = useCallback(() => {
    [...down.current.values()].forEach((k) => send(k, false));
    held.current = [];
    setLatched([]);
  }, [send]);
  useEffect(() => {
    window.addEventListener("blur", release);
    return () => {
      window.removeEventListener("blur", release);
      release();
    };
  }, [release]);
  const press = (codes: string[]) => {
    const all = codes.map(codeKey);
    all.forEach((k) => send(k, true));
    [...all].reverse().forEach((k) => send(k, false));
    unlatch();
  };
  /** Ctrl, Alt and Shift stay down for one key. */
  const latch = (code: string) => {
    const on = !held.current.includes(code);
    held.current = on ? [...held.current, code] : held.current.filter((c) => c !== code);
    setLatched(held.current);
    send(keyAt(code), on);
  };

  useEffect(() => {
    const r = room.current!;
    const tell = () => live.current.onRoom?.(r.clientWidth, r.clientHeight);
    const size = new ResizeObserver(tell);
    size.observe(r);
    return () => size.disconnect();
  }, []);
  useEffect(() => {
    if (!full) return;
    // The phone's keyboard covers a part of the window, and the picture belongs above it.
    const v = window.visualViewport;
    const measure = () => setHeight(v?.height);
    const left = () => !document.fullscreenElement && setFull(false);
    measure();
    v?.addEventListener("resize", measure);
    document.addEventListener("fullscreenchange", left);
    return () => {
      v?.removeEventListener("resize", measure);
      document.removeEventListener("fullscreenchange", left);
      (navigator as { keyboard?: { unlock?: () => void } }).keyboard?.unlock?.();
      if (document.fullscreenElement) void document.exitFullscreen();
    };
  }, [full]);
  const toggleFull = async () => {
    setFull(!full);
    if (!full)
      try {
        await document.documentElement.requestFullscreen();
        // Then Esc, Alt+Tab and the like go to the other computer too. Only on https and in some browsers.
        await (navigator as { keyboard?: { lock?: () => Promise<void> } }).keyboard?.lock?.();
      } catch {
        /* it still fills the window */
      }
    focus?.();
  };

  /** Only in full screen. The browser remembers it. */
  const hideBar = (on: boolean) => {
    setHidden(on);
    try {
      localStorage.setItem("screen-bar", on ? "hidden" : "shown");
    } catch {
      /* private windows may refuse */
    }
    focus?.();
  };
  const bare = full && hidden;

  const clear = () => {
    const f = field.current!;
    f.value = PAD;
    f.setSelectionRange(PAD.length, PAD.length);
  };
  const last = useRef(PAD);
  /** Phones change whole words at once, so what the field holds now is compared with what it held before. */
  const typed = (composing: boolean) => {
    const now = field.current!.value;
    const old = last.current;
    let same = 0;
    while (same < old.length && same < now.length && old[same] === now[same]) same++;
    // Never between the two halves of one character.
    if (same && /[\ud800-\udbff]/.test(now[same - 1]!)) same--;
    for (let n = [...old.slice(same)].length; n > 0; n--) press(["Backspace"]);
    now
      .slice(same)
      .split(/(\n)/)
      .filter(Boolean)
      .forEach((part) => {
        if (part === "\n") return press(["Enter"]);
        if (!held.current.length) return live.current.onText(part);
        // Ctrl or Alt were chosen before, so this is a key and not text.
        const { key } = keyFor(part.slice(0, 1).toLowerCase());
        send(key, true);
        send(key, false);
        unlatch();
      });
    last.current = now;
    if (!composing && (now.length < 10 || now.length > 200 || now.endsWith("\n"))) {
      clear();
      last.current = PAD;
    }
  };
  const board = () => {
    if (typing) field.current!.blur();
    else {
      clear();
      last.current = PAD;
      field.current!.focus();
    }
  };
  const open = state === "open";
  const after = () => !typing && focus?.();
  const small = "h-9 px-2.5 font-mono text-[13px]";
  return (
    <Card role="group" aria-label={t("Screen")} style={full && height ? { height } : undefined} className={cn("flex flex-col overflow-hidden", full ? "fixed inset-x-0 top-0 z-40 h-dvh rounded-none border-0" : "h-[max(20rem,calc(100dvh-12rem))]")}>
      <div className={cn("flex flex-wrap items-center gap-1 border-b p-1.5", bare && "hidden")}>
        {before}
        <div className="ms-auto flex flex-wrap items-center gap-1">
          {buttons}
          {onFit && (
            <FrameButton name={fit ? t("Show in real size") : t("Fit the whole screen")} on={!fit} onPress={() => (onFit(!fit), after())}>
              <Scaling />
            </FrameButton>
          )}
          <FrameButton name={t("Extra keys")} on={keys} onPress={() => setKeys(!keys)}>
            <MoreHorizontal />
          </FrameButton>
          <FrameButton name={t("Keyboard of the phone")} on={typing} onPress={board}>
            <Keyboard />
          </FrameButton>
          {full && (
            <FrameButton name={t("Hide the top bar")} onPress={() => hideBar(true)}>
              <PanelTopClose />
            </FrameButton>
          )}
          <FrameButton name={full ? t("Leave full screen") : t("Full screen")} on={full} onPress={() => void toggleFull()}>
            {full ? <Minimize2 /> : <Maximize2 />}
          </FrameButton>
        </div>
      </div>
      {keys && !bare && (
        <div dir="ltr" role="toolbar" aria-label={t("Extra keys")} className="flex flex-wrap items-center gap-1 border-b p-1.5">
          {latches.map(([label, code]) => (
            <Button key={code} size="sm" variant={latched.includes(code) ? "default" : "outline"} aria-pressed={latched.includes(code)} disabled={!open} className={small} {...stay} onClick={() => latch(code)}>
              {label}
            </Button>
          ))}
          {[["Esc", "Escape"], ["Tab", "Tab"], ["Enter", "Enter"]].map(([label, code]) => (
            <Button key={code} size="sm" variant="outline" disabled={!open} className={small} {...stay} onClick={() => press([code!])}>
              {label}
            </Button>
          ))}
          {arrows.map(([label, code, Icon]) => (
            <Button key={code} size="icon" variant="outline" disabled={!open} className="size-9" aria-label={t(label)} title={t(label)} {...stay} onClick={() => press([code])}>
              <Icon />
            </Button>
          ))}
          <Menu>
            <MenuTrigger asChild>
              <Button size="sm" variant="outline" disabled={!open} className="h-9">
                {t("More keys")}
              </Button>
            </MenuTrigger>
            <MenuContent className="max-h-72 overflow-y-auto" onCloseAutoFocus={(e) => (e.preventDefault(), focus?.())}>
              {chords.map(([label, codes]) => (
                <MenuItem key={label} onSelect={() => press(codes)}>
                  <span className="ltr font-mono">{label}</span>
                </MenuItem>
              ))}
            </MenuContent>
          </Menu>
        </div>
      )}
      <div
        ref={room}
        dir="ltr"
        className="relative min-h-0 flex-1 touch-none overflow-hidden bg-black"
        onKeyDown={(e) => {
          if (!catchKeys) return;
          e.preventDefault();
          const k = keyOf(e);
          if (k) send(k, true);
        }}
        onKeyUp={(e) => {
          if (!catchKeys) return;
          e.preventDefault();
          const k = keyOf(e);
          if (!k) return;
          // Pressed as "A" and let go as "a" is still the same key.
          send(down.current.get(k.code) ?? k, false);
          unlatch();
        }}
        onBlur={() => catchKeys && release()}
      >
        {children}
        {status && (
          // What stands here can have fields and buttons of its own, whose keys stay here.
          <div role="status" dir="auto" onKeyDown={(e) => e.stopPropagation()} onKeyUp={(e) => e.stopPropagation()} className="absolute inset-0 grid place-items-center overflow-y-auto bg-black/70 p-4 text-center text-sm text-white">
            <div className="max-w-md space-y-3">{status}</div>
          </div>
        )}
        {bare && (
          <div className="absolute inset-x-0 top-0 z-10 flex justify-center pointer-events-none">
            <button type="button" aria-label={t("Show the top bar")} title={t("Show the top bar")} className="pointer-events-auto flex h-5 w-14 items-center justify-center rounded-b-lg bg-background/60 text-foreground opacity-40 outline-none hover:opacity-100 focus-visible:opacity-100 pointer-coarse:h-8 pointer-coarse:w-16" {...stay} onClick={() => hideBar(false)}>
              <PanelTopOpen className="size-4" />
            </button>
          </div>
        )}
        <Field field={field} name={t("Text to type there")} onInput={typed} onFocus={setTyping} onKey={(k) => press([k])} />
      </div>
    </Card>
  );
}

/** The field that brings up the phone's keyboard. Nobody sees it. */
function Field({ field, name, onInput, onFocus, onKey }: { field: RefObject<HTMLTextAreaElement | null>; name: string; onInput: (composing: boolean) => void; onFocus: (on: boolean) => void; onKey: (code: string) => void }) {
  return (
    <textarea
      ref={field}
      aria-label={name}
      tabIndex={-1}
      autoCapitalize="off"
      autoComplete="off"
      autoCorrect="off"
      spellCheck={false}
      // Smaller letters make an iPhone zoom in.
      className="pointer-events-none absolute start-0 top-0 size-px resize-none border-0 p-0 text-base opacity-0"
      onInput={(e) => onInput((e.nativeEvent as InputEvent).isComposing)}
      onFocus={() => onFocus(true)}
      onBlur={() => onFocus(false)}
      onKeyDown={(e) => {
        e.stopPropagation();
        if (!/^(Arrow|F\d|Home|End|Page|Escape|Tab|Delete|Insert)/.test(e.key)) return;
        e.preventDefault();
        onKey(e.key);
      }}
      onKeyUp={(e) => e.stopPropagation()}
    />
  );
}
