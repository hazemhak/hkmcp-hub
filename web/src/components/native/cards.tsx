import { LayoutGrid, List, Monitor, type LucideIcon, ScreenShare, SquareTerminal } from "lucide-react";
import { type ReactNode, useState } from "react";
import { Link } from "react-router";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Tip } from "@/components/ui/controls";
import { stored, useI18n } from "@/lib/i18n";
import { base, type Target } from "@/lib/native";
import { useSession } from "@/lib/session";
import { cn } from "@/lib/utils";

export type View = "list" | "cards";
/** How a list of devices is shown. The browser remembers it for each list. */
export function useView(list: string) {
  const key = `view-${list}`;
  const [view, set] = useState<View>(() => (stored(key) === "cards" ? "cards" : "list"));
  const change = (v: View) => {
    set(v);
    try {
      localStorage.setItem(key, v);
    } catch {
      /* private windows may refuse */
    }
  };
  return [view, change] as const;
}
export function ViewSwitch({ value, onChange }: { value: View; onChange: (v: View) => void }) {
  const { t } = useI18n();
  const all: [View, string, LucideIcon][] = [
    ["list", t("Show as a list"), List],
    ["cards", t("Show as cards"), LayoutGrid],
  ];
  return (
    <div role="group" aria-label={t("View")} className="inline-flex rounded-lg border border-input p-0.5">
      {all.map(([v, label, Icon]) => (
        <Button key={v} size="icon-sm" variant="ghost" aria-label={label} title={label} aria-pressed={value === v} className={cn("size-7 rounded-md", value === v && "bg-accent text-accent-foreground")} onClick={() => onChange(v)}>
          <Icon />
        </Button>
      ))}
    </div>
  );
}

const compare = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" }).compare;
export function DeviceCards<T extends { id: string; name: string }>({ rows, empty, children }: { rows: T[]; empty: string; children: (x: T) => ReactNode }) {
  if (!rows.length) return <div className="px-4 py-10 text-center text-sm text-muted-foreground">{empty}</div>;
  return (
    <ul className="grid gap-4 border-t p-4 sm:grid-cols-2 xl:grid-cols-3">
      {[...rows].sort((a, b) => compare(a.name, b.name)).map((x) => (
        <li key={x.id} className="min-w-0">
          {children(x)}
        </li>
      ))}
    </ul>
  );
}
export function DeviceCard({ label, title, menu, badges, children, actions }: { label: string; title: ReactNode; menu?: ReactNode; badges?: ReactNode; children: ReactNode; actions?: ReactNode }) {
  return (
    <Card role="group" aria-label={label} className="flex h-full flex-col gap-3 p-4">
      <div className="flex items-start justify-between gap-2">
        <div className="min-w-0 break-words">{title}</div>
        {menu}
      </div>
      {badges && <div className="flex flex-wrap items-center gap-2">{badges}</div>}
      {children}
      {actions && <div className="mt-auto flex flex-wrap items-center gap-2 pt-1">{actions}</div>}
    </Card>
  );
}

/** Goes straight to the terminal or the desktop of a machine: an icon in the list, a button on a card. */
export function QuickOpen({ target: x, wide }: { target: Target; wide?: boolean }) {
  const { t } = useI18n();
  const { can } = useSession();
  const all: [string, string, LucideIcon, boolean][] =
    x.manager === "ssh"
      ? [["terminal", t("Terminal"), SquareTerminal, can("admin")]]
      : x.manager === "windows"
        ? [
            ["commands", t("PowerShell"), SquareTerminal, can("operator")],
            ["desktop", t("Remote Desktop"), Monitor, can("admin")],
          ]
        : [];
  const mine = x.enabled ? all.filter((a) => a[3]) : [];
  if (!mine.length) return wide ? null : <span className="text-muted-foreground">–</span>;
  return (
    <span className={cn("flex items-center", wide ? "flex-wrap gap-2" : "gap-1")}>
      {mine.map(([tab, label, Icon]) =>
        wide ? (
          <Button key={tab} asChild size="sm" variant="outline">
            <Link to={`${base[x.manager]}/${x.id}?tab=${tab}`}>
              <Icon /> {label}
            </Link>
          </Button>
        ) : (
          <Tip key={tab} text={label}>
            <Button asChild size="icon-sm" variant="ghost">
              <Link to={`${base[x.manager]}/${x.id}?tab=${tab}`} aria-label={label}>
                <Icon />
              </Link>
            </Button>
          </Tip>
        ),
      )}
    </span>
  );
}
export function LiveButton({ on, wide, onOpen }: { on: boolean; wide?: boolean; onOpen: () => void }) {
  const { t } = useI18n();
  const { can } = useSession();
  if (!can("operator")) return null;
  return wide ? (
    <Button size="sm" variant="outline" disabled={!on} onClick={onOpen}>
      <ScreenShare /> {t("Live view")}
    </Button>
  ) : (
    <Button size="icon-sm" variant="ghost" disabled={!on} aria-label={t("Live view")} title={t("Live view")} onClick={onOpen}>
      <ScreenShare />
    </Button>
  );
}
