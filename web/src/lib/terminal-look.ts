import { useSyncExternalStore } from "react";
import { mark, stored } from "./i18n";

export type Scheme = { name: string; background: string; foreground: string; cursor: string; selection: string; ansi: string[] };
/** The 16 colours are in the order of the escape codes: eight normal ones, then eight bright ones. */
const scheme = (name: string, background: string, foreground: string, cursor: string, selection: string, ansi: string): Scheme => ({ name, background, foreground, cursor, selection, ansi: ansi.split(" ").map((c) => `#${c}`) });
export const schemes: Record<string, Scheme> = {
  dark: scheme(mark("Dark"), "#101418", "#e4e7eb", "#e4e7eb", "#3b4d66", "2b3138 e5686b 5fb878 c08a2b 3a6db3 9a6cc4 2b8f98 d5dae1 6b7480 ff8a8c 82d698 f2c261 85b8ff d3abf5 74d3da ffffff"),
  light: scheme(mark("Light"), "#ffffff", "#1f2328", "#1f2328", "#b6d5ff", "24292f cf222e 116329 7a4d00 0969da 8250df 1b7c83 6e7781 57606a a40e26 1a7f37 633c01 218bff a475f9 3192aa 8c959f"),
  green: scheme(mark("Green on black"), "#000000", "#33ff66", "#33ff66", "#115522", "0a0a0a ff5555 33ff66 ccff33 33aaff cc77ff 33ffcc b3ffc6 4d664d ff8080 80ff9f e0ff80 80ccff e0b3ff 99ffe6 ffffff"),
  dracula: scheme("Dracula", "#282a36", "#f8f8f2", "#f8f8f2", "#44475a", "21222c ff5555 50fa7b f1fa8c bd93f9 ff79c6 8be9fd f8f8f2 6272a4 ff6e6e 69ff94 ffffa5 d6acff ff92df a4ffff ffffff"),
  nord: scheme("Nord", "#2e3440", "#d8dee9", "#d8dee9", "#434c5e", "3b4252 bf616a a3be8c ebcb8b 81a1c1 b48ead 88c0d0 e5e9f0 616e88 bf616a a3be8c ebcb8b 81a1c1 b48ead 8fbcbb eceff4"),
  gruvbox: scheme("Gruvbox", "#282828", "#ebdbb2", "#ebdbb2", "#504945", "282828 cc241d 98971a d79921 458588 b16286 689d6a a89984 928374 fb4934 b8bb26 fabd2f 83a598 d3869b 8ec07c ebdbb2"),
  onedark: scheme("One Dark", "#282c34", "#abb2bf", "#528bff", "#3e4451", "3f4451 e06c75 98c379 e5c07b 61afef c678dd 56b6c2 d7dae0 6b7384 ff7b86 b1e18b efb074 67cdff e48bff 63d4e0 ffffff"),
  monokai: scheme("Monokai", "#272822", "#f8f8f2", "#f8f8f0", "#49483e", "272822 f92672 a6e22e f4bf75 66d9ef ae81ff a1efe4 f8f8f2 75715e f92672 a6e22e f4bf75 66d9ef ae81ff a1efe4 f9f8f5"),
  solarized: scheme("Solarized Dark", "#002b36", "#93a1a1", "#93a1a1", "#0d4654", "073642 dc322f 859900 b58900 268bd2 d33682 2aa198 eee8d5 586e75 cb4b16 93a800 cfa100 5aaae0 6c71c4 45c0b6 fdf6e3"),
  solarizedLight: scheme("Solarized Light", "#fdf6e3", "#586e75", "#586e75", "#d9d2bf", "073642 dc322f 859900 b58900 268bd2 d33682 2aa198 93a1a1 657b83 cb4b16 6c7c00 946f00 1f74b0 6c71c4 1d827a 002b36"),
};
export const fonts: Record<string, string> = {
  plex: '"IBM Plex Mono", ui-monospace, monospace',
  system: "ui-monospace, SFMono-Regular, Menlo, Consolas, monospace",
  courier: '"Courier New", Courier, monospace',
};
export const cursors = ["block", "bar", "underline"] as const;

export type Look = {
  scheme: string;
  /** Own colours instead of those of the scheme. */
  background?: string;
  foreground?: string;
  cursor?: string;
  size: number;
  font: string;
  shape: (typeof cursors)[number];
  blink: boolean;
  /** New terminals keep running without a browser. */
  keep: boolean;
};
export const smallest = 8;
export const largest = 40;
const standard: Look = { scheme: "dark", size: 14, font: "plex", shape: "block", blink: true, keep: false };
const color = (v: unknown) => (typeof v === "string" && /^#[0-9a-f]{6}$/i.test(v) ? v : undefined);

function read(): Look {
  let v: Partial<Look> = {};
  try {
    v = JSON.parse(stored("terminal") ?? "{}") ?? {};
  } catch {
    /* an unreadable entry counts as none */
  }
  return {
    scheme: v.scheme && v.scheme in schemes ? v.scheme : standard.scheme,
    background: color(v.background),
    foreground: color(v.foreground),
    cursor: color(v.cursor),
    size: clampSize(Number(v.size) || standard.size),
    font: v.font && v.font in fonts ? v.font : standard.font,
    shape: v.shape && cursors.includes(v.shape) ? v.shape : standard.shape,
    blink: v.blink ?? standard.blink,
    keep: v.keep ?? standard.keep,
  };
}
export const clampSize = (n: number) => Math.min(largest, Math.max(smallest, Math.round(n)));

let now = read();
const listeners = new Set<() => void>();
const tell = () => listeners.forEach((l) => l());
// Other windows of the same browser follow.
window.addEventListener("storage", (e) => {
  if (e.key !== "terminal") return;
  now = read();
  tell();
});
export function setLook(change: Partial<Look>) {
  now = { ...now, ...change };
  try {
    localStorage.setItem("terminal", JSON.stringify(now));
  } catch {
    /* private windows may refuse */
  }
  tell();
}
export const resetLook = () => setLook({ ...standard, background: undefined, foreground: undefined, cursor: undefined, keep: now.keep });
export const useLook = () =>
  useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => now,
  );

export const colorsOf = (l: Look) => {
  const s = schemes[l.scheme]!;
  return { background: l.background ?? s.background, foreground: l.foreground ?? s.foreground, cursor: l.cursor ?? s.cursor };
};
const names = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"];
export function theme(l: Look) {
  const s = schemes[l.scheme]!;
  const c = colorsOf(l);
  const ansi = Object.fromEntries(s.ansi.map((v, i) => [i < 8 ? names[i] : `bright${names[i - 8]![0]!.toUpperCase()}${names[i - 8]!.slice(1)}`, v]));
  return { ...ansi, ...c, cursorAccent: c.background, selectionBackground: s.selection };
}
