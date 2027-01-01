import { ArrowUpRight, CircleCheck, CircleX, Plug, Store } from "lucide-react";
import type { ReactNode } from "react";
import { Link } from "react-router";
import { TimeChart } from "@/components/chart";
import { CopyButton, Empty, Loaded, PageHeader, Time } from "@/components/common";
import { AccessNotice, type Changed } from "@/components/native/access";
import { Button } from "@/components/ui/button";
import { Card, CardHeader } from "@/components/ui/card";
import { type Group, type Point, useApi } from "@/lib/api";
import { bytes, duration, ms, number, percent } from "@/lib/format";
import { mark, useI18n } from "@/lib/i18n";
import { actionText } from "@/lib/labels";
import { useSession } from "@/lib/session";
import { cn } from "@/lib/utils";

export function Stat({ label, value, note, to }: { label: string; value: ReactNode; note?: ReactNode; to?: string }) {
  const body = (
    <>
      <p className="flex items-center justify-between text-[13px] text-muted-foreground">
        {label} {to && <ArrowUpRight className="size-3.5 opacity-0 transition-opacity group-hover:opacity-100 rtl:-scale-x-100" />}
      </p>
      <p className="mt-1 text-2xl font-semibold tracking-tight tabular-nums">{value}</p>
      {note && <p className="mt-0.5 text-[13px] text-muted-foreground">{note}</p>}
    </>
  );
  const cls = "group block bg-card p-4 outline-none";
  return to ? (
    <Link to={to} className={cn(cls, "hover:bg-accent/60 focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset")}>
      {body}
    </Link>
  ) : (
    <div className={cls}>{body}</div>
  );
}

const parts = [
  ["online", mark("Online"), "var(--good-mark)"],
  ["sleeping", mark("Sleeping"), "var(--series-1)"],
  ["connecting", mark("Connecting"), "var(--warning-mark)"],
  ["error", mark("Error"), "var(--critical-mark)"],
  ["disabled", mark("Off"), "var(--input)"],
] as const;

function Meter({ label, value, share }: { label: string; value: string; share: number }) {
  return (
    <div>
      <div className="flex justify-between text-sm">
        <span className="text-muted-foreground">{label}</span>
        <span className="tabular-nums">{value}</span>
      </div>
      <div className="mt-1.5 h-1.5 overflow-hidden rounded-full bg-muted">
        <div className="h-full rounded-full bg-[var(--series-1)]" style={{ width: `${Math.min(100, Math.max(0, share * 100))}%` }} />
      </div>
    </div>
  );
}

export function Overview() {
  const { t } = useI18n();
  const { can } = useSession();
  const q = useApi<any>("/overview", { every: 5000 });
  const main = useApi<Group[]>("/groups").data?.find((g) => g.slug === "");
  const changed = useApi<{ notice: Changed | null }>(can("admin") ? "/devices" : null).data?.notice;
  return (
    <>
      <PageHeader title={t("Overview")}>
        {main && (
          <div className="flex items-center gap-1 rounded-lg border bg-card ps-3">
            <span className="ltr max-w-[60vw] truncate font-mono text-[13px]">{main.url}</span>
            <CopyButton text={main.url} />
          </div>
        )}
      </PageHeader>
      <Loaded query={q}>
        {(o) => {
          const day = o.last_24h as Point;
          const points = o.points as Point[];
          return (
            <div className="space-y-5">
              {changed && (
                <AccessNotice notice={changed}>
                  <Button asChild size="sm">
                    <Link to="/devices">{t("Device Access")}</Link>
                  </Button>
                </AccessNotice>
              )}
              {o.servers === 0 && (
                <Card>
                  <Empty icon={Plug} title={t("No servers yet")}>
                    <p>{t("Install one from the marketplace, or add your own. Every tool then appears at the address above.")}</p>
                    {can("admin") && (
                      <div className="flex flex-wrap justify-center gap-2">
                        <Button asChild>
                          <Link to="/marketplace">
                            <Store /> {t("Open the marketplace")}
                          </Link>
                        </Button>
                        <Button asChild variant="outline">
                          <Link to="/servers?new=1">{t("Add a server")}</Link>
                        </Button>
                      </div>
                    )}
                  </Empty>
                </Card>
              )}
              <Card className="overflow-hidden">
                <div className="p-4">
                  <div className="flex flex-wrap items-baseline justify-between gap-2">
                    <Link to="/servers" className="text-sm font-semibold underline-offset-4 hover:underline">
                      {t("{n} servers", { n: o.servers })}
                    </Link>
                    <ul className="flex flex-wrap gap-x-4 gap-y-1 text-[13px]">
                      {parts.map(([k, label, color]) => (
                        <li key={k} className={cn("flex items-center gap-1.5", !o.states[k] && "text-muted-foreground")}>
                          <span className="size-2 rounded-full" style={{ background: color }} /> {t(label)} <span className="font-medium tabular-nums">{o.states[k]}</span>
                        </li>
                      ))}
                    </ul>
                  </div>
                  <div className="mt-3 flex h-2 gap-0.5 overflow-hidden rounded-full bg-muted" aria-hidden>
                    {parts.map(([k, , color]) => o.states[k] > 0 && <div key={k} style={{ flexGrow: o.states[k], background: color }} />)}
                  </div>
                </div>
                <div className="grid grid-cols-2 gap-px border-t bg-border md:grid-cols-4">
                  <Stat label={t("Installed MCPs")} value={number(o.installed)} note={t("{n} in the catalog", { n: number(o.catalog) })} to="/installed" />
                  <Stat label={t("Available tools")} value={number(o.tools_enabled)} note={o.tools > o.tools_enabled ? t("{n} discovered", { n: number(o.tools) }) : undefined} to="/tools" />
                  <Stat label={t("Active connections")} value={number(o.sessions)} note={t("{n} requests running", { n: o.in_flight })} to="/connections" />
                  <Stat label={t("Requests per minute")} value={number(o.requests_per_minute)} note={t("{n} in 24 hours", { n: number(day.requests) })} to="/analytics" />
                  <Stat label={t("Average response")} value={ms(day.avg_ms)} note={t("last 24 hours")} />
                  <Stat label={t("P95 response")} value={ms(day.p95_ms)} note={t("last 24 hours")} />
                  <Stat label={t("P99 response")} value={ms(day.p99_ms)} note={t("last 24 hours")} />
                  <Stat label={t("Success rate")} value={percent(day.requests - day.errors, day.requests)} note={t("{n} failed", { n: number(day.errors) })} to="/logs?tab=requests&failed=1" />
                </div>
              </Card>

              <div className="grid grid-cols-1 gap-5 lg:grid-cols-2">
                <TimeChart
                  title={t("Response time")}
                  hint={t("Milliseconds, last 24 hours")}
                  points={points}
                  format={(v) => number(v, v < 10 ? 1 : 0)}
                  series={[
                    { label: t("Median"), color: "var(--series-1)", value: (p) => p.p50_ms },
                    { label: "P95", color: "var(--series-2)", value: (p) => p.p95_ms },
                  ]}
                />
                <TimeChart
                  title={t("Requests")}
                  hint={t("Per 15 minutes, last 24 hours")}
                  points={points}
                  whole
                  format={(v) => number(v)}
                  series={[
                    { label: t("Succeeded"), color: "var(--series-1)", value: (p) => p.requests - p.errors },
                    { label: t("Failed"), color: "var(--series-2)", value: (p) => p.errors },
                  ]}
                />
              </div>

              <div className="grid grid-cols-1 gap-5 lg:grid-cols-3">
                {can("operator") && (
                  <Card className="lg:col-span-2">
                    <CardHeader title={t("Recent activity")}>
                      {can("admin") && (
                        <Button asChild variant="link">
                          <Link to="/logs?tab=audit">{t("Audit log")}</Link>
                        </Button>
                      )}
                    </CardHeader>
                    <ul className="p-2">
                      {o.activity.map((a: any, i: number) => (
                        <li key={i} className="flex items-start gap-3 px-2 py-1.5 text-sm">
                          {a.ok ? <CircleCheck className="mt-0.5 size-4 shrink-0 text-muted-foreground" /> : <CircleX className="mt-0.5 size-4 shrink-0 text-destructive" aria-label={t("Failed")} />}
                          <span className="min-w-0 flex-1">
                            <span className="font-medium">{a.user ?? t("Hub")}</span> {actionText(a.action)} <span className="line-clamp-1 text-muted-foreground">{a.detail}</span>
                          </span>
                          <Time at={a.ts} className="shrink-0 text-xs text-muted-foreground" />
                        </li>
                      ))}
                    </ul>
                  </Card>
                )}
                <div className="space-y-5">
                  <Card>
                    <CardHeader title={t("Hub health")} />
                    <div className="space-y-4 p-4">
                      <Meter label={t("Processor, this hub")} value={`${number(o.system.hub_cpu_percent, 1)}%`} share={o.system.hub_cpu_percent / 100} />
                      <Meter label={t("Memory, this hub")} value={bytes(o.system.hub_memory)} share={o.system.hub_memory / (o.system.system_memory_total || 1)} />
                      <Meter label={t("Processor, whole machine")} value={`${number(o.system.system_cpu_percent, 1)}%`} share={o.system.system_cpu_percent / 100} />
                      <Meter
                        label={t("Memory, whole machine")}
                        value={`${bytes(o.system.system_memory_used)} / ${bytes(o.system.system_memory_total)}`}
                        share={o.system.system_memory_used / (o.system.system_memory_total || 1)}
                      />
                      <p className="flex justify-between text-sm">
                        <span className="text-muted-foreground">{t("Running for")}</span> <span>{duration(o.uptime_ms)}</span>
                      </p>
                    </div>
                  </Card>
                  <Card>
                    <CardHeader title={t("Available Updates")} />
                    <div className="p-4 text-sm">
                      {o.hub_update && (
                        <Link to="/system" className="mb-2 block font-medium text-primary underline-offset-4 hover:underline">
                          {t("HKMCP Hub {v} is available", { v: o.hub_update })}
                        </Link>
                      )}
                      {o.updates.length === 0 && !o.hub_update && <p className="text-muted-foreground">{t("Everything is up to date")}</p>}
                      <ul className="space-y-1.5">
                        {o.updates.slice(0, 5).map((u: any) => (
                          <li key={u.server_id}>
                            <Link to="/updates" className="flex justify-between gap-3 underline-offset-4 hover:underline">
                              <span className="truncate">{u.server}</span>
                              <span className="ltr shrink-0 text-muted-foreground">
                                {u.installed} → {u.latest}
                              </span>
                            </Link>
                          </li>
                        ))}
                      </ul>
                    </div>
                  </Card>
                </div>
              </div>
            </div>
          );
        }}
      </Loaded>
    </>
  );
}
