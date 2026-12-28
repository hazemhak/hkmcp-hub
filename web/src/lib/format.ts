import { useSyncExternalStore } from "react";
import { type Language, translate as t } from "./i18n";

/** Latin digits in both languages, so numbers match logs, addresses and code. */
const locale = () => ((document.documentElement.lang as Language) === "ar" ? "ar-u-nu-latn" : "en-GB");

export const number = (n: number, digits = 0) => new Intl.NumberFormat(locale(), { maximumFractionDigits: digits }).format(n);
export const percent = (part: number, whole: number) => (whole ? new Intl.NumberFormat(locale(), { style: "percent", maximumFractionDigits: 1 }).format(part / whole) : "–");
/** Keeps "12 ms" in this order inside right-to-left text. */
const unit = (n: string, u: string) => `\u2066${n} ${u}\u2069`;
export function ms(v: number | null | undefined) {
  if (v == null) return "–";
  if (v < 1) return unit(number(v, 2), "ms");
  if (v < 1000) return unit(number(v, v < 10 ? 1 : 0), "ms");
  return unit(number(v / 1000, 1), "s");
}
export function bytes(n: number) {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  while (n >= 1024 && i < units.length - 1) {
    n /= 1024;
    i++;
  }
  return unit(number(n, i > 1 ? 1 : 0), units[i]!);
}
export const dateTime = (v: number | string) => new Intl.DateTimeFormat(locale(), { dateStyle: "medium", timeStyle: "short", hourCycle: "h23" }).format(new Date(v));
export const date = (v: number | string) => new Intl.DateTimeFormat(locale(), { dateStyle: "medium" }).format(new Date(v));
export const clock = (v: number, seconds = false) => new Intl.DateTimeFormat(locale(), { hour: "2-digit", minute: "2-digit", second: seconds ? "2-digit" : undefined, hourCycle: "h23" }).format(new Date(v));

export function ago(v: number | string | null | undefined) {
  if (v == null) return t("never");
  const s = (new Date(v).getTime() - Date.now()) / 1000;
  const f = new Intl.RelativeTimeFormat(locale(), { numeric: "auto" });
  const a = Math.abs(s);
  if (a < 45) return t("just now");
  if (a < 3600) return f.format(Math.round(s / 60), "minute");
  if (a < 86400) return f.format(Math.round(s / 3600), "hour");
  if (a < 86400 * 45) return f.format(Math.round(s / 86400), "day");
  return date(v);
}
export function duration(millis: number) {
  const m = Math.floor(millis / 60000);
  if (m < 1) return t("{n} s", { n: Math.floor(millis / 1000) });
  if (m < 60) return t("{n} min", { n: m });
  const h = Math.floor(m / 60);
  if (h < 24) return t("{h} h {m} min", { h, m: m % 60 });
  return t("{d} d {h} h", { d: Math.floor(h / 24), h: h % 24 });
}

let now = Date.now();
const listeners = new Set<() => void>();
setInterval(() => {
  now = Date.now();
  listeners.forEach((l) => l());
}, 1000);
/** Ticks once a second, for countdowns. */
export function useNow() {
  return useSyncExternalStore(
    (l) => {
      listeners.add(l);
      return () => listeners.delete(l);
    },
    () => now,
  );
}

/** "Chrome on Windows" from a browser's long identification. */
export function browser(ua: string | null | undefined) {
  if (!ua) return "–";
  const name = [["Edg/", "Edge"], ["OPR/", "Opera"], ["Firefox/", "Firefox"], ["Chrome/", "Chrome"], ["Safari/", "Safari"]].find(([k]) => ua.includes(k!))?.[1];
  const os = [["iPhone", "iPhone"], ["iPad", "iPad"], ["Android", "Android"], ["Windows", "Windows"], ["Mac OS", "macOS"], ["Linux", "Linux"]].find(([k]) => ua.includes(k!))?.[1];
  return name ? [name, os].filter(Boolean).join(" · ") : ua;
}
