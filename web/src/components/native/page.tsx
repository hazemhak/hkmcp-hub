import { Power } from "lucide-react";
import type { ReactNode } from "react";
import { useSearchParams } from "react-router";
import { Empty, PageHeader } from "@/components/common";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Switch, Tabs, TabsList, TabsTrigger } from "@/components/ui/controls";
import { api, useAction } from "@/lib/api";
import { mark, useI18n } from "@/lib/i18n";
import { listTab, type Manager, managerNames, type Target, useCatalog, useTargets } from "@/lib/native";
import { useSession } from "@/lib/session";
import { Activity } from "./activity";
import { ApprovalHistory } from "./approvals";
import { Connections } from "./connections";
import { EventViewer } from "./events";
import { FileManager } from "./files";
import { Processes, Services } from "./manage";
import { NativeOverview } from "./overview";
import { NativeSettings } from "./settings";
import { ImageLibrary, Profiles } from "./images";
import { Work } from "./ops";
import { FromServer, NoTargets, TargetPicker, words } from "./shared";
import { Applications, WindowsUpdates } from "./software";
import { SystemInformation } from "./system";
import { Targets } from "./targets";
import { ScheduledTasks } from "./tasks";

type Tab = { key: string; label: string; role?: "operator" | "admin"; /** Shows one machine, chosen above it. */ one?: (t: Target) => ReactNode };
const tabs: Record<Manager, Tab[]> = {
  ssh: [
    { key: "overview", label: mark("Overview") },
    { key: "servers", label: mark("Servers") },
    { key: "files", label: mark("File Manager"), role: "operator", one: (t) => <FileManager key={t.id} target={t} /> },
    { key: "connections", label: mark("Active Connections"), role: "operator" },
    { key: "history", label: mark("Command History"), role: "operator" },
    { key: "settings", label: mark("Settings"), role: "admin" },
  ],
  windows: [
    { key: "overview", label: mark("Overview") },
    { key: "computers", label: mark("Computers") },
    { key: "system", label: mark("System Information"), one: (t) => <SystemInformation key={t.id} target={t} /> },
    { key: "processes", label: mark("Processes"), one: (t) => <Processes key={t.id} target={t} /> },
    { key: "services", label: mark("Services"), one: (t) => <Services key={t.id} target={t} /> },
    { key: "applications", label: mark("Applications"), one: (t) => <Applications key={t.id} target={t} /> },
    { key: "files", label: mark("File Manager"), role: "operator", one: (t) => <FileManager key={t.id} target={t} /> },
    { key: "updates", label: mark("Windows Updates"), one: (t) => <WindowsUpdates key={t.id} target={t} /> },
    { key: "events", label: mark("Event Viewer"), one: (t) => <EventViewer key={t.id} target={t} /> },
    { key: "tasks", label: mark("Scheduled Tasks"), one: (t) => <ScheduledTasks key={t.id} target={t} /> },
    { key: "history", label: mark("Command History"), role: "operator" },
    { key: "settings", label: mark("Settings"), role: "admin" },
  ],
  esxi: [
    { key: "overview", label: mark("Overview") },
    { key: "hosts", label: mark("Hosts") },
    { key: "images", label: mark("OS Image Library"), role: "operator" },
    { key: "profiles", label: mark("Deployment Profiles"), role: "operator" },
    { key: "work", label: mark("Background work") },
    { key: "history", label: mark("Activity Log"), role: "operator" },
    { key: "settings", label: mark("Settings"), role: "admin" },
  ],
  synology: [
    { key: "overview", label: mark("Overview") },
    { key: "devices", label: mark("Devices") },
    { key: "work", label: mark("Background work") },
    { key: "history", label: mark("Activity Log"), role: "operator" },
    { key: "settings", label: mark("Settings"), role: "admin" },
  ],
};

const abouts: Record<Manager, string> = {
  ssh: mark("Look after your Linux servers, NAS and Raspberry Pi, and let AI apps help within the limits you set."),
  windows: mark("Look after your Windows computers, and let AI apps help within the limits you set."),
  esxi: mark("Look after your ESXi hosts and their virtual machines, and install systems on them by themselves."),
  synology: mark("Look after your Synology NAS devices: storage, files, containers, backups and apps."),
};

export function ManagerPage({ manager }: { manager: Manager }) {
  const { t } = useI18n();
  const { can } = useSession();
  const [params, setParams] = useSearchParams();
  const catalog = useCatalog();
  const targets = useTargets(manager);
  const { run, busy } = useAction();
  const mine = tabs[manager].filter((x) => !x.role || can(x.role));
  const tab = mine.find((x) => x.key === params.get("tab")) ?? mine[0]!;
  const go = (p: Record<string, string>) => setParams((old) => ({ ...Object.fromEntries(old), ...p }), { replace: true });
  const set = (enabled: boolean) => run(() => api("POST", `/servers/native-${manager}/enabled`, { enabled }), enabled ? t("{name} is on", { name: t(managerNames[manager]) }) : t("{name} is off", { name: t(managerNames[manager]) }));
  const usable = targets.data?.filter((x) => x.enabled) ?? [];
  const target = usable.find((x) => x.id === params.get("id")) ?? usable[0];
  return (
    <>
      <PageHeader title={t(managerNames[manager])} hint={t(abouts[manager])}>
        {can("admin") && catalog.data?.enabled[manager] && (
          <label className="flex items-center gap-2 text-sm">
            {t("On")} <Switch checked disabled={busy} onCheckedChange={() => void set(false)} aria-label={t("{name} on or off", { name: t(managerNames[manager]) })} />
          </label>
        )}
      </PageHeader>
      <FromServer query={catalog}>
        {(c) =>
          !c.enabled[manager] ? (
            <Card>
              <Empty icon={Power} title={t("{name} is off", { name: t(managerNames[manager]) })}>
                <p>{t("While it is off it uses no connection, no memory for sessions and shows no tools to AI apps. Its settings stay.")}</p>
                {can("admin") ? (
                  <Button busy={busy} onClick={() => set(true)}>
                    <Power /> {t("Turn on")}
                  </Button>
                ) : (
                  <p>{t("An administrator can turn it on.")}</p>
                )}
              </Empty>
            </Card>
          ) : (
            <>
              <Tabs value={tab.key} onValueChange={(v) => go({ tab: v })}>
                <TabsList className="mb-4" aria-label={t(managerNames[manager])}>
                  {mine.map((x) => (
                    <TabsTrigger key={x.key} value={x.key}>
                      {t(x.label)}
                    </TabsTrigger>
                  ))}
                </TabsList>
              </Tabs>
              {tab.one ? (
                <FromServer query={targets}>
                  {() =>
                    target ? (
                      <div className="space-y-4">
                        <TargetPicker manager={manager} targets={usable} value={target.id} onChange={(id) => go({ id })} />
                        {tab.one!(target)}
                      </div>
                    ) : (
                      <NoTargets manager={manager}>
                        {can("admin") && <Button onClick={() => go({ tab: listTab[manager] })}>{t(words(manager).go)}</Button>}
                      </NoTargets>
                    )
                  }
                </FromServer>
              ) : tab.key === "overview" ? (
                <NativeOverview manager={manager} every={c.refresh_secs * 1000} />
              ) : tab.key === "connections" ? (
                <Connections manager={manager} every={c.refresh_secs * 1000} />
              ) : tab.key === "images" ? (
                <ImageLibrary />
              ) : tab.key === "profiles" ? (
                <Profiles />
              ) : tab.key === "work" ? (
                <Work kind={`${manager}_`} />
              ) : tab.key === "history" ? (
                <div className="space-y-4">
                  <Activity manager={manager} />
                  <ApprovalHistory manager={manager} />
                </div>
              ) : tab.key === "settings" ? (
                <NativeSettings manager={manager} section={params.get("section") ?? ""} onSection={(section) => go({ section })} />
              ) : (
                <Targets manager={manager} every={c.refresh_secs * 1000} />
              )}
            </>
          )
        }
      </FromServer>
    </>
  );
}
