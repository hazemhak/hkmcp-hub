import { useDeferredValue, useMemo, useRef } from "react";
import { cn } from "@/lib/utils";
import { highlight, language } from "./highlight";

const colors = { comment: "text-muted-foreground italic", text: "text-good", number: "text-warning", word: "text-primary font-medium", key: "text-primary", "": "" };
/** Above this size colors would make typing slow. */
const MAX = 200_000;

/** A plain text field with colors behind it. The browser keeps doing the editing, so undo, search and selection work as usual. */
export function CodeEditor({ value, onChange, name, label, readOnly, className }: { value: string; onChange?: (v: string) => void; name: string; label: string; readOnly?: boolean; className?: string }) {
  const back = useRef<HTMLPreElement>(null);
  const lines = useRef<HTMLPreElement>(null);
  const later = useDeferredValue(value);
  const lang = language(name, value);
  const colored = value.length <= MAX && !!lang;
  // While the colors lag behind the typing, the text itself has to be right.
  const tokens = useMemo(() => (colored ? highlight(later, lang) : []), [later, lang, colored]);
  const fresh = colored && later === value;
  const count = useMemo(() => value.split("\n").length, [value]);
  const numbers = useMemo(() => Array.from({ length: Math.min(count, 50_000) }, (_, i) => i + 1).join("\n"), [count]);
  const text = "font-mono text-[13px] leading-5 whitespace-pre [tab-size:4]";
  return (
    <div dir="ltr" className={cn("flex overflow-hidden rounded-lg border bg-card focus-within:border-ring focus-within:ring-2 focus-within:ring-ring/35", className)}>
      <pre ref={lines} aria-hidden className={cn(text, "shrink-0 overflow-hidden border-e bg-muted/50 px-2 py-2 text-end text-muted-foreground select-none")}>
        {numbers}
      </pre>
      <div className="relative min-w-0 flex-1">
        <pre ref={back} aria-hidden className={cn(text, "pointer-events-none absolute inset-0 overflow-hidden px-3 py-2", !fresh && "invisible")}>
          {fresh &&
            tokens.map((k, i) =>
              k.kind ? (
                <span key={i} className={colors[k.kind]}>
                  {k.value}
                </span>
              ) : (
                k.value
              ),
            )}
          {"\n"}
        </pre>
        <textarea
          aria-label={label}
          value={value}
          readOnly={readOnly}
          spellCheck={false}
          autoCapitalize="off"
          autoComplete="off"
          wrap="off"
          onChange={(e) => onChange?.(e.target.value)}
          onScroll={(e) => {
            const { scrollTop, scrollLeft } = e.currentTarget;
            back.current?.scrollTo(scrollLeft, scrollTop);
            lines.current?.scrollTo(0, scrollTop);
          }}
          className={cn(text, "absolute inset-0 size-full resize-none overflow-auto bg-transparent px-3 py-2 caret-foreground outline-none", fresh && "text-transparent")}
        />
      </div>
    </div>
  );
}
