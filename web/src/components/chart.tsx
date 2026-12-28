import { ChartLine, Table2 } from "lucide-react";
import { type PointerEvent, useLayoutEffect, useRef, useState } from "react";
import { clock, date, number } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { Button } from "./ui/button";
import { Card, CardHeader } from "./ui/card";
import { Table, Td, Th } from "./ui/table";

type Series<P> = { label: string; color: string; value: (p: P) => number | null };

/** The top of an axis with four equal, round steps. */
function niceMax(v: number, whole?: boolean) {
  if (v <= 0) return 4;
  const step = v / 4;
  const p = 10 ** Math.floor(Math.log10(step));
  const nice = ([1, 2, 2.5, 5, 10].find((m) => m * p >= step && !(whole && (m * p) % 1)) ?? 10) * p;
  return 4 * (whole ? Math.max(1, nice) : nice);
}

/** Lines over time with a crosshair, a legend and a table view. Time runs left to right in every language. */
export function TimeChart<P extends { ts: number }>({
  title,
  hint,
  points,
  series,
  format,
  whole,
  empty,
}: {
  title: string;
  hint?: string;
  points: P[];
  series: Series<P>[];
  format: (v: number) => string;
  /** Counts have no fractions, so neither has the axis. */
  whole?: boolean;
  empty?: string;
}) {
  const { t } = useI18n();
  const box = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(0);
  const [at, setAt] = useState<number | null>(null);
  const [table, setTable] = useState(false);
  useLayoutEffect(() => {
    if (!box.current) return;
    const o = new ResizeObserver(([e]) => setWidth(e!.contentRect.width));
    o.observe(box.current);
    return () => o.disconnect();
  }, [table]);

  const height = 200;
  const pad = { l: 52, r: 12, t: 10, b: 24 };
  const w = Math.max(0, width - pad.l - pad.r);
  const h = height - pad.t - pad.b;
  const values = points.flatMap((p) => series.map((s) => s.value(p) ?? 0));
  const top = niceMax(Math.max(0, ...values), whole);
  const x = (i: number) => pad.l + (points.length > 1 ? (i / (points.length - 1)) * w : w / 2);
  const y = (v: number) => pad.t + h - (v / top) * h;
  const span = points.length > 1 ? points[points.length - 1]!.ts - points[0]!.ts : 0;
  const label = (ts: number) => (span > 36 * 3600_000 ? date(ts) : clock(ts));
  const ticks = Math.max(2, Math.min(6, Math.floor(w / 110)));
  const has = points.some((p) => series.some((s) => (s.value(p) ?? 0) > 0));

  // Gaps stay gaps: a time without requests has no latency.
  const path = (s: Series<P>) => {
    let d = "";
    let pen = false;
    points.forEach((p, i) => {
      const v = s.value(p);
      if (v == null) {
        pen = false;
        return;
      }
      d += `${pen ? "L" : "M"}${x(i).toFixed(1)} ${y(v).toFixed(1)}`;
      pen = true;
    });
    return d;
  };
  // A lone point has no line to either side, so it gets a dot.
  const lone = (s: Series<P>) => points.flatMap((p, i) => (s.value(p) != null && [i - 1, i + 1].every((k) => !points[k] || s.value(points[k]) == null) ? [i] : []));
  const move = (e: PointerEvent) => {
    const r = box.current!.getBoundingClientRect();
    const i = Math.round(((e.clientX - r.left - pad.l) / Math.max(1, w)) * (points.length - 1));
    setAt(Math.max(0, Math.min(points.length - 1, i)));
  };
  const hover = at != null ? points[at] : undefined;

  return (
    <Card>
      <CardHeader title={title} hint={hint}>
        {series.length > 1 &&
          series.map((s) => (
            <span key={s.label} className="flex items-center gap-1.5 text-xs text-muted-foreground">
              <span className="h-0.5 w-3.5 rounded" style={{ background: s.color }} /> {s.label}
            </span>
          ))}
        <Button variant="ghost" size="icon-sm" onClick={() => setTable(!table)} aria-label={table ? t("Show as chart") : t("Show as table")} title={table ? t("Show as chart") : t("Show as table")}>
          {table ? <ChartLine /> : <Table2 />}
        </Button>
      </CardHeader>
      {table ? (
        <div className="max-h-[224px] overflow-y-auto pt-2">
          <Table>
            <thead>
              <tr>
                <Th>{t("Time")}</Th>
                {series.map((s) => (
                  <Th key={s.label}>{s.label}</Th>
                ))}
              </tr>
            </thead>
            <tbody>
              {points
                .filter((p) => series.some((s) => s.value(p)))
                .reverse()
                .map((p) => (
                  <tr key={p.ts}>
                    <Td className="tabular-nums">
                      {date(p.ts)} {clock(p.ts)}
                    </Td>
                    {series.map((s) => {
                      const v = s.value(p);
                      return (
                        <Td key={s.label} className="tabular-nums">
                          {v == null ? "–" : format(v)}
                        </Td>
                      );
                    })}
                  </tr>
                ))}
            </tbody>
          </Table>
        </div>
      ) : (
        <div ref={box} dir="ltr" className="relative px-0 pt-2 pb-2">
          {!has && <p className="absolute inset-0 grid place-items-center text-sm text-muted-foreground">{empty ?? t("No requests in this period yet")}</p>}
          {width > 0 && (
            <svg width={width} height={height} role="img" aria-label={title} onPointerMove={has ? move : undefined} onPointerLeave={() => setAt(null)} className="block touch-pan-y">
              {[0, 0.25, 0.5, 0.75, 1].map((f) => (
                <g key={f}>
                  <line x1={pad.l} x2={width - pad.r} y1={y(top * f)} y2={y(top * f)} stroke="var(--grid)" />
                  {has && (
                    <text x={pad.l - 8} y={y(top * f)} dy="0.32em" textAnchor="end" className="fill-muted-foreground text-[11px] tabular-nums">
                      {format(top * f)}
                    </text>
                  )}
                </g>
              ))}
              {Array.from({ length: ticks }, (_, i) => Math.round((i / (ticks - 1)) * (points.length - 1))).map((i, n) => (
                <text key={n} x={x(i)} y={height - 6} textAnchor={n === 0 ? "start" : n === ticks - 1 ? "end" : "middle"} className="fill-muted-foreground text-[11px]">
                  {points[i] && label(points[i].ts)}
                </text>
              ))}
              {has && series.map((s) => <path key={s.label} d={path(s)} fill="none" stroke={s.color} strokeWidth="2" strokeLinejoin="round" strokeLinecap="round" />)}
              {has && series.map((s) => lone(s).map((i) => <circle key={`${s.label}${i}`} cx={x(i)} cy={y(s.value(points[i]!)!)} r="3" fill={s.color} />))}
              {hover && at != null && (
                <g>
                  <line x1={x(at)} x2={x(at)} y1={pad.t} y2={pad.t + h} stroke="var(--muted-foreground)" strokeOpacity="0.5" />
                  {series.map((s) => {
                    const v = s.value(hover);
                    return v == null ? null : <circle key={s.label} cx={x(at)} cy={y(v)} r="4" fill={s.color} stroke="var(--card)" strokeWidth="2" />;
                  })}
                </g>
              )}
            </svg>
          )}
          {hover && at != null && (
            <div
              className="pointer-events-none absolute top-3 z-10 min-w-36 rounded-lg border bg-popover px-3 py-2 text-xs shadow-lg"
              style={x(at) > width / 2 ? { right: width - x(at) + 10 } : { left: x(at) + 10 }}
            >
              <p className="mb-1 text-muted-foreground">
                {date(hover.ts)}, {clock(hover.ts)}
              </p>
              {series.map((s) => {
                const v = s.value(hover);
                return (
                  <p key={s.label} className="flex items-center gap-2">
                    <span className="h-0.5 w-3 rounded" style={{ background: s.color }} />
                    <span className="flex-1 text-muted-foreground">{s.label}</span>
                    <span className="font-medium tabular-nums">{v == null ? "–" : format(v)}</span>
                  </p>
                );
              })}
            </div>
          )}
        </div>
      )}
    </Card>
  );
}

/** A ranked list with bars. The numbers are always written out. */
export function BarList({ items, format = (v) => number(v) }: { items: { label: string; detail?: string; value: number; note?: string }[]; format?: (v: number) => string }) {
  const top = Math.max(1, ...items.map((i) => i.value));
  return (
    <ul className="space-y-2.5 p-4">
      {items.map((i, n) => (
        <li key={n} className="text-sm" title={`${i.label}: ${format(i.value)}`}>
          <div className="flex items-baseline justify-between gap-3">
            <span className="min-w-0 truncate">
              <span className="font-medium">{i.label}</span> {i.detail && <span className="text-muted-foreground">{i.detail}</span>}
            </span>
            <span className="shrink-0 tabular-nums">
              {i.note && <bdi className="me-2 text-xs text-muted-foreground">{i.note}</bdi>}
              <bdi>{format(i.value)}</bdi>
            </span>
          </div>
          <div className="mt-1 h-1.5 rounded-full bg-muted">
            <div className="h-full rounded-full bg-[var(--series-1)]" style={{ width: `${Math.max(1, (i.value / top) * 100)}%` }} />
          </div>
        </li>
      ))}
    </ul>
  );
}
