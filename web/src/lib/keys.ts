/** A key both ways that remote screens name it: its place on the keyboard, as browsers do, and its X11 keysym. */
export type Key = { code: string; sym: number };

const named: Record<string, number> = {
  Backspace: 0xff08, Tab: 0xff09, Enter: 0xff0d, Escape: 0xff1b, Delete: 0xffff, Home: 0xff50, ArrowLeft: 0xff51, ArrowUp: 0xff52, ArrowRight: 0xff53, ArrowDown: 0xff54, PageUp: 0xff55, PageDown: 0xff56, End: 0xff57, Insert: 0xff63,
  ShiftLeft: 0xffe1, ShiftRight: 0xffe2, ControlLeft: 0xffe3, ControlRight: 0xffe4, AltLeft: 0xffe9, AltRight: 0xffea, MetaLeft: 0xffeb, MetaRight: 0xffec, CapsLock: 0xffe5, ContextMenu: 0xff67, PrintScreen: 0xff61, Space: 0x20,
  ...Object.fromEntries(Array.from({ length: 12 }, (_, i) => [`F${i + 1}`, 0xffbe + i])),
};
/** The US layout, which consoles start with: the key, what it types, and what it types with Shift. */
const typed = new Map<string, { key: Key; shift: boolean }>();
const put = (code: string, low: string, high: string) => {
  typed.set(low, { key: { code, sym: low.charCodeAt(0) }, shift: false });
  typed.set(high, { key: { code, sym: high.charCodeAt(0) }, shift: true });
};
for (const c of "abcdefghijklmnopqrstuvwxyz") put(`Key${c.toUpperCase()}`, c, c.toUpperCase());
[...")!@#$%^&*("].forEach((high, n) => put(`Digit${n}`, String(n), high));
for (const [code, low, high] of [["Minus", "-", "_"], ["Equal", "=", "+"], ["BracketLeft", "[", "{"], ["BracketRight", "]", "}"], ["Backslash", "\\", "|"], ["Semicolon", ";", ":"], ["Quote", "'", '"'], ["Backquote", "`", "~"], ["Comma", ",", "<"], ["Period", ".", ">"], ["Slash", "/", "?"]] as const) put(code, low, high);
typed.set(" ", { key: { code: "Space", sym: 0x20 }, shift: false });

/** A key by its place on the keyboard, such as `Delete`. */
export const keyAt = (code: string): Key => ({ code, sym: named[code] ?? 0 });
/** How a character is typed. One that the US layout does not have gets no place on the keyboard. */
export function keyFor(char: string): { key: Key; shift: boolean } {
  const c = char.codePointAt(0)!;
  return typed.get(char) ?? { key: { code: "", sym: c < 0x100 ? c : 0x1000000 + c }, shift: false };
}
/** The key of a browser's keyboard event, or nothing when the event does not say. */
export function keyOf(e: { code: string; key: string }): Key | null {
  if (!e.code) return named[e.key] ? keyAt(e.key) : null;
  const sym = [...e.key].length === 1 ? keyFor(e.key).key.sym : (named[e.code] ?? named[e.key] ?? 0);
  return { code: e.code, sym };
}
/** Types text key by key, with Shift where it belongs. */
export function typeKeys(text: string, press: (k: Key, down: boolean) => void) {
  const shift = keyAt("ShiftLeft");
  for (const char of text) {
    const x = char === "\n" ? { key: keyAt("Enter"), shift: false } : char === "\t" ? { key: keyAt("Tab"), shift: false } : keyFor(char);
    if (x.shift) press(shift, true);
    press(x.key, true);
    press(x.key, false);
    if (x.shift) press(shift, false);
  }
}
