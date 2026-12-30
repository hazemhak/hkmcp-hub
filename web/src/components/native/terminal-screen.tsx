import "@xterm/xterm/css/xterm.css";
import "@fontsource/ibm-plex-mono/latin-700.css";
import "@fontsource/ibm-plex-mono/symbols2-400.css";
import { FitAddon } from "@xterm/addon-fit";
import { SearchAddon } from "@xterm/addon-search";
import { Unicode11Addon } from "@xterm/addon-unicode11";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { WebglAddon } from "@xterm/addon-webgl";
import { Terminal as Xterm } from "@xterm/xterm";
import { type RefObject, useEffect, useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { useI18n } from "@/lib/i18n";
import { type Over, TerminalLink } from "@/lib/terminal-link";
import { colorsOf, fonts, theme, useLook } from "@/lib/terminal-look";
import { cn, copyText } from "@/lib/utils";

/** What the buttons around a terminal can do with it. */
export type Handle = {
  type: (text: string) => void;
  focus: () => void;
  find: (text: string, back?: boolean) => boolean;
  clear: () => void;
  copy: () => void;
  paste: (text: string) => void;
  /** Whether the program asked for the other kind of arrow keys. */
  application: () => boolean;
};

function openLink(_: unknown, uri: string) {
  if (/^https?:\/\//i.test(uri)) window.open(uri, "_blank", "noopener,noreferrer");
}
const encoder = new TextEncoder();

export default function Screen({
  id,
  shown,
  onHandle,
  change,
  onOver,
  onTitle,
  onNews,
  onReopen,
  onClose,
}: {
  id: string;
  shown: boolean;
  /** Gets the handle, and `null` when the terminal leaves the page. */
  onHandle: (h: Handle | null) => void;
  /** May change what is typed, for the Ctrl and Alt buttons. */
  change: RefObject<(text: string) => string>;
  /** Told whether somebody was looking when it ended. */
  onOver: (o: Over, live: boolean) => void;
  onTitle: (title: string) => void;
  onNews: () => void;
  onReopen: () => void;
  onClose: () => void;
}) {
  const { t, rtl } = useI18n();
  const look = useLook();
  const box = useRef<HTMLDivElement>(null);
  const [state, setState] = useState<"connecting" | "open">("connecting");
  const [over, setOver] = useState<Over | null>(null);
  const [round, setRound] = useState(0);
  const term = useRef<Xterm>(null);
  const refit = useRef<() => void>(() => {});
  const live = useRef({ shown, look, onHandle, onOver, onTitle, onNews });
  useEffect(() => {
    live.current = { shown, look, onHandle, onOver, onTitle, onNews };
  });

  useEffect(() => {
    const first = live.current.look;
    const x = new Xterm({
      allowProposedApi: true,
      scrollback: 10_000,
      fontFamily: fonts[first.font],
      fontSize: first.size,
      theme: theme(first),
      cursorStyle: first.shape,
      cursorBlink: first.blink,
      rightClickSelectsWord: false,
      linkHandler: { activate: openLink },
    });
    const fit = new FitAddon();
    const search = new SearchAddon();
    x.loadAddon(fit);
    x.loadAddon(search);
    x.loadAddon(new Unicode11Addon());
    x.loadAddon(new WebLinksAddon(openLink));
    x.unicode.activeVersion = "11";
    x.open(box.current!);
    // The letters are a picture, so the browser tests read them from here.
    Object.assign(box.current!, { terminal: x });
    term.current = x;

    // Old output is drawn again after coming back. The answers to questions in it must not reach the server.
    let quiet = true;
    let drawn = 0;
    let taken = 0;
    let oldUntil = 0;
    let nudge = false;
    let gone = false;
    const doFit = () => {
      // A hidden terminal has no size.
      if (!gone && !quiet && live.current.shown && box.current?.clientWidth) fit.fit();
    };
    refit.current = doFit;
    // A new size draws everything that waits. In the middle of drawing that would lose output, so it comes right after.
    const later = (f: () => void) => () => queueMicrotask(() => gone || f());
    // While the screen is made empty, new output waits here.
    let held: [string | Uint8Array, (() => void)?][] | null = null;
    const put = (b: string | Uint8Array, done?: () => void) => {
      if (held) held.push([b, done]);
      else x.write(b, done);
    };
    const loud = later(() => {
      if (!quiet) return;
      quiet = false;
      doFit();
      // The size here may be the one the server knows already, so say it once in any case.
      if (live.current.shown) {
        // A full-screen program whose first output is gone draws everything again when the size changes.
        if (nudge && x.buffer.active.type === "alternate" && x.rows > 2) {
          link.resize(x.cols, x.rows - 1);
          setTimeout(() => link.resize(x.cols, x.rows), 150);
        } else link.resize(x.cols, x.rows);
      }
    });
    const link = new TerminalLink(id, {
      state: setState,
      hello: (h) => {
        taken = h.from;
        oldUntil = h.old_until;
        nudge = h.cut;
        if (h.reset) {
          // After what is still being drawn.
          const begin = later(() => {
            quiet = true;
            x.resize(h.cols, h.rows);
            const waiting = held ?? [];
            held = null;
            for (const [b, done] of waiting) x.write(b, done);
          });
          put("\x1bc", begin);
          held ??= [];
          if (h.before) put(h.before);
        }
        if (h.old_until <= h.from) put("", loud);
      },
      data: (b) => {
        const until = Math.min(b.length, Math.max(0, oldUntil - taken));
        taken += b.length;
        const end = taken;
        const done = () => {
          drawn = end;
          link.drawn(drawn);
        };
        if (!until) {
          if (!live.current.shown) live.current.onNews();
          return put(b, done);
        }
        if (until === b.length) return put(b, () => (done(), end >= oldUntil && loud()));
        put(b.subarray(0, until), loud);
        put(b.subarray(until), done);
      },
      over: (o) => {
        // After what is still being drawn.
        put("", () => {
          if (gone) return;
          const wasLive = !quiet;
          setOver(o);
          if (o.ended) put("\x1b[?25l");
          live.current.onOver(o, wasLive);
        });
      },
    });
    x.onData((d) => {
      if (!quiet) link.type(encoder.encode(change.current(d)));
    });
    x.onBinary((d) => {
      if (!quiet) link.type(Uint8Array.from(d, (c) => c.charCodeAt(0)));
    });
    x.onResize((s) => {
      if (!quiet) link.resize(s.cols, s.rows);
    });
    x.onTitleChange((s) => live.current.onTitle(s));
    x.onBell(() => {
      if (!live.current.shown) live.current.onNews();
    });
    // Programs may put text into the clipboard. Reading it stays forbidden.
    x.parser.registerOscHandler(52, (v) => {
      const b64 = v.slice(v.indexOf(";") + 1);
      if (quiet || b64 === "?") return true;
      try {
        const text = new TextDecoder().decode(Uint8Array.from(atob(b64), (c) => c.charCodeAt(0)));
        copyText(text).then(() => x.focus(), () => {});
      } catch {
        /* not valid base64 */
      }
      return true;
    });
    const copy = () => {
      const s = x.getSelection();
      if (s) copyText(s).then(() => x.focus(), () => {});
    };
    x.attachCustomKeyEventHandler((e) => {
      if (e.ctrlKey && e.shiftKey && !e.altKey && e.code === "KeyC") {
        e.preventDefault();
        if (e.type === "keydown") copy();
        return false;
      }
      // The browser pastes by itself when the terminal leaves the key alone.
      return !(e.ctrlKey && e.shiftKey && !e.altKey && e.code === "KeyV");
    });
    live.current.onHandle({
      type: (s) => {
        if (!quiet) link.type(encoder.encode(s));
      },
      focus: () => x.focus(),
      find: (s, back) => (back ? search.findPrevious(s) : search.findNext(s)),
      clear: () => x.clear(),
      copy,
      paste: (s) => x.paste(s),
      application: () => x.modes.applicationCursorKeysMode,
    });
    const resized = new ResizeObserver(() => doFit());
    resized.observe(box.current!);
    // Letters are measured once, so measure again when the web font has arrived.
    const { font, size } = first;
    void Promise.all(["", "bold "].map((w) => document.fonts.load(`${w}${size}px ${fonts[font]}`))).then(() => {
      if (gone) return;
      x.options.fontFamily = "monospace";
      x.options.fontFamily = fonts[live.current.look.font];
      doFit();
    });
    const { onHandle: tell } = live.current;
    return () => {
      gone = true;
      link.stop();
      resized.disconnect();
      tell(null);
      term.current = null;
      x.dispose();
    };
  }, [id, round, change]);

  useEffect(() => {
    const x = term.current;
    if (!x) return;
    x.options.theme = theme(look);
    x.options.fontSize = look.size;
    x.options.fontFamily = fonts[look.font];
    x.options.cursorStyle = look.shape;
    x.options.cursorBlink = look.blink;
    refit.current();
  }, [look]);

  // Browsers allow only a few pictures drawn by the graphics card, so only the terminal in front gets one.
  useEffect(() => {
    const x = term.current;
    if (!shown || !x) return;
    let gl: WebglAddon | undefined;
    try {
      gl = new WebglAddon();
      gl.onContextLoss(() => gl?.dispose());
      x.loadAddon(gl);
    } catch {
      gl = undefined; // Drawn as ordinary text then.
    }
    refit.current();
    x.focus();
    return () => {
      // Closing the terminal has already removed it.
      if (term.current === x) gl?.dispose();
    };
  }, [shown, round, id]);

  const again = () => {
    setOver(null);
    setState("connecting");
    setRound(round + 1);
  };
  return (
    <div className={cn("ltr absolute inset-0 p-2", !shown && "invisible")} style={{ background: colorsOf(look).background }} aria-hidden={!shown}>
      <div ref={box} className="size-full overflow-hidden" data-terminal={id} data-state={over ? "over" : state} />
      {!over && state === "connecting" && <p className="absolute end-3 top-3 z-20 rounded-md bg-popover px-2.5 py-1 text-xs text-muted-foreground shadow">{t("Connecting")}</p>}
      {over && (
        <div className="absolute inset-x-0 bottom-0 z-20 flex flex-wrap items-center gap-3 border-t bg-popover px-4 py-3 text-sm" dir={rtl ? "rtl" : "ltr"}>
          <p className="min-w-0 flex-1" role="status">
            {over.taken ? t("This terminal is open in another window.") : over.gone ? t("This terminal is closed.") : over.error ? <span dir="auto">{over.error}</span> : t("The terminal has ended. Exit code {n}", { n: over.exit_code ?? "–" })}
          </p>
          {over.taken ? (
            <Button size="sm" onClick={again}>
              {t("Use it here")}
            </Button>
          ) : (
            <>
              <Button size="sm" onClick={onReopen}>
                {t("Open a new one")}
              </Button>
              <Button size="sm" variant="outline" onClick={onClose}>
                {t("Close")}
              </Button>
            </>
          )}
        </div>
      )}
    </div>
  );
}
