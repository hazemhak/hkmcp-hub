// Every t("…") and mark("…") in the code needs an Arabic text with the same {placeholders}.
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const src = fileURLToPath(new URL("../src", import.meta.url));
const files = readdirSync(src, { recursive: true }).filter((f) => /\.tsx?$/.test(f) && !f.includes("locales"));
const used = new Map();
for (const f of files) {
  const code = readFileSync(join(src, f), "utf8");
  for (const m of code.matchAll(/\b(?:t|translate|mark)\(\s*("(?:[^"\\]|\\.)*")/g)) used.set(JSON.parse(m[1]), f);
}
const { ar } = await import(pathToFileURL(join(src, "locales/ar.ts")).href);
const holes = (s) => (s.match(/\{\w+\}/g) ?? []).sort().join();
const missing = [...used].filter(([k]) => !(k in ar));
const wrong = [...used].filter(([k]) => k in ar && holes(k) !== holes(ar[k]));
const unused = Object.keys(ar).filter((k) => !used.has(k));
for (const [k, f] of missing) console.error(`missing: ${JSON.stringify(k)} (${f})`);
for (const [k] of wrong) console.error(`placeholders differ: ${JSON.stringify(k)}`);
for (const k of unused) console.error(`unused: ${JSON.stringify(k)}`);
console.log(`${used.size} texts, ${missing.length} without Arabic`);
process.exit(missing.length || wrong.length || unused.length ? 1 : 0);
