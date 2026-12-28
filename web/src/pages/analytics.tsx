import { useState } from "react";
import { BarList, TimeChart } from "@/components/chart";
import { Loaded, Notice, PageHeader } from "@/components/common";
import { Card, CardHeader } from "@/components/ui/card";
import { Select } from "@/components/ui/controls";
import { type Point, type Server, type Summary, useApi } from "@/lib/api";
import { ms, number, percent } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { Stat } from "./overview";

export function Analytics() {
  const { t } = useI18n();
  const [minutes, setMinutes] = useState(1440);
  const [server, setServer] = useState("");
  const q = useApi<any>(`/analytics?minutes=${minutes}&server=${server}`, { every: 10_000, keep: true });
  const servers = useApi<Server[]>("/servers").data ?? [];
  const ranges: [number, string][] = [
    [60, t("1 hour")],
    [360, t("6 hours")],
    [1440, t("24 hours")],
    [10080, t("7 days")],
    [43200, t("30 days")],
  ];
  return (
    <>
      <PageHeader title={t("Analytics")} hint={t("Measured by the hub for every MCP request.")} />
      <div className="mb-4 flex flex-wrap items-center gap-2">
        <div role="group" aria-label={t("Period")} className="flex rounded-lg border bg-card p-0.5">
          {ranges.map(([m, label]) => (
            <button
              key={m}
              type="button"
              aria-pressed={minutes === m}
              onClick={() => setMinutes(m)}
              className={cn("h-8 rounded-md px-3 text-[13px] font-medium outline-none focus-visible:ring-2 focus-visible:ring-ring", minutes === m ? "bg-accent text-accent-foreground" : "text-muted-foreground hover:text-foreground")}
            >
              {label}
            </button>
          ))}
        </div>
        <Select className="w-52" aria-label={t("Server")} value={server} onChange={setServer} options={[{ value: "", label: t("All servers") }, ...servers.map((s) => ({ value: s.id, label: s.name }))]} />
      </div>
      <Loaded query={q}>
        {(d) => {
          const total = d.total as Summary;
          const points = d.points as Point[];
          return (
            <div className={cn("space-y-5", q.isPlaceholderData && "opacity-60")}>
              <Card className="grid grid-cols-2 gap-px overflow-hidden bg-border md:grid-cols-3 xl:grid-cols-6">
                <Stat label={t("Requests")} value={number(total.requests)} />
                <Stat label={t("Success rate")} value={percent(total.requests - total.errors, total.requests)} note={t("{n} failed", { n: number(total.errors) })} />
                <Stat label={t("Average")} value={ms(total.avg_ms)} />
                <Stat label={t("Median")} value={ms(total.p50_ms)} />
                <Stat label="P95" value={ms(total.p95_ms)} />
                <Stat label="P99" value={ms(total.p99_ms)} />
              </Card>
              <div className="grid grid-cols-1 gap-5 lg:grid-cols-2">
                <TimeChart
                  title={t("Requests")}
                  points={points}
                  whole
                  format={(v) => number(v)}
                  series={[
                    { label: t("Succeeded"), color: "var(--series-1)", value: (p) => p.requests - p.errors },
                    { label: t("Failed"), color: "var(--series-2)", value: (p) => p.errors },
                  ]}
                />
                <TimeChart
                  title={t("Response time")}
                  hint={t("Milliseconds")}
                  points={points}
                  format={(v) => number(v, v < 10 ? 1 : 0)}
                  series={[
                    { label: t("Median"), color: "var(--series-1)", value: (p) => p.p50_ms },
                    { label: "P95", color: "var(--series-2)", value: (p) => p.p95_ms },
                    { label: "P99", color: "var(--series-3)", value: (p) => p.p99_ms },
                  ]}
                />
              </div>
              <div className="grid grid-cols-1 items-start gap-5 lg:grid-cols-2">
                <Card>
                  <CardHeader title={t("Most used tools")} hint={t("Requests, with the average response time")} />
                  {d.tools.length ? (
                    <BarList items={d.tools.map((x: any) => ({ label: x.tool ?? "–", detail: x.server, value: x.requests, note: `${ms(x.avg_ms)}${x.errors ? ` · ${t("{n} failed", { n: x.errors })}` : ""}` }))} />
                  ) : (
                    <p className="p-4 text-sm text-muted-foreground">{t("No requests in this period yet")}</p>
                  )}
                </Card>
                <Card>
                  <CardHeader title={t("Servers")} hint={t("Requests, with the average response time")} />
                  {d.servers.length ? (
                    <BarList items={d.servers.map((x: any) => ({ label: x.server ?? "–", value: x.requests, note: `${ms(x.avg_ms)}${x.errors ? ` · ${t("{n} failed", { n: x.errors })}` : ""}` }))} />
                  ) : (
                    <p className="p-4 text-sm text-muted-foreground">{t("No requests in this period yet")}</p>
                  )}
                </Card>
              </div>
              {minutes > d.log_days * 1440 && <Notice>{t("The two lists cover the last {n} days, which is how long single requests are kept. The charts cover the whole period.", { n: d.log_days })}</Notice>}
              {d.dropped > 0 && <Notice tone="warning">{t("{n} requests were counted but not logged, because the log could not keep up.", { n: number(d.dropped) })}</Notice>}
            </div>
          );
        }}
      </Loaded>
    </>
  );
}
