import { type LucideIcon, Route, Search, ServerCog, Store, Wrench } from "lucide-react";
import { Dialog as D } from "radix-ui";
import { useDeferredValue, useState } from "react";
import { useNavigate } from "react-router";
import { useApi } from "@/lib/api";
import { mark, useI18n } from "@/lib/i18n";
import { useSession } from "@/lib/session";
import { cn } from "@/lib/utils";
import { pages } from "./layout";

type Hit = { kind: "page" | "server" | "tool" | "group" | "catalog"; title: string; detail: string; id: string; registry?: string };
const kinds: Record<Exclude<Hit["kind"], "page">, [string, LucideIcon]> = {
  server: [mark("Server"), ServerCog],
  tool: [mark("Tool"), Wrench],
  group: [mark("Endpoint"), Route],
  catalog: [mark("Marketplace"), Store],
};
const target = (h: Hit) =>
  ({
    page: h.id,
    server: `/servers/${h.id}`,
    tool: `/tools?q=${encodeURIComponent(h.title)}`,
    group: `/endpoints?open=${h.id}`,
    catalog: `/marketplace?registry=${encodeURIComponent(h.registry ?? "")}&entry=${encodeURIComponent(h.id)}`,
  })[h.kind];

export function GlobalSearch({ open, onOpenChange }: { open: boolean; onOpenChange: (o: boolean) => void }) {
  const { t } = useI18n();
  const { can } = useSession();
  const go = useNavigate();
  const [text, setText] = useState("");
  const [at, setAt] = useState(0);
  const q = useDeferredValue(text.trim());
  const found = useApi<Hit[]>(open && q ? `/search?q=${encodeURIComponent(q)}` : null, { keep: true });
  const own: Hit[] = pages
    .flatMap((g) => g.items)
    .filter((p) => (!p.role || can(p.role)) && (!q || t(p.label).toLowerCase().includes(q.toLowerCase())))
    .map((p) => ({ kind: "page", title: t(p.label), detail: "", id: p.to }));
  const hits = q ? [...own, ...(found.data ?? [])] : own;
  const index = Math.min(at, Math.max(0, hits.length - 1));
  const pick = (h: Hit | undefined) => {
    if (!h) return;
    onOpenChange(false);
    setText("");
    void go(target(h));
  };
  return (
    <D.Root open={open} onOpenChange={onOpenChange}>
      <D.Portal>
        <D.Overlay className="fixed inset-0 z-50 bg-black/45" />
        <D.Content aria-describedby={undefined} className="fixed start-1/2 top-[12vh] z-50 w-[calc(100vw-2rem)] max-w-xl -translate-x-1/2 overflow-hidden rounded-xl border bg-popover shadow-xl outline-none rtl:translate-x-1/2">
          <D.Title className="sr-only">{t("Search")}</D.Title>
          <div className="flex items-center gap-3 border-b px-4">
            <Search className="size-4 text-muted-foreground" />
            <input
              value={text}
              onChange={(e) => {
                setText(e.target.value);
                setAt(0);
              }}
              onKeyDown={(e) => {
                if (e.key === "ArrowDown") setAt(Math.min(hits.length - 1, index + 1));
                else if (e.key === "ArrowUp") setAt(Math.max(0, index - 1));
                else if (e.key === "Enter") pick(hits[index]);
                else return;
                e.preventDefault();
              }}
              placeholder={t("Search servers, tools and the marketplace")}
              aria-label={t("Search")}
              className="h-12 flex-1 bg-transparent text-sm outline-none"
            />
          </div>
          <ul className="max-h-[52vh] overflow-y-auto p-1.5" role="listbox" aria-label={t("Results")}>
            {hits.map((h, i) => {
              const [label, Icon] = h.kind === "page" ? [t("Page"), Search] : [t(kinds[h.kind][0]), kinds[h.kind][1]];
              return (
                <li key={`${h.kind}${h.id}${h.title}`} role="option" aria-selected={i === index}>
                  <button type="button" onMouseMove={() => setAt(i)} onClick={() => pick(h)} className={cn("flex w-full items-center gap-3 rounded-lg px-3 py-2 text-start text-sm", i === index && "bg-accent text-accent-foreground")}>
                    <Icon className="size-4 shrink-0 text-muted-foreground" />
                    <span className="min-w-0 flex-1 truncate">
                      {h.title} {h.detail && <span className="text-muted-foreground">{h.detail}</span>}
                    </span>
                    <span className="text-xs text-muted-foreground">{label}</span>
                  </button>
                </li>
              );
            })}
            {!hits.length && <li className="px-3 py-8 text-center text-sm text-muted-foreground">{found.isFetching ? t("Searching…") : t("Nothing found for “{q}”", { q })}</li>}
          </ul>
        </D.Content>
      </D.Portal>
    </D.Root>
  );
}
