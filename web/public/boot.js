// Runs before the first paint, so the page never flashes in the wrong theme or direction.
(() => {
  const get = (k) => { try { return localStorage.getItem(k); } catch { return null; } };
  const theme = get("theme");
  const dark = theme === "dark" || ((!theme || theme === "system") && matchMedia("(prefers-color-scheme: dark)").matches);
  const root = document.documentElement;
  root.classList.toggle("dark", dark);
  const lang = get("language");
  if (lang === "ar") { root.lang = "ar"; root.dir = "rtl"; }
})();
