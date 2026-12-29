import { ArrowDown, ArrowUp } from "lucide-react";
import { type ReactNode, useMemo, useState } from "react";
import { Button } from "@/components/ui/button";
import { Table, Td, Th } from "@/components/ui/table";
import { number } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";

export type Column<T> = {
  key: string;
  label: string;
  cell: (r: T) => ReactNode;
  /** What the column sorts by. Without it the column cannot be sorted. */
  sort?: (r: T) => string | number | null | undefined;
  className?: string;
  /** No visible heading, as for buttons. */
  quiet?: boolean;
};

/** A table that sorts by its headings and draws long lists in parts. */
export function DataTable<T>({ rows, columns, id, first, onPick, empty }: { rows: T[]; columns: Column<T>[]; id: (r: T) => string | number; first?: [string, 1 | -1]; onPick?: (r: T) => void; empty?: ReactNode }) {
  const { t } = useI18n();
  const [order, setOrder] = useState<[string, 1 | -1] | undefined>(first);
  const [shown, setShown] = useState(100);
  const sorted = useMemo(() => {
    const by = columns.find((c) => c.key === order?.[0])?.sort;
    if (!by || !order) return rows;
    return rows
      .map((r) => [by(r), r] as const)
      .sort(([a], [b]) => {
        // Unknown values stay at the end, whichever way the list is sorted.
        if (a == null || b == null) return a == null ? (b == null ? 0 : 1) : -1;
        return (typeof a === "number" && typeof b === "number" ? a - b : String(a).localeCompare(String(b), undefined, { numeric: true, sensitivity: "base" })) * order[1];
      })
      .map((x) => x[1]);
  }, [rows, columns, order]);
  if (!rows.length) return <div className="px-4 py-10 text-center text-sm text-muted-foreground">{empty ?? t("Nothing to show")}</div>;
  return (
    <>
      <Table>
        <thead>
          <tr>
            {columns.map((c) => {
              const on = order?.[0] === c.key ? order[1] : 0;
              return (
                <Th key={c.key} className={cn(c.quiet && "sticky end-0 bg-card", c.className)} aria-sort={on ? (on === 1 ? "ascending" : "descending") : undefined}>
                  {c.quiet ? (
                    <span className="sr-only">{c.label}</span>
                  ) : c.sort ? (
                    <button type="button" onClick={() => setOrder([c.key, on === 1 ? -1 : 1])} className="inline-flex items-center gap-1 rounded outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring">
                      {c.label}
                      {on !== 0 && (on === 1 ? <ArrowUp className="size-3" /> : <ArrowDown className="size-3" />)}
                    </button>
                  ) : (
                    c.label
                  )}
                </Th>
              );
            })}
          </tr>
        </thead>
        <tbody>
          {sorted.slice(0, shown).map((r) => (
            <tr key={id(r)} className={cn("hover:bg-muted/40", onPick && "cursor-pointer")} onClick={onPick && ((e) => !(e.target as HTMLElement).closest("button,a,input,[role=menuitem],[role=dialog]") && onPick(r))}>
              {columns.map((c) => (
                <Td key={c.key} className={cn(c.quiet && "sticky end-0 bg-card px-2 [tr:last-child>&]:rounded-ee-xl", c.className)}>
                  {c.cell(r)}
                </Td>
              ))}
            </tr>
          ))}
        </tbody>
      </Table>
      {sorted.length > shown && (
        <div className="flex items-center justify-center gap-3 border-t p-3 text-sm text-muted-foreground">
          {t("{shown} of {total} shown", { shown: number(shown), total: number(sorted.length) })}
          <Button size="sm" variant="outline" onClick={() => setShown(shown + 200)}>
            {t("Show more")}
          </Button>
        </div>
      )}
    </>
  );
}
