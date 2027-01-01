import { ArrowLeftRight, Plus, Power, Save } from "lucide-react";
import { useSearchParams } from "react-router";
import { Empty, PageHeader } from "@/components/common";
import { Activity } from "@/components/native/activity";
import { ApprovalHistory, PendingApprovals } from "@/components/native/approvals";
import { installAsks, installSent } from "@/components/native/install";
import { ToolModes } from "@/components/native/modes";
import { type Act, ActButtons, OpTable, type Source, useActs, Work } from "@/components/native/ops";
import { FromServer, Meter, TargetLink } from "@/components/native/shared";
import { DataTable } from "@/components/native/data-table";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardHeader } from "@/components/ui/card";
import { Switch, Tabs, TabsList, TabsTrigger } from "@/components/ui/controls";
import { api, useAction } from "@/lib/api";
import { bytes, duration } from "@/lib/format";
import { mark, useI18n } from "@/lib/i18n";
import { type Manager, managerNames, useCatalog, useOp } from "@/lib/native";
import { useSession } from "@/lib/session";

const devices = (kinds?: Manager[]): Source => ({ path: "/native/targets", rows: (d) => d.filter((x: any) => x.enabled && (!kinds || kinds.includes(x.manager))), value: "id", label: (x) => x.name });
const acts: Act[] = [
  { label: mark("Copy a file"), icon: ArrowLeftRight, op: "infrastructure_transfer_file", text: mark("The hub reads the file from one device and writes it to the other."), asks: [
    { key: "from", label: mark("From"), need: true, from: devices() },
    { key: "from_path", label: mark("File there"), need: true, ltr: true },
    { key: "to", label: mark("To"), need: true, from: devices() },
    { key: "to_path", label: mark("New file, or folder"), need: true, ltr: true },
    { key: "overwrite", label: mark("Replace a file that is there"), kind: "switch" },
    { key: "verify", label: mark("Compare both files afterwards"), kind: "switch", start: () => true },
  ] },
  { label: mark("Back up a server"), icon: Save, op: "infrastructure_backup_server", text: mark("The chosen files are packed on the server and stored on the NAS."), asks: [
    { key: "server", label: mark("Linux server"), need: true, from: devices(["ssh"]) },
    { key: "nas", label: "Synology NAS", need: true, from: devices(["synology"]) },
    { key: "folder", label: mark("Folder on the NAS"), need: true, ltr: true, placeholder: "/backup/servers" },
    { key: "paths", label: mark("Files and folders to keep"), kind: "list", placeholder: "/etc" },
    { key: "docker", label: mark("Also the Compose files of all Docker projects"), kind: "switch" },
  ] },
  { label: mark("Build a server"), icon: Plus, op: "infrastructure_provision_vm", admin: true, text: mark("The hub creates the machine, installs the system without questions, and tests it at the end. This runs in the background."), asks: installAsks("anywhere"), shape: installSent },
];

function Overview() {
  const { t } = useI18n();
  const load = useOp("infrastructure_overview", "", {}, { every: 30_000 });
  const health = useOp("infrastructure_health_check", "", {}, { every: 60_000 });
  const use = useActs("");
  const of = (id: string) => health.data?.devices.find((x: any) => x.id === id);
  return (
    <div className="space-y-4">
      <PendingApprovals manager="infrastructure" />
      <Card>
        <CardHeader title={t("All devices")} hint={t("Servers, computers, ESXi hosts and NAS devices together.")} className="pb-3">
          <ActButtons acts={acts} use={use} />
        </CardHeader>
        <FromServer query={load}>
          {(d) => (
            <DataTable
              rows={d.devices as any[]}
              id={(x) => x.id}
              first={["name", 1]}
              empty={t("No devices yet")}
              columns={[
                { key: "name", label: t("Device"), sort: (x) => x.name, cell: (x) => <div className="min-w-32"><TargetLink manager={x.service} id={x.id} name={x.name} /></div> },
                { key: "service", label: t("Service"), sort: (x) => x.service, cell: (x) => <span className="whitespace-nowrap">{t(managerNames[x.service as Manager])}</span> },
                { key: "state", label: t("Status"), sort: (x) => x.state, cell: (x) => <Badge tone={x.state === "online" ? "good" : "bad"}>{x.state === "online" ? t("Online") : t("Not reachable")}</Badge> },
                { key: "health", label: t("Problems"), cell: (x) => { const h = of(x.id); return h?.problems.length ? <ul className="min-w-56 text-[13px]" dir="auto">{h.problems.map((p: string) => <li key={p}>{p}</li>)}</ul> : h ? <span className="text-muted-foreground">{t("None found")}</span> : "–"; } },
                { key: "cpu", label: t("CPU"), sort: (x) => x.cpu_percent, cell: (x) => <Meter label={t("CPU")} value={x.cpu_percent} /> },
                { key: "ram", label: t("RAM"), sort: (x) => x.memory?.percent, cell: (x) => <Meter label={t("RAM")} value={x.memory?.percent} /> },
                { key: "disk", label: t("Fullest storage"), sort: (x) => fullest(x)?.percent, cell: (x) => <Meter label={t("Disk")} value={fullest(x)?.percent} /> },
                { key: "free", label: t("Free"), sort: (x) => free(x), cell: (x) => <span className="whitespace-nowrap">{free(x) ? bytes(free(x)) : "–"}</span> },
                { key: "up", label: t("Uptime"), sort: (x) => x.uptime_seconds, cell: (x) => <span className="whitespace-nowrap">{x.uptime_seconds ? duration(x.uptime_seconds * 1000) : "–"}</span> },
              ]}
            />
          )}
        </FromServer>
      </Card>
      {use.dialogs}
    </div>
  );
}
const fullest = (x: any) => [...(x.storage ?? [])].sort((a: any, b: any) => b.percent - a.percent)[0];
const free = (x: any) => (x.storage ?? []).reduce((n: number, s: any) => n + (s.free ?? 0), 0);

const Saved = () => (
  <>
    <OpTable op="infrastructure_backup_status" target="" title={mark("Backups made by the hub")} list="made_by_the_hub" id="job_id" name="title" cols={[
      { at: "title", label: mark("Work") }, { at: "state", label: mark("Status"), as: "state" }, { at: "started_at", label: mark("Started"), as: "time" }, { at: "error", label: mark("Error"), wide: true },
    ]} empty={mark("Nothing was done yet")} />
    <OpTable op="infrastructure_backup_status" target="" title={mark("Backup tasks on your NAS devices")} list="nas" rows={(all) => all.flatMap((n) => (n.tasks ?? []).map((x: any) => ({ ...x, id: `${n.id}-${x.id}`, nas: n.name })))} cols={[
      { at: "nas", label: "NAS" }, { at: "name", label: mark("Task") }, { at: "last_result", label: mark("Last result"), as: "state" }, { at: "last_time", label: mark("Last run"), as: "ltr" }, { at: "next_time", label: mark("Next run"), as: "ltr" },
    ]} />
  </>
);

export function Infrastructure() {
  const { t } = useI18n();
  const { can } = useSession();
  const [params, setParams] = useSearchParams();
  const catalog = useCatalog();
  const { run, busy } = useAction();
  const name = t(managerNames.infrastructure);
  const tabs = [["overview", t("Overview")], ["backups", t("Backups")], ["work", t("Background work")], ...(can("operator") ? [["history", t("Activity Log")]] : []), ...(can("admin") ? [["settings", t("Settings")]] : [])] as [string, string][];
  const tab = tabs.find((x) => x[0] === params.get("tab"))?.[0] ?? "overview";
  const set = (enabled: boolean) => run(() => api("POST", "/servers/native-infrastructure/enabled", { enabled }), enabled ? t("{name} is on", { name }) : t("{name} is off", { name }));
  return (
    <>
      <PageHeader title={name} hint={t("Work that needs several devices: see everything at once, copy files between machines, build servers and back them up.")}>
        {can("admin") && catalog.data?.enabled.infrastructure && (
          <label className="flex items-center gap-2 text-sm">
            {t("On")} <Switch checked disabled={busy} onCheckedChange={() => void set(false)} aria-label={t("{name} on or off", { name })} />
          </label>
        )}
      </PageHeader>
      <FromServer query={catalog}>
        {(c) =>
          !c.enabled.infrastructure ? (
            <Card>
              <Empty icon={Power} title={t("{name} is off", { name })}>
                <p>{t("While it is off it uses no connection, no memory for sessions and shows no tools to AI apps. Its settings stay.")}</p>
                {can("admin") ? <Button busy={busy} onClick={() => set(true)}><Power /> {t("Turn on")}</Button> : <p>{t("An administrator can turn it on.")}</p>}
              </Empty>
            </Card>
          ) : (
            <>
              <Tabs value={tab} onValueChange={(v) => setParams({ tab: v }, { replace: true })}>
                <TabsList className="mb-4" aria-label={name}>{tabs.map(([k, label]) => <TabsTrigger key={k} value={k}>{label}</TabsTrigger>)}</TabsList>
              </Tabs>
              <div className="space-y-4">
                {tab === "backups" ? <Saved /> : tab === "work" ? <Work /> : tab === "history" ? <><Activity manager="infrastructure" /><ApprovalHistory manager="infrastructure" /></> : tab === "settings" ? <div className="max-w-3xl space-y-4"><ToolModes service="infrastructure" /></div> : <Overview />}
              </div>
            </>
          )
        }
      </FromServer>
    </>
  );
}
