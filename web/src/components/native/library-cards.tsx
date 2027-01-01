import { Check, ExternalLink, Plus } from "lucide-react";
import { useNavigate } from "react-router";
import { ServiceIcon } from "@/components/service-icon";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { api, useAction } from "@/lib/api";
import { mark, useI18n } from "@/lib/i18n";
import { base, listTab, type Manager, managerNames, useCatalog, useTargets } from "@/lib/native";
import { useSession } from "@/lib/session";

export const nativeServices: { id: "esxi" | "synology"; category: string; about: string; kind: string; port: number; path: string }[] = [
  { id: "esxi", category: mark("Virtualization and infrastructure"), about: mark("Manage ESXi hosts, virtual machines, storage, networking, snapshots and automated operating system deployments."), kind: "VMware SOAP API", port: 443, path: "/sdk" },
  { id: "synology", category: mark("Storage and infrastructure"), about: mark("Manage Synology NAS, files, storage, Docker containers, backups, surveillance cameras, photos, networking, reverse proxy and installed applications."), kind: "DSM Web API", port: 5001, path: "/webapi/query.cgi" },
];

function NativeCard({ service: s }: { service: (typeof nativeServices)[number] }) {
  const { t } = useI18n();
  const { can } = useSession();
  const go = useNavigate();
  const { run, busy } = useAction();
  const m: Manager = s.id;
  const on = useCatalog().data?.enabled[m];
  const devices = useTargets(m).data?.length ?? 0;
  const name = managerNames[m];
  const add = async () => {
    if (!on && !(await run(async () => (await api("POST", `/servers/native-${m}/enabled`, { enabled: true }), true), t("{name} is on", { name })))) return;
    void go(`${base[m]}?tab=${listTab[m]}&add=1`);
  };
  return (
    <Card className="flex flex-col gap-3 p-4">
      <div className="flex items-start gap-3">
        <ServiceIcon id={`native-${m}`} name={name} />
        <div className="min-w-0 flex-1">
          <h3 className="font-medium">{name}</h3>
          <div className="mt-1 flex flex-wrap gap-1.5">
            <Badge tone="accent">{t("Built into the hub")}</Badge>
            {devices > 0 && (
              <Badge tone="good">
                <Check /> {t("{n} devices", { n: devices })}
              </Badge>
            )}
          </div>
        </div>
      </div>
      <p className="flex-1 text-sm text-muted-foreground">{t(s.about)}</p>
      <p className="text-[13px] text-muted-foreground">
        {t(s.category)} · {s.kind} · <span className="ltr font-mono text-xs">{`:${s.port}${s.path}`}</span>
      </p>
      <div className="flex items-center justify-between gap-2">
        {can("admin") ? (
          <Button size="sm" variant={devices ? "outline" : "default"} busy={busy} onClick={add} aria-label={t("Add a device to {name}", { name })}>
            <Plus /> {t("Add Service")}
          </Button>
        ) : (
          <span />
        )}
        <Button size="sm" variant="ghost" onClick={() => void go(base[m])}>
          <ExternalLink /> {t("Open")}
        </Button>
      </div>
    </Card>
  );
}
export function NativeServices({ find }: { find: string }) {
  const { t } = useI18n();
  const shown = nativeServices.filter((s) => !find || [managerNames[s.id], t(s.about), t(s.category)].some((x) => x.toLowerCase().includes(find)));
  if (!shown.length) return null;
  return (
    <section className="mb-8" aria-labelledby="built-in">
      <h2 id="built-in" className="mb-3 text-base font-semibold">
        {t("Your own devices")} <span className="ms-1 text-sm font-normal text-muted-foreground">{shown.length}</span>
      </h2>
      <div className="grid gap-3 sm:grid-cols-2 xl:grid-cols-3">
        {shown.map((s) => (
          <NativeCard key={s.id} service={s} />
        ))}
      </div>
    </section>
  );
}
