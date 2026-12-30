import { Hand, Plus, Power } from "lucide-react";
import { type ReactNode, useState } from "react";
import { useNavigate, useParams, useSearchParams } from "react-router";
import { Empty, PageHeader } from "@/components/common";
import { Activity } from "@/components/native/activity";
import { ApprovalHistory } from "@/components/native/approvals";
import { FromServer } from "@/components/native/shared";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Switch, Tabs, TabsList, TabsTrigger } from "@/components/ui/controls";
import { api, useAction } from "@/lib/api";
import { type Computer, type Computers, useComputers } from "@/lib/computer";
import { mark, useI18n } from "@/lib/i18n";
import { useSession } from "@/lib/session";
import { ComputerList, Overview, PairDialog } from "./computers";
import { Downloads } from "./downloads";
import { Live } from "./live";
import { Performance } from "./performance";
import { Permissions } from "./permissions";
import { ComputerSettings } from "./settings";
import { ComputerPicker, NoComputers } from "./shared";
import { Workflows } from "./workflows";

type Tab = { key: string; label: string; role?: "operator" | "admin"; one?: (c: Computer, d: Computers) => ReactNode };
const tabs: Tab[] = [
  { key: "overview", label: mark("Overview") },
  { key: "computers", label: mark("Connected Computers") },
  { key: "live", label: mark("Live Desktop Control"), role: "operator", one: (c) => <Live key={c.id} computer={c} /> },
  { key: "workflows", label: mark("Workflows"), role: "operator" },
  { key: "permissions", label: mark("Permissions"), one: (c, d) => <Permissions key={c.id} computer={c} actions={d.actions} /> },
  { key: "history", label: mark("Activity History"), role: "operator" },
  { key: "performance", label: mark("Performance"), one: (c) => <Performance key={c.id} computer={c} /> },
  { key: "settings", label: mark("Settings"), role: "admin" },
  { key: "downloads", label: mark("Agent Downloads") },
];

export function ComputerUse() {
  const { t } = useI18n();
  const { can } = useSession();
  const [params, setParams] = useSearchParams();
  const linked = useParams().id;
  const nav = useNavigate();
  const q = useComputers();
  const { run, busy } = useAction();
  const [pairing, setPairing] = useState(false);
  const mine = tabs.filter((x) => !x.role || can(x.role));
  const tab = mine.find((x) => x.key === (params.get("tab") ?? (linked && "live"))) ?? mine[0]!;
  const go = (p: Record<string, string>) => {
    const next = { ...Object.fromEntries(params), tab: tab.key, ...(linked && { id: linked }), ...p };
    if (linked) void nav(`/computers?${new URLSearchParams(next)}`, { replace: true });
    else setParams(next, { replace: true });
  };
  const name = t("Computer Use Manager");
  const set = (enabled: boolean) => run(() => api("POST", "/servers/native-computer/enabled", { enabled }), enabled ? t("{name} is on", { name }) : t("{name} is off", { name }));
  const stopAll = () => run(() => api("POST", "/computers/stop"), t("Stopped"));
  return (
    <>
      <PageHeader title={name} hint={t("Let AI apps see and use your Windows computers within the limits you set, and watch or take over at any time.")}>
        {q.data?.enabled && can("operator") && q.data.computers.some((c) => c.online) && (
          <Button variant="destructive" busy={busy} onClick={stopAll}>
            <Hand /> {t("Stop all computers")}
          </Button>
        )}
        {q.data?.enabled && can("admin") && (
          <>
            <Button onClick={() => setPairing(true)}>
              <Plus /> {t("Add a computer")}
            </Button>
            <label className="flex items-center gap-2 text-sm">
              {t("On")} <Switch checked disabled={busy} onCheckedChange={() => void set(false)} aria-label={t("{name} on or off", { name })} />
            </label>
          </>
        )}
      </PageHeader>
      <FromServer query={q}>
        {(d) => {
          if (!d.enabled)
            return (
              <Card>
                <Empty icon={Power} title={t("{name} is off", { name })}>
                  <p>{t("While it is off no agent can connect and AI apps see none of its tools. Its computers and settings stay.")}</p>
                  {can("admin") ? (
                    <Button busy={busy} onClick={() => set(true)}>
                      <Power /> {t("Turn on")}
                    </Button>
                  ) : (
                    <p>{t("An administrator can turn it on.")}</p>
                  )}
                </Empty>
              </Card>
            );
          const id = linked ?? params.get("id");
          const one = d.computers.find((c) => c.id === id) ?? d.computers.find((c) => c.online) ?? d.computers[0];
          const add = can("admin") && (
            <Button onClick={() => setPairing(true)}>
              <Plus /> {t("Add a computer")}
            </Button>
          );
          return (
            <>
              <Tabs value={tab.key} onValueChange={(v) => go({ tab: v })}>
                <TabsList className="mb-4" aria-label={name}>
                  {mine.map((x) => (
                    <TabsTrigger key={x.key} value={x.key}>
                      {t(x.label)}
                    </TabsTrigger>
                  ))}
                </TabsList>
              </Tabs>
              {tab.one ? (
                one ? (
                  <div className="space-y-4">
                    {d.computers.length > 1 && <ComputerPicker computers={d.computers} value={one.id} onChange={(id) => go({ id })} />}
                    {tab.one(one, d)}
                  </div>
                ) : (
                  <NoComputers>{add}</NoComputers>
                )
              ) : tab.key === "computers" ? (
                d.computers.length ? <ComputerList data={d} onOpen={(tab, id) => go({ tab, id })} /> : <NoComputers>{add}</NoComputers>
              ) : tab.key === "workflows" ? (
                <Workflows computers={d.computers} />
              ) : tab.key === "history" ? (
                <div className="space-y-4">
                  <Activity manager="computer" />
                  <ApprovalHistory manager="computer" />
                </div>
              ) : tab.key === "settings" ? (
                <ComputerSettings />
              ) : tab.key === "downloads" ? (
                <Downloads />
              ) : d.computers.length ? (
                <Overview data={d} onOpen={(tab, id) => go({ tab, id })} />
              ) : (
                <NoComputers>{add}</NoComputers>
              )}
              {pairing && <PairDialog known={d.computers} onClose={() => setPairing(false)} onDownloads={() => (setPairing(false), go({ tab: "downloads" }))} />}
            </>
          );
        }}
      </FromServer>
    </>
  );
}
