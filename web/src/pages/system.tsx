import { CircleCheckBig, Download, ExternalLink, Power, RotateCw } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router";
import { CodeBlock, Loaded, Notice, PageHeader, Row, Time, useConfirm } from "@/components/common";
import { RestartScreen } from "@/components/restarting";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardHeader } from "@/components/ui/card";
import { Switch } from "@/components/ui/controls";
import { api, useAction, useApi } from "@/lib/api";
import { duration } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useSession } from "@/lib/session";

export function System() {
  const { t } = useI18n();
  const { can } = useSession();
  const confirm = useConfirm();
  const q = useApi<any>("/system", { every: 30_000 });
  const { run, busy } = useAction();
  const [restarting, setRestarting] = useState<"" | "restart" | "update">("");
  const restart = async () => {
    if (!(await confirm({ title: t("Restart the hub?"), text: t("Running requests get up to a few seconds to finish. Clients reconnect by themselves."), action: t("Restart") }))) return;
    if (await run(() => api("POST", "/system/restart"))) setRestarting("restart");
  };
  const update = async (version: string) => {
    if (!(await confirm({ title: t("Update to {v}?", { v: version }), text: t("The hub makes a backup, checks the signature, installs the update and restarts. If the new version does not start, the old one comes back."), action: t("Update now") }))) return;
    if (await run(() => api("POST", "/system/update/apply", { version }))) setRestarting("update");
  };
  if (restarting) return <RestartScreen update={restarting === "update"} />;
  return (
    <>
      <PageHeader title={t("System Updates")}>
        {can("admin") && (
          <Button variant="outline" onClick={restart} disabled={busy}>
            <Power /> {t("Restart the hub")}
          </Button>
        )}
      </PageHeader>
      <Loaded query={q}>
        {(s) => {
          const u = s.update;
          return (
            <div className="grid grid-cols-1 items-start gap-5 lg:grid-cols-2">
              <Card>
                <CardHeader title={t("Version")}>
                  <Badge tone="accent" className="ltr">{s.version}</Badge>
                </CardHeader>
                <div className="space-y-4 p-4 text-sm">
                  {u.available ? (
                    <>
                      <p className="font-medium">{t("HKMCP Hub {v} is available", { v: u.latest.version })}</p>
                      {u.latest.notes && <p className="max-h-60 overflow-y-auto whitespace-pre-wrap text-muted-foreground">{u.latest.notes}</p>}
                      {u.latest.page && (
                        <p>
                          <a href={u.latest.page} target="_blank" rel="noreferrer" className="inline-flex items-center gap-1.5 text-primary underline-offset-4 hover:underline">
                            {t("Open the release on GitHub")} <ExternalLink className="size-3.5" />
                          </a>
                        </p>
                      )}
                      {!can("admin") ? null : !s.can_verify_updates && s.update_method !== "docker" ? (
                        <p>{t("This copy of the hub was built without a signing key, so it cannot install updates itself. Download the new version and install it by hand.")}</p>
                      ) : !u.latest.assets[`${s.os}-${s.arch}`] && s.update_method !== "docker" ? (
                        <p>{t("This release has no signed program for this computer, so the hub cannot install it. Install it by hand.")}</p>
                      ) : s.update_method === "docker" ? (
                        <>
                          <p>{t("Update the container on the server:")}</p>
                          <CodeBlock code="docker compose pull && docker compose up -d" />
                        </>
                      ) : s.update_method === "command" ? (
                        <>
                          <p>{t("The hub may not replace its own program file here, which is safer. Run this on the server:")}</p>
                          <CodeBlock code={s.os === "windows" ? "hkmcp-hub update" : "sudo hkmcp-hub update"} />
                        </>
                      ) : (
                        <Button busy={busy} onClick={() => update(u.latest.version)}>
                          <Download /> {t("Update now")}
                        </Button>
                      )}
                    </>
                  ) : u.latest ? (
                    <p className="flex items-center gap-2">
                      <CircleCheckBig className="size-4 text-good" /> {t("This is the latest version")}
                    </p>
                  ) : (
                    <p className="text-muted-foreground">
                      {t("The hub has not looked for a new version yet.")}
                    </p>
                  )}
                  {s.update_failure && (
                    <Notice tone="warning">
                      {t("The last update was not installed:")} <span className="ltr">{s.update_failure.error}</span>
                    </Notice>
                  )}
                  {u.error && <Notice tone="warning">{u.error}</Notice>}
                  {can("admin") && (
                    <div className="flex items-center gap-3">
                      <Button size="sm" variant="outline" busy={busy} onClick={() => run(() => api("POST", "/system/update/check"))}>
                        <RotateCw /> {t("Check now")}
                      </Button>
                      <span className="text-[13px] text-muted-foreground">
                        {t("last checked")} <Time at={u.checked_at} />
                      </span>
                      <Link to="/settings?tab=updates" className="ms-auto text-primary underline-offset-4 hover:underline">
                        {t("Settings")}
                      </Link>
                    </div>
                  )}
                </div>
              </Card>
              <Card>
                <CardHeader title={t("This installation")} />
                <dl className="space-y-2.5 p-4 text-sm">
                  {[
                    [t("System"), s.os_version ?? s.os],
                    [t("Processor type"), s.arch],
                    [t("Computer"), s.host],
                    [t("Runs as"), s.docker ? "Docker" : s.service ? (s.os === "windows" ? t("Windows service") : s.os === "macos" ? t("macOS service") : t("systemd service")) : t("Program started by hand")],
                    [t("Running for"), duration(s.uptime_ms)],
                    [t("Data folder"), s.data_dir && <span className="ltr font-mono text-[13px] break-all">{s.data_dir}</span>],
                  ]
                    .filter(([, v]) => v)
                    .map(([k, v]) => (
                      <div key={k as string} className="flex justify-between gap-6">
                        <dt className="shrink-0 text-muted-foreground">{k}</dt>
                        <dd className="min-w-0 text-end">{v}</dd>
                      </div>
                    ))}
                </dl>
                {can("admin") && s.autostart != null && (
                  <div className="border-t px-4">
                    <Row label={t("Start with the machine")} hint={t("Also before anyone signs in")}>
                      {(id) => <Switch id={id} checked={s.autostart} disabled={busy} onCheckedChange={(enabled) => run(() => api("POST", "/system/autostart", { enabled }), t("Saved"))} />}
                    </Row>
                  </div>
                )}
                {s.docker && <Notice className="m-4 mt-0">{t("Docker decides when the container starts, through its restart policy.")}</Notice>}
              </Card>
              <Card className="lg:col-span-2">
                <CardHeader title={t("For developers")} />
                <p className="p-4 text-sm">
                  <a href="/api/v1/openapi.json" target="_blank" rel="noreferrer" className="inline-flex items-center gap-1.5 text-primary underline-offset-4 hover:underline">
                    {t("OpenAPI document of the management API")} <ExternalLink className="size-3.5" />
                  </a>
                </p>
              </Card>
            </div>
          );
        }}
      </Loaded>
    </>
  );
}
