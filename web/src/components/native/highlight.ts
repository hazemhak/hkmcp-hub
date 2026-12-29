/** A small highlighter for the text editor: comments, texts, numbers, keywords and keys. It never changes the text. */
type Token = { kind: "comment" | "text" | "number" | "word" | "key" | ""; value: string };
type Lang = { comment?: string; words?: string; key?: string; loose?: boolean };

const script = "if then else elif fi for while until do done case esac in function return exit break continue local export readonly set unset source echo true false";
const cLike = "const let var function return if else for while do switch case break continue new class extends import export from default try catch finally throw async await typeof instanceof in of void null undefined true false this super static public private protected interface type enum struct impl fn mut pub use mod match loop trait where self Self crate move ref as dyn unsafe package func go defer chan map range int long float double bool boolean char string namespace using include define";
const hash = String.raw`#[^\n]*`;
const slash = String.raw`\/\/[^\n]*|\/\*[\s\S]*?(?:\*\/|$)`;
const langs: Record<string, Lang> = {
  sh: { comment: String.raw`(?<=^|\s)#[^\n]*`, words: script },
  ps1: { comment: String.raw`<#[\s\S]*?(?:#>|$)|#[^\n]*`, words: "if else elseif for foreach while do until switch function param return break continue try catch finally throw trap begin process end in filter class enum using exit", key: String.raw`\$[\w:]+` },
  py: { comment: hash, words: "def class return if elif else for while in not and or is None True False import from as with try except finally raise lambda yield pass break continue global nonlocal async await del assert" },
  c: { comment: slash, words: cLike },
  json: { key: String.raw`"(?:[^"\\\n]|\\.)*"(?=\s*:)`, words: "true false null", comment: slash },
  yaml: { comment: String.raw`(?<=^|\s)#[^\n]*`, key: String.raw`(?<=^|\n)[ \t-]*[\w."'/-]+(?=\s*:(?:\s|$))`, words: "true false null yes no on off" },
  ini: { comment: String.raw`(?<=^|\n)[ \t]*[#;][^\n]*`, key: String.raw`(?<=^|\n)[ \t]*(?:\[[^\]\n]*\]|[\w.-]+(?=\s*=))`, words: "true false yes no on off", loose: true },
  sql: { comment: String.raw`--[^\n]*|\/\*[\s\S]*?(?:\*\/|$)`, words: "select from where insert into values update set delete create table index view drop alter add join left right inner outer on as and or not null is in like order by group having limit offset union distinct primary key references default begin commit rollback SELECT FROM WHERE INSERT INTO VALUES UPDATE SET DELETE CREATE TABLE INDEX VIEW DROP ALTER ADD JOIN LEFT RIGHT INNER OUTER ON AS AND OR NOT NULL IS IN LIKE ORDER BY GROUP HAVING LIMIT OFFSET UNION DISTINCT PRIMARY KEY REFERENCES DEFAULT BEGIN COMMIT ROLLBACK" },
  xml: { comment: String.raw`<!--[\s\S]*?(?:-->|$)`, key: String.raw`<\/?[\w:.-]+|\/?>` },
  css: { comment: String.raw`\/\*[\s\S]*?(?:\*\/|$)`, key: String.raw`[\w-]+(?=\s*:)` },
  bat: { comment: String.raw`(?<=^|\n)\s*(?:rem\b|::)[^\n]*`, words: "if else for in do goto call set echo exit not exist off on", key: String.raw`%[\w~]+%?` },
};
const byEnding: Record<string, string> = {
  sh: "sh", bash: "sh", zsh: "sh", profile: "sh", bashrc: "sh", ps1: "ps1", psm1: "ps1", psd1: "ps1", py: "py", rb: "py", js: "c", mjs: "c", cjs: "c", jsx: "c", ts: "c", tsx: "c", rs: "c", go: "c", c: "c", h: "c", cpp: "c", cs: "c", java: "c", kt: "c", php: "c", json: "json", jsonc: "json", yaml: "yaml", yml: "yaml",
  ini: "ini", conf: "ini", cfg: "ini", toml: "ini", env: "ini", service: "ini", timer: "ini", socket: "ini", properties: "ini", desktop: "ini", reg: "ini", sql: "sql", xml: "xml", html: "xml", htm: "xml", svg: "xml", config: "xml", csproj: "xml", css: "css", scss: "css", bat: "bat", cmd: "bat",
};

export function language(name: string, text = ""): string {
  const n = name.toLowerCase();
  if (n === "dockerfile" || n === "makefile") return "sh";
  const known = byEnding[n.slice(n.lastIndexOf(".") + 1)];
  if (known) return known;
  const first = text.slice(0, 80);
  if (/^#!.*\b(ba|z|da)?sh\b/.test(first)) return "sh";
  if (/^#!.*python/.test(first)) return "py";
  return "";
}

const made = new Map<string, RegExp>();
function pattern(lang: string) {
  let r = made.get(lang);
  if (!r) {
    const l = langs[lang]!;
    const parts = [
      l.comment && `(?<comment>${l.comment})`,
      l.key && `(?<key>${l.key})`,
      // Settings files use single quotes as apostrophes too often.
      `(?<text>"(?:[^"\\\\\\n]|\\\\.)*"${l.loose ? "" : "|'(?:[^'\\\\\\n]|\\\\.)*'"}${lang === "c" ? "|`(?:[^`\\\\]|\\\\.)*`" : ""})`,
      l.words && `(?<word>\\b(?:${l.words.split(" ").join("|")})\\b)`,
      `(?<number>\\b(?:0x[\\da-fA-F]+|\\d+(?:\\.\\d+)?)\\b)`,
    ];
    r = new RegExp(parts.filter(Boolean).join("|"), "g");
    made.set(lang, r);
  }
  return r;
}

export function highlight(text: string, lang: string): Token[] {
  if (!langs[lang]) return [{ kind: "", value: text }];
  const out: Token[] = [];
  let at = 0;
  for (const m of text.matchAll(pattern(lang))) {
    if (!m[0]) continue;
    if (m.index > at) out.push({ kind: "", value: text.slice(at, m.index) });
    const kind = Object.entries(m.groups!).find(([, v]) => v !== undefined)![0] as Token["kind"];
    out.push({ kind, value: m[0] });
    at = m.index + m[0].length;
  }
  if (at < text.length) out.push({ kind: "", value: text.slice(at) });
  return out;
}
