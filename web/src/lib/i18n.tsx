import { createContext, type ReactNode, useContext, useMemo, useState } from "react";
import { ar } from "@/locales/ar";
import { one } from "@/locales/en";

export type Language = "en" | "ar";
type Vars = Record<string, string | number>;

function fill(text: string, vars?: Vars) {
  return vars ? text.replace(/\{(\w+)\}/g, (m, k: string) => (k in vars ? String(vars[k]) : m)) : text;
}

const Context = createContext<{ language: Language; setLanguage: (l: Language) => void }>({ language: "en", setLanguage: () => {} });

let current: Language = "en";
/** Runs before the pages render, so every text and number they format is in the right language. Safe to repeat. */
function activate(language: Language) {
  current = language;
  document.documentElement.lang = language;
  document.documentElement.dir = language === "ar" ? "rtl" : "ltr";
}
/** English text is the key. The build fails when a text has no Arabic entry. */
export function translate(text: string, vars?: Vars) {
  return fill(current === "ar" ? (ar[text] ?? text) : String(vars?.n) === "1" ? (one[text] ?? text) : text, vars);
}

function store(key: string, value: string) {
  try {
    localStorage.setItem(key, value);
  } catch {
    /* private windows may refuse */
  }
}
export function stored(key: string) {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

export function I18nProvider({ fallback, children }: { fallback: Language; children: ReactNode }) {
  const [chosen, setChosen] = useState(() => stored("language") as Language | null);
  const language = chosen ?? fallback;
  activate(language);
  const value = useMemo(
    () => ({
      language,
      setLanguage: (l: Language) => {
        store("language", l);
        setChosen(l);
      },
    }),
    [language],
  );
  return <Context.Provider value={value}>{children}</Context.Provider>;
}

export function useI18n() {
  const c = useContext(Context);
  return { ...c, t: translate, rtl: c.language === "ar" };
}

export type Theme = "system" | "light" | "dark";
const media = matchMedia("(prefers-color-scheme: dark)");
export function applyTheme(theme: Theme, remember = true) {
  if (remember) store("theme", theme);
  document.documentElement.classList.toggle("dark", theme === "dark" || (theme === "system" && media.matches));
}
media.addEventListener("change", () => {
  const t = (stored("theme") as Theme | null) ?? "system";
  if (t === "system") applyTheme("system", false);
});

/** Names a text that is translated later, where it is shown. */
export const mark = (text: string) => text;
