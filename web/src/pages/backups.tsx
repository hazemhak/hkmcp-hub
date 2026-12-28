import { Archive, Download, FileDown, FileUp, HardDriveUpload, Plus, RotateCcw, Trash2 } from "lucide-react";
import { type FormEvent, useRef, useState } from "react";
import { Link } from "react-router";
import { toast } from "sonner";
import { Empty, Field, Loaded, Notice, PageHeader, PasswordInput, useConfirm } from "@/components/common";
import { RestartScreen } from "@/components/restarting";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardHeader } from "@/components/ui/card";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import { Table, Td, Th } from "@/components/ui/table";
import { api, useAction, useApi } from "@/lib/api";
import { bytes, dateTime } from "@/lib/format";
import { mark, useI18n } from "@/lib/i18n";
import { download } from "@/lib/utils";

type Backup = { name: string; size: number; created_at: number; reason: string; portable: boolean };
const reasons: Record<string, string> = { manual: mark("By hand"), scheduled: mark("Scheduled"), upgrade: mark("Before an upgrade"), uploaded: mark("Uploaded") };

function Create({ onClose }: { onClose: () => void }) {
  const { t } = useI18n();
  const { run, busy } = useAction();
  const [a, setA] = useState("");
  const [b, setB] = useState("");
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (a === b && (await run(() => api("POST", "/backups", { passphrase: a || null }), t("Backup created")))) onClose();
  };
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent title={t("Create a backup")} description={t("Holds settings, users, servers, credentials, endpoints and statistics. The catalog is downloaded again.")}>
        <form onSubmit={submit} className="space-y-4">
          <Field label={t("Passphrase")} hint={t("Needed to restore on another machine. Without one, the backup only opens on this hub.")}>
            {(id) => <PasswordInput id={id} minLength={10} autoComplete="new-password" value={a} onChange={(e) => setA(e.target.value)} />}
          </Field>
          {a && (
            <Field label={t("Passphrase again")} error={b && a !== b ? t("The two passphrases are not the same") : undefined}>
              {(id) => <PasswordInput id={id} required autoComplete="new-password" value={b} onChange={(e) => setB(e.target.value)} />}
            </Field>
          )}
          {a && <Notice tone="warning">{t("Nobody can open the backup without this passphrase. Keep it somewhere safe.")}</Notice>}
          <Button type="submit" className="w-full" busy={busy} disabled={a !== "" && a !== b}>
            {t("Create")}
          </Button>
        </form>
      </DialogContent>
    </Dialog>
  );
}

function Restore({ backup, onClose, onRestart }: { backup: Backup; onClose: () => void; onRestart: () => void }) {
  const { t } = useI18n();
  const { run, busy } = useAction();
  const [passphrase, setPassphrase] = useState("");
  const [report, setReport] = useState<any>(null);
  const send = async (check: boolean) => {
    const r = await run(() => api("POST", `/backups/${backup.name}/restore`, { passphrase: passphrase || null, check }));
    if (!r) return;
    if (check) setReport(r);
    else onRestart();
  };
  return (
    <Dialog open onOpenChange={(o) => !o && !busy && onClose()}>
      <DialogContent
        title={t("Restore a backup")}
        description={<span className="ltr break-all">{backup.name}</span>}
        footer={
          report ? (
            <Button variant="destructive" busy={busy} onClick={() => send(false)}>
              {t("Replace everything and restart")}
            </Button>
          ) : (
            <Button busy={busy} onClick={() => send(true)}>
              {t("Check the backup")}
            </Button>
          )
        }
      >
        {report ? (
          <div className="space-y-4 text-sm">
            <p>{t("Made on {date} with version {v} ({os}). It holds {users} users and {servers} servers.", { date: dateTime(report.created_at), v: report.version, os: report.os, users: report.users, servers: report.servers })}</p>
            {report.warnings.map((w: string) => (
              <Notice key={w} tone="warning">
                {w}
              </Notice>
            ))}
            <Notice tone="warning">{t("Everything the hub has now is replaced, including users and passwords. The hub keeps a copy of the current data first. Sign in again afterwards.")}</Notice>
          </div>
        ) : (
          <Field label={t("Passphrase")} hint={t("Leave empty for backups this hub made without one.")}>
            {(id) => <PasswordInput id={id} autoFocus autoComplete="off" value={passphrase} onChange={(e) => setPassphrase(e.target.value)} />}
          </Field>
        )}
      </DialogContent>
    </Dialog>
  );
}

function ConfigFile() {
  const { t } = useI18n();
  const { run, busy } = useAction();
  const input = useRef<HTMLInputElement>(null);
  const [plan, setPlan] = useState<{ data: any; summary: any } | null>(null);
  const open = async (f: File | undefined) => {
    if (!f) return;
    await run(async () => {
      let data: any;
      try {
        data = JSON.parse(await f.text());
      } catch {
        throw new Error(t("That file is not valid JSON"));
      }
      setPlan({ data, summary: await api("POST", "/config/import", { data, dry_run: true }) });
    });
    input.current!.value = "";
  };
  return (
    <Card>
      <CardHeader title={t("Configuration file")} hint={t("Readable settings, servers and endpoints, without any credentials or users. For copying a setup to another hub.")} />
      <div className="flex flex-wrap gap-2 p-4">
        <Button variant="outline" disabled={busy} onClick={() => run(async () => download("hkmcp-config.json", JSON.stringify(await api("GET", "/config/export"), null, 2)))}>
          <FileDown /> {t("Export")}
        </Button>
        <Button variant="outline" disabled={busy} onClick={() => input.current?.click()}>
          <FileUp /> {t("Import")}
        </Button>
        <input ref={input} type="file" accept=".json,application/json" hidden aria-label={t("Import")} onChange={(e) => open(e.target.files?.[0])} />
      </div>
      {plan && (
        <Dialog open onOpenChange={(o) => !o && setPlan(null)}>
          <DialogContent
            title={t("Import this configuration?")}
            footer={
              <Button
                busy={busy}
                onClick={async () => {
                  if (await run(() => api("POST", "/config/import", { data: plan.data }), t("Imported"))) setPlan(null);
                }}
              >
                {t("Approve and import")}
              </Button>
            }
          >
            <div className="space-y-4 text-sm">
              {plan.summary.settings && <Notice tone="warning">{t("Your current settings are replaced. You can go back under Settings, History.")}</Notice>}
              <p>
                <span className="font-medium">{t("Servers")}:</span> {plan.summary.servers.join(", ") || "–"}
              </p>
              <p>
                <span className="font-medium">{t("Endpoints")}:</span> {plan.summary.groups.join(", ") || "–"}
              </p>
              {plan.summary.notes.map((n: string) => (
                <Notice key={n}>{n}</Notice>
              ))}
              {plan.data.servers?.some((s: any) => s.kind === "stdio") && (
                <div className="space-y-1">
                  <p className="font-medium">{t("These programs will be able to run on the server:")}</p>
                  {plan.data.servers
                    .filter((s: any) => s.kind === "stdio" && plan.summary.servers.includes(s.name))
                    .map((s: any) => (
                      <p key={s.name} className="ltr font-mono text-[13px] break-all">
                        {[s.config.command, ...(s.config.args ?? [])].join(" ")}
                      </p>
                    ))}
                </div>
              )}
            </div>
          </DialogContent>
        </Dialog>
      )}
    </Card>
  );
}

export function Backups() {
  const { t } = useI18n();
  const confirm = useConfirm();
  const q = useApi<{ items: Backup[]; passphrase_set: boolean; schedule: { scheduled: boolean; interval_hours: number; keep: number } }>("/backups");
  const { run, busy } = useAction();
  const [creating, setCreating] = useState(false);
  const [restoring, setRestoring] = useState<Backup | null>(null);
  const [restarting, setRestarting] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const upload = async (f: File | undefined) => {
    if (f) await run(() => api("POST", "/backup-upload", f), t("Uploaded. Choose Restore next to it."));
    input.current!.value = "";
  };
  if (restarting) return <RestartScreen />;
  return (
    <>
      <PageHeader title={t("Backup and Restore")} hint={t("Backups are encrypted files. Download them, so that a broken disk does not take them along.")}>
        <Button variant="outline" onClick={() => input.current?.click()} busy={busy}>
          <HardDriveUpload /> {t("Upload")}
        </Button>
        <input ref={input} type="file" accept=".hkbak" hidden aria-label={t("Upload")} onChange={(e) => upload(e.target.files?.[0])} />
        <Button onClick={() => setCreating(true)}>
          <Plus /> {t("Create a backup")}
        </Button>
      </PageHeader>
      <div className="space-y-5">
        <Loaded query={q}>
          {(d) => (
            <>
              <Notice tone={d.schedule.scheduled && !d.passphrase_set ? "warning" : "info"}>
                <p>
                  {d.schedule.scheduled ? t("A backup is made every {h} hours, and the last {n} are kept.", { h: d.schedule.interval_hours, n: d.schedule.keep }) : t("Scheduled backups are off.")}{" "}
                  <Link to="/settings?tab=backup" className="font-medium underline underline-offset-4">
                    {t("Change")}
                  </Link>
                </p>
                {d.schedule.scheduled && !d.passphrase_set && <p>{t("They only open on this machine until you set a passphrase for them.")}</p>}
              </Notice>
              <Card>
                {d.items.length ? (
                  <Table>
                    <thead>
                      <tr>
                        <Th>{t("Made")}</Th>
                        <Th className="max-md:hidden">{t("Why")}</Th>
                        <Th className="max-md:hidden">{t("Size")}</Th>
                        <Th>{t("Opens")}</Th>
                        <Th>
                          <span className="sr-only">{t("Actions")}</span>
                        </Th>
                      </tr>
                    </thead>
                    <tbody>
                      {d.items.map((b) => (
                        <tr key={b.name}>
                          <Td className="whitespace-nowrap">{dateTime(b.created_at)}</Td>
                          <Td className="max-md:hidden">{t(reasons[b.reason] ?? b.reason)}</Td>
                          <Td className="tabular-nums max-md:hidden">{bytes(b.size)}</Td>
                          <Td>
                            <Badge tone={b.portable ? "good" : "neutral"}>{b.portable ? t("anywhere, with its passphrase") : t("on this hub only")}</Badge>
                          </Td>
                          <Td>
                            <div className="flex justify-end gap-1">
                              <Button asChild size="icon-sm" variant="ghost">
                                <a href={`/api/v1/backups/${b.name}`} download aria-label={t("Download")} title={t("Download")}>
                                  <Download />
                                </a>
                              </Button>
                              <Button size="sm" variant="outline" onClick={() => setRestoring(b)}>
                                <RotateCcw /> {t("Restore")}
                              </Button>
                              <Button
                                size="icon-sm"
                                variant="ghost"
                                aria-label={t("Delete")}
                                onClick={async () => {
                                  if (await confirm({ title: t("Delete this backup?"), text: dateTime(b.created_at), action: t("Delete"), danger: true })) {
                                    await run(() => api("DELETE", `/backups/${b.name}`));
                                    toast.success(t("Backup deleted"));
                                  }
                                }}
                              >
                                <Trash2 />
                              </Button>
                            </div>
                          </Td>
                        </tr>
                      ))}
                    </tbody>
                  </Table>
                ) : (
                  <Empty icon={Archive} title={t("No backups yet")} />
                )}
              </Card>
            </>
          )}
        </Loaded>
        <ConfigFile />
      </div>
      {creating && <Create onClose={() => setCreating(false)} />}
      {restoring && <Restore backup={restoring} onClose={() => setRestoring(null)} onRestart={() => setRestarting(true)} />}
    </>
  );
}
