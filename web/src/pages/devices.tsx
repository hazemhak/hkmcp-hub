import { Bot, BotOff, MonitorSmartphone } from "lucide-react";
import { useState } from "react";
import { Empty, Notice, PageHeader, SearchInput, Time } from "@/components/common";
import { AccessBox, AccessBulk, AccessFilter, accessMatches } from "@/components/native/access";
import { DataTable } from "@/components/native/data-table";
import { FromServer, TargetLink } from "@/components/native/shared";
import { useStatus } from "@/components/native/targets";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Select } from "@/components/ui/controls";
import { api, useAction, useApi } from "@/lib/api";
import { number } from "@/lib/format";
import { mark, useI18n } from "@/lib/i18n";
import { type Link, type Manager, managerNames, type Owner } from "@/lib/native";
import { useSession } from "@/lib/session";

type Device = { id: string; name: string; service: Owner; host: string | null; local: boolean; enabled: boolean; state: string | null; mcp_enabled: boolean; last_mcp_at: number | null; permissions: string };
type Data = { devices: Device[]; services: { id: Owner; label: string; on: boolean }[]; notice: { on: string[]; off: string[] } | null };
const modes: Record<string, string> = { monitoring: mark("Read-only"), operator: mark("Operator"), administrator: mark("Administrator"), custom: mark("Custom"), full_control: mark("Full control"), control: mark("See and control"), view: mark("Only look") };
const online = (x: Device) => x.enabled && (x.state === "connected" || x.state === "online");

export function Devices() {
  const { t } = useI18n();
  const { can } = useSession();
  const { run, busy } = useAction();
  const [text, setText] = useState("");
  const [service, setService] = useState("");
  const [access, setAccess] = useState("");
  const q = useApi<Data>("/devices", { every: 15_000 });
  const on = (m: Manager) => !!q.data?.services.find((s) => s.id === m)?.on;
  // Looking at a device is what connects to it, so their state here is the one of now.
  const live: Record<string, Link> = { ...useStatus(on("ssh") ? "ssh" : null, 30_000), ...useStatus(on("windows") ? "windows" : null, 30_000), ...useStatus(on("esxi") ? "esxi" : null, 30_000), ...useStatus(on("synology") ? "synology" : null, 30_000) };
  const find = text.trim().toLowerCase();
  return (
    <>
      <PageHeader title={t("Device Access")} hint={t("Which devices AI apps may see and use. A device that is off here is closed to them in every service, tool and background work. You can still manage it yourself.")} />
      <FromServer query={q}>
        {(data) => {
          const d = { ...data, devices: data.devices.map((x) => ({ ...x, state: live[x.id]?.state ?? x.state })) };
          const shown = d.devices.filter((x) => (!service || x.service === service) && accessMatches(access, x.mcp_enabled) && (!find || `${x.name} ${x.host ?? ""} ${managerNames[x.service]}`.toLowerCase().includes(find)));
          const allowed = d.devices.filter((x) => x.mcp_enabled).length;
          const status = (x: Device) => (!x.enabled ? t("Off") : online(x) ? t("Online") : x.state === "failed" ? t("Not reachable") : t("Not connected"));
          return (
            <div className="space-y-4">
              {d.notice && can("admin") && (
                <Notice tone={d.notice.off.length ? "warning" : "info"}>
                  <p className="font-medium">{t("The update has set AI access for the devices you had.")}</p>
                  {d.notice.on.length > 0 && <p>{t("On, because AI apps could use them before:")} <bdi>{d.notice.on.join(", ")}</bdi></p>}
                  {d.notice.off.length > 0 && <p>{t("Off, because it was not clear. Turn on those that AI apps should use:")} <bdi>{d.notice.off.join(", ")}</bdi></p>}
                  <Button size="sm" variant="outline" busy={busy} onClick={() => void run(() => api("POST", "/devices/notice/dismiss"))}>{t("Close this notice")}</Button>
                </Notice>
              )}
              <div className="grid grid-cols-3 gap-3">
                {([[MonitorSmartphone, t("Devices"), d.devices.length], [Bot, t("MCP access on"), allowed], [BotOff, t("MCP access off"), d.devices.length - allowed]] as const).map(([Icon, label, n]) => (
                  <Card key={label} className="p-4">
                    <p className="flex items-center gap-2 text-[13px] text-muted-foreground"><Icon className="size-4 shrink-0 max-sm:hidden" /> {label}</p>
                    <p className="mt-1 text-2xl font-semibold tabular-nums">{number(n)}</p>
                  </Card>
                ))}
              </div>
              <Card>
                {d.devices.length ? (
                  <>
                    <div className="flex flex-wrap items-center gap-2 p-4">
                      <SearchInput value={text} onChange={setText} placeholder={t("Search devices")} className="sm:w-60" />
                      <Select aria-label={t("Service")} className="w-48" value={service} onChange={setService} options={[{ value: "", label: t("All services") }, ...d.services.map((s) => ({ value: s.id, label: t(managerNames[s.id]) }))]} />
                      <AccessFilter value={access} onChange={setAccess} />
                      <div className="ms-auto flex flex-wrap gap-2"><AccessBulk devices={shown} /></div>
                    </div>
                    <DataTable
                      rows={shown}
                      id={(x) => x.id}
                      first={["name", 1]}
                      empty={t("Nothing matches your search")}
                      columns={[
                        { key: "name", label: t("Device"), sort: (x) => x.name, cell: (x) => <div className="min-w-32"><TargetLink manager={x.service} id={x.id} name={x.name} /></div> },
                        { key: "mcp", label: t("MCP Access"), sort: (x) => Number(!x.mcp_enabled), cell: (x) => <AccessBox device={x} /> },
                        { key: "service", label: t("Service"), sort: (x) => x.service, cell: (x) => <span className="whitespace-nowrap">{t(managerNames[x.service])}{!d.services.find((s) => s.id === x.service)?.on && <Badge className="ms-2">{t("Off")}</Badge>}</span> },
                        { key: "host", label: t("Address"), sort: (x) => x.host, cell: (x) => (x.local ? t("This computer") : x.host ? <span className="ltr font-mono text-[13px]">{x.host}</span> : "–") },
                        { key: "state", label: t("Status"), sort: (x) => status(x), cell: (x) => <Badge tone={online(x) ? "good" : x.enabled && x.state === "failed" ? "bad" : "neutral"}>{status(x)}</Badge> },
                        { key: "mode", label: t("Permissions"), sort: (x) => x.permissions, cell: (x) => <Badge tone={x.permissions === "full_control" ? "bad" : x.permissions === "administrator" ? "warning" : "neutral"}>{modes[x.permissions] ? t(modes[x.permissions]!) : x.permissions}</Badge> },
                        { key: "last", label: t("Last use by an AI app"), sort: (x) => x.last_mcp_at, cell: (x) => <Time at={x.last_mcp_at} /> },
                      ]}
                    />
                  </>
                ) : (
                  <Empty icon={MonitorSmartphone} title={t("No devices yet")}>
                    <p>{t("Servers, computers, ESXi hosts and NAS devices appear here as soon as you add them to their service.")}</p>
                  </Empty>
                )}
              </Card>
              <p className="max-w-[80ch] text-[13px] text-muted-foreground">{t("An app that may run any command on a device can reach from there what that device can reach in your network. Give such rights only where you would accept that.")}</p>
            </div>
          );
        }}
      </FromServer>
    </>
  );
}
