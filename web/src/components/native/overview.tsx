import { Activity as Pulse, CircleAlert, Link2, ListTree, Server, Unplug } from "lucide-react";
import type { LucideIcon } from "lucide-react";
import { Notice } from "@/components/common";
import { Card, CardHeader } from "@/components/ui/card";
import { useApi } from "@/lib/api";
import { number } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { type Entry, type Manager, useTargets, web } from "@/lib/native";
import { useSession } from "@/lib/session";
import { EntryRows } from "./activity";
import { PendingApprovals } from "./approvals";
import { DataTable } from "./data-table";
import { FromServer, LinkBadge, Meter, TargetLink, words } from "./shared";
import { useStatus, worst } from "./targets";
import { cn } from "@/lib/utils";

type Counts = { enabled: boolean; total: number; turned_off: number; connected: number; failed: number; disconnected: number; active_operations: number; sessions: number; jobs: number; waiting: number; host_keys: number; recent: Entry[] };

function Count({ icon: Icon, label, value, note, tone }: { icon: LucideIcon; label: string; value: number; note?: string; tone?: "good" | "bad" }) {
  return (
    <Card className="p-4">
      <p className="flex items-center gap-2 text-[13px] text-muted-foreground">
        <Icon className="size-4" /> {label}
      </p>
      <p className={cn("mt-1 text-2xl font-semibold tabular-nums", tone === "bad" && value > 0 && "text-destructive", tone === "good" && value > 0 && "text-good")}>{number(value)}</p>
      {note && <p className="text-xs text-muted-foreground">{note}</p>}
    </Card>
  );
}

export function NativeOverview({ manager, every }: { manager: Manager; every: number }) {
  const { t } = useI18n();
  const { can } = useSession();
  const win = manager === "windows";
  const w = words(manager);
  const q = useApi<Counts>(`/native/overview?manager=${manager}`, { every });
  const live = useStatus(manager, every);
  const targets = useTargets(manager).data ?? [];
  const open = targets.map((x) => ({ ...x, connection: live[x.id] ?? x.connection, sample: live[x.id]?.sample ?? x.sample })).filter((x) => x.enabled);
  return (
    <FromServer query={q}>
      {(d) => (
        <div className="space-y-4">
          {d.host_keys > 0 && <Notice tone="warning">{t("{n} machines offered a fingerprint that nobody has confirmed. Open them to compare it.", { n: d.host_keys })}</Notice>}
          <div className="grid grid-cols-2 gap-3 lg:grid-cols-5">
            <Count icon={Server} label={t(w.configured)} value={d.total} note={d.turned_off ? t("{n} turned off", { n: d.turned_off }) : undefined} />
            <Count icon={Link2} label={t("Connected")} value={d.connected} tone="good" />
            <Count icon={Unplug} label={t("Disconnected")} value={d.disconnected} />
            <Count icon={CircleAlert} label={t("Failed connections")} value={d.failed} tone="bad" />
            <Count icon={win ? ListTree : Pulse} label={win ? t("PowerShell sessions") : web(manager) ? t("Background jobs") : t("Active SSH sessions")} value={win ? d.sessions : web(manager) ? d.jobs : d.connected} note={d.jobs || d.active_operations ? t("{a} operations and {b} jobs running", { a: d.active_operations, b: d.jobs }) : undefined} />
          </div>
          <PendingApprovals manager={manager} />
          {open.length > 0 && (
            <Card>
              <CardHeader title={t("Load")} hint={t("Asked every {n} seconds while you look at this page", { n: every / 1000 })} className="pb-3" />
              <DataTable
                rows={open}
                id={(x) => x.id}
                first={["name", 1]}
                columns={[
                  { key: "name", label: t(w.one), sort: (x) => x.name, cell: (x) => <TargetLink manager={manager} id={x.id} name={x.name} /> },
                  { key: "state", label: t("Status"), sort: (x) => x.connection?.state, cell: (x) => <LinkBadge link={x.connection} /> },
                  { key: "cpu", label: t("CPU"), sort: (x) => x.sample?.values.cpu?.percent, cell: (x) => <Meter label={t("CPU")} value={x.sample?.values.cpu?.percent} /> },
                  { key: "ram", label: t("RAM"), sort: (x) => x.sample?.values.memory?.percent, cell: (x) => <Meter label={t("RAM")} value={x.sample?.values.memory?.percent} /> },
                  { key: "disk", label: t("Disk"), sort: (x) => worst(x.sample), cell: (x) => <Meter label={t("Disk")} value={worst(x.sample)} /> },
                ]}
              />
            </Card>
          )}
          {can("operator") && (
            <Card>
              <CardHeader title={t("Recent activity")} className="pb-3" />
              {d.recent.length ? <EntryRows entries={d.recent} manager={manager} /> : <p className="px-4 pb-4 text-sm text-muted-foreground">{t("Nothing was done yet")}</p>}
            </Card>
          )}
        </div>
      )}
    </FromServer>
  );
}
