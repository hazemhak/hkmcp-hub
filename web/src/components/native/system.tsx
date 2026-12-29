import { Notice, Time } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardHeader } from "@/components/ui/card";
import { bytes, dateTime, duration, number } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { type Status, type Target, useCatalog, useOp } from "@/lib/native";
import { DataTable } from "./data-table";
import { Facts, FromServer, Meter, used } from "./shared";
import { SystemFacts } from "./system-facts";

type Net = { name: string; description?: string; up?: boolean; speed?: number; mac?: string; addresses: string[]; gateways?: string[]; dns?: string[]; received?: number; sent?: number };

/** Hardware, load, disks and network of one machine. */
export function SystemInformation({ target }: { target: Target }) {
  const { t } = useI18n();
  const win = target.manager === "windows";
  const every = (useCatalog().data?.refresh_secs ?? 15) * 1000;
  const status = useOp<Status>(`${target.manager}_system_status`, target.id, {}, { every });
  // Hardware rarely changes, so what is known is shown until somebody asks again.
  const info = useOp<{ server?: Record<string, any>; computer?: Record<string, any> }>(win ? "windows_computer_info" : "ssh_server_info", target.id, {}, { manual: !!target.facts });
  const gpu = useOp<{ gpus: { name: string; driver?: string; resolution?: string | null }[] }>("windows_gpu_info", win ? target.id : null);
  const net = useOp<{ adapters?: Net[]; interfaces?: Net[]; dns?: string[]; gateways?: string[] }>(win ? "windows_network_info" : "ssh_network_status", target.id);
  return (
    <div className="space-y-4">
      <FromServer query={status} rows={2}>
        {(s) => (
          <>
            {s.reboot?.pending && (
              <Notice tone="warning">
                {t("The system waits for a restart.")} <span dir="auto">{s.reboot.reasons?.join(". ")}</span>
              </Notice>
            )}
            <div className="grid gap-3 sm:grid-cols-3">
              <Card className="space-y-2 p-4">
                <p className="text-[13px] text-muted-foreground">{t("CPU")}</p>
                <Meter wide label={t("CPU")} value={s.cpu?.percent} />
                <p className="text-xs text-muted-foreground">{s.cpu?.load?.length ? t("Load {n}", { n: s.cpu.load.map((x) => number(x, 2)).join(" · ") }) : s.cpu?.threads ? t("{n} logical processors", { n: s.cpu.threads }) : ""}</p>
              </Card>
              <Card className="space-y-2 p-4">
                <p className="text-[13px] text-muted-foreground">{t("RAM")}</p>
                <Meter wide label={t("RAM")} value={s.memory?.percent} />
                <p className="text-xs text-muted-foreground">
                  {used(s.memory?.used, s.memory?.total)}
                  {s.memory?.available != null && ` · ${t("{size} available", { size: bytes(s.memory.available) })}`}
                </p>
              </Card>
              <Card className="space-y-2 p-4">
                <p className="text-[13px] text-muted-foreground">{t("Uptime")}</p>
                <p className="text-lg leading-tight font-semibold">{s.uptime ? duration(s.uptime.seconds * 1000) : "–"}</p>
                <p className="text-xs text-muted-foreground">
                  {s.uptime && t("Started {when}", { when: dateTime(s.uptime.booted_at) })}
                  {s.user && ` · ${t("Signed in: {name}", { name: s.user })}`}
                </p>
              </Card>
            </div>
          </>
        )}
      </FromServer>
      <Card>
        <CardHeader title={t("System")} className="pb-4">
          <Button size="sm" variant="outline" busy={info.isFetching} onClick={() => void info.refetch()}>
            {t("Detect again")}
          </Button>
        </CardHeader>
        <FromServer query={{ ...info, data: info.data?.server ?? info.data?.computer ?? target.facts ?? undefined }}>
          {(f) => (
            <div className="space-y-4 px-4 pb-4">
              <SystemFacts manager={target.manager} facts={f} />
              {gpu.data && gpu.data.gpus.length > 0 && <Facts items={gpu.data.gpus.map((g, i) => [i ? t("Graphics {n}", { n: i + 1 }) : t("Graphics"), [g.name, g.driver && t("driver {v}", { v: g.driver }), g.resolution].filter(Boolean).join(" · ")])} />}
            </div>
          )}
        </FromServer>
      </Card>
      {status.data?.disks && (
        <Card>
          <CardHeader title={t("Disks")} className="pb-3" />
          <DataTable
            rows={status.data.disks}
            id={(d) => d.mount}
            first={["mount", 1]}
            columns={[
              {
                key: "mount",
                label: win ? t("Drive") : t("Mounted at"),
                sort: (d) => d.mount,
                cell: (d) => (
                  <span className="ltr font-mono text-[13px]">
                    {d.mount} {d.label && <span className="font-sans text-muted-foreground">{d.label}</span>}
                  </span>
                ),
              },
              { key: "used", label: t("Used"), sort: (d) => d.percent, cell: (d) => <Meter label={d.mount} value={d.percent} /> },
              { key: "free", label: t("Free"), sort: (d) => d.available, cell: (d) => <span className="whitespace-nowrap">{bytes(d.available)}</span> },
              { key: "total", label: t("Capacity"), sort: (d) => d.total, cell: (d) => <span className="whitespace-nowrap">{bytes(d.total)}</span> },
              { key: "kind", label: win ? t("Format") : t("Device"), className: "max-md:hidden", cell: (d) => <span className="ltr text-[13px]">{d.format ?? d.device ?? "–"}</span> },
            ]}
          />
        </Card>
      )}
      <Card>
        <CardHeader title={t("Network")} className="pb-3" />
        <FromServer query={net}>
          {(n) => (
            <>
              <DataTable
                rows={n.adapters ?? n.interfaces ?? []}
                id={(a) => a.name}
                columns={[
                  {
                    key: "name",
                    label: t("Adapter"),
                    sort: (a) => a.name,
                    cell: (a) => (
                      <div className="min-w-32">
                        <span className="ltr">{a.name}</span> {a.up !== undefined && <Badge tone={a.up ? "good" : "neutral"}>{a.up ? t("Up") : t("Down")}</Badge>}
                        {a.description && <p className="text-xs text-muted-foreground" dir="auto">{a.description}</p>}
                      </div>
                    ),
                  },
                  { key: "ip", label: t("IP addresses"), cell: (a) => <span className="ltr block font-mono text-[13px]">{a.addresses.length ? a.addresses.map((x) => <span key={x} className="block">{x}</span>) : "–"}</span> },
                  { key: "mac", label: t("MAC address"), className: "max-md:hidden", cell: (a) => <span className="ltr font-mono text-[13px]">{a.mac || "–"}</span> },
                  { key: "in", label: t("Received"), className: "max-md:hidden", sort: (a) => a.received, cell: (a) => (a.received == null ? "–" : bytes(a.received)) },
                  { key: "out", label: t("Sent"), className: "max-md:hidden", sort: (a) => a.sent, cell: (a) => (a.sent == null ? "–" : bytes(a.sent)) },
                ]}
              />
              {(n.gateways?.length || n.dns?.length) && (
                <div className="border-t p-4">
                  <Facts
                    items={[
                      [t("Gateway"), n.gateways?.join(", ")],
                      [t("DNS servers"), n.dns?.join(", ")],
                    ]}
                  />
                </div>
              )}
            </>
          )}
        </FromServer>
      </Card>
      {status.data && target.sample && (
        <p className="text-center text-[13px] text-muted-foreground">
          {t("Load is asked again every {n} seconds while this page is open.", { n: every / 1000 })} <Time at={status.dataUpdatedAt} />
        </p>
      )}
    </div>
  );
}
