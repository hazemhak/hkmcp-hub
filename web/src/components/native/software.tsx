import { ArrowUpCircle, Download, PackagePlus, Search, Trash2 } from "lucide-react";
import { useState } from "react";
import { Field, Notice, SearchInput, Time, useConfirm } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardHeader } from "@/components/ui/card";
import { Checkbox } from "@/components/ui/controls";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { bytes, date } from "@/lib/format";
import { mark, useI18n } from "@/lib/i18n";
import { type Target, useOp, useRun } from "@/lib/native";
import { useSession } from "@/lib/session";
import { JobDialog } from "./connections";
import { DataTable } from "./data-table";
import { Refresh } from "./manage";
import { FromServer } from "./shared";

/** Starts an installation and shows its output while it runs. */
function useInstall(target: Target) {
  const { run, busy } = useRun(useConfirm());
  const [job, setJob] = useState("");
  const start = async (op: string, params: Record<string, unknown>, ask: { title: string; text?: React.ReactNode; action: string }) => {
    const r = await run<{ job_id?: string }>(op, target.id, params, ask);
    if (r?.job_id) setJob(r.job_id);
    return r;
  };
  return { start, busy: !!busy, dialog: job && <JobDialog manager={target.manager} id={job} onClose={() => setJob("")} /> };
}

type Update = { name: string; package_id?: string; version?: string | null; available?: string | null; complete_id?: boolean };

/** Packages of a Linux server. */
export function Packages({ target }: { target: Target }) {
  const { t } = useI18n();
  const { can } = useSession();
  const [text, setText] = useState("");
  const [adding, setAdding] = useState("");
  const { start, busy, dialog } = useInstall(target);
  const updates = useOp<{ total: number; updates: Update[]; restart_needed: boolean }>("ssh_check_updates", target.id);
  const list = useOp<{ packages: { name: string; version: string }[]; total: number }>("ssh_list_packages", target.id, { filter: text.trim(), limit: 1000 }, { keep: true });
  const act = (action: string, packages: string[], title: string, button: string) => start("ssh_package_action", { action, ...(packages.length && { packages }) }, { title, text: t("On {machine}, with the package manager of the system.", { machine: target.name }), action: button });
  const change = can("operator");
  return (
    <div className="space-y-4">
      <Card>
        <CardHeader title={t("Available updates")} hint={t("As the server last knew. Reading the package lists again asks the internet.")} className="pb-3">
          {change && (
            <Button size="sm" variant="outline" disabled={busy} onClick={() => void act("refresh", [], t("Read the package lists again?"), t("Read again"))}>
              {t("Read package lists again")}
            </Button>
          )}
          {change && !!updates.data?.total && (
            <Button size="sm" disabled={busy} onClick={() => void act("upgrade_all", [], t("Update all {n} packages?", { n: updates.data!.total }), t("Update all"))}>
              <ArrowUpCircle /> {t("Update all")}
            </Button>
          )}
        </CardHeader>
        <FromServer query={updates} rows={2}>
          {(d) => (
            <>
              {d.restart_needed && <Notice tone="warning" className="mx-4 mb-3">{t("The server waits for a restart to finish earlier updates.")}</Notice>}
              <DataTable
                rows={d.updates}
                id={(u) => u.name}
                first={["name", 1]}
                empty={t("Everything is up to date")}
                columns={[
                  { key: "name", label: t("Package"), sort: (u) => u.name, cell: (u) => <span className="ltr font-mono text-[13px]">{u.name}</span> },
                  { key: "now", label: t("Installed"), cell: (u) => <span className="ltr text-[13px]">{u.version ?? "–"}</span> },
                  { key: "new", label: t("Available"), cell: (u) => <span className="ltr text-[13px]">{u.available ?? "–"}</span> },
                  {
                    key: "do",
                    label: t("Update"),
                    quiet: true,
                    cell: (u) =>
                      change && (
                        <Button size="sm" variant="ghost" disabled={busy} onClick={() => void act("upgrade", [u.name], t("Update {name}?", { name: u.name }), t("Update"))}>
                          <ArrowUpCircle /> {t("Update")}
                        </Button>
                      ),
                  },
                ]}
              />
            </>
          )}
        </FromServer>
      </Card>
      <Card>
        <CardHeader title={t("Installed packages")} className="pb-3">
          {change && (
            <form
              className="flex gap-2"
              onSubmit={async (e) => {
                e.preventDefault();
                const names = adding.trim().split(/\s+/).filter(Boolean);
                if (names.length && (await act("install", names, t("Install {name}?", { name: names.join(", ") }), t("Install")))) setAdding("");
              }}
            >
              <Input value={adding} aria-label={t("Package to install")} placeholder={t("Package to install")} className="ltr h-8 w-44" onChange={(e) => setAdding(e.target.value)} />
              <Button size="sm" type="submit" disabled={busy || !adding.trim()}>
                <PackagePlus /> {t("Install")}
              </Button>
            </form>
          )}
          <SearchInput value={text} onChange={setText} placeholder={t("Search packages")} />
        </CardHeader>
        <FromServer query={list}>
          {(d) => (
            <>
              {d.total > d.packages.length && <p className="px-4 pb-2 text-[13px] text-muted-foreground">{t("{shown} of {total} shown", { shown: d.packages.length, total: d.total })}</p>}
              <DataTable
                rows={d.packages}
                id={(p) => p.name + p.version}
                first={["name", 1]}
                empty={t("Nothing matches your search")}
                columns={[
                  { key: "name", label: t("Package"), sort: (p) => p.name, cell: (p) => <span className="ltr font-mono text-[13px]">{p.name}</span> },
                  { key: "version", label: t("Version"), cell: (p) => <span className="ltr text-[13px]">{p.version}</span> },
                  {
                    key: "do",
                    label: t("Remove"),
                    quiet: true,
                    cell: (p) =>
                      change && (
                        <Button size="sm" variant="ghost" disabled={busy} onClick={() => void act("remove", [p.name], t("Remove {name}?", { name: p.name }), t("Remove"))}>
                          <Trash2 /> {t("Remove")}
                        </Button>
                      ),
                  },
                ]}
              />
            </>
          )}
        </FromServer>
      </Card>
      {dialog}
    </div>
  );
}

type App = { name: string; version: string; publisher?: string | null; installed?: string | null; size?: number | null; scope: string };

/** WinGet needs the exact id of a package, which is not the name in the list. */
function PackageId({ kind, name, onGo, onClose }: { kind: "install" | "uninstall"; name?: string; onGo: (id: string, version: string) => Promise<unknown>; onClose: () => void }) {
  const { t } = useI18n();
  const [id, setId] = useState("");
  const [version, setVersion] = useState("");
  const [busy, setBusy] = useState(false);
  const install = kind === "install";
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent
        title={install ? t("Install an application") : t("Uninstall {name}", { name: name! })}
        description={t("The hub uses WinGet, which is part of Windows. It never installs another package manager.")}
        footer={
          <Button
            type="submit"
            form="native-package"
            variant={install ? "default" : "destructive"}
            busy={busy}
            disabled={!id.trim()}
          >
            {install ? t("Install") : t("Uninstall")}
          </Button>
        }
      >
        <form
          id="native-package"
          className="space-y-4"
          onSubmit={async (e) => {
            e.preventDefault();
            setBusy(true);
            const ok = await onGo(id.trim(), version.trim());
            setBusy(false);
            if (ok) onClose();
          }}
        >
          <Field label={t("WinGet package id")} hint={install ? t("Such as Mozilla.Firefox. The command winget search finds it.") : t("The command winget list shows the id of every installed application.")} required>
            {(x) => <Input id={x} autoFocus value={id} className="ltr" spellCheck={false} onChange={(e) => setId(e.target.value)} />}
          </Field>
          {install && <Field label={t("Version")} hint={t("Leave empty for the newest.")}>{(x) => <Input id={x} value={version} className="ltr" onChange={(e) => setVersion(e.target.value)} />}</Field>}
        </form>
      </DialogContent>
    </Dialog>
  );
}

export function Applications({ target }: { target: Target }) {
  const { t } = useI18n();
  const { can } = useSession();
  const change = can("operator");
  const winget = !!target.facts?.winget;
  const [text, setText] = useState("");
  const [asking, setAsking] = useState<{ kind: "install" | "uninstall"; name?: string } | null>(null);
  const { start, busy, dialog } = useInstall(target);
  const list = useOp<{ applications: App[] }>("windows_list_applications", target.id, { limit: 1000 });
  const updates = useOp<{ total: number; updates: Update[] }>("windows_check_app_updates", target.id, {}, { manual: true });
  const find = text.trim().toLowerCase();
  const on = t("On {machine}.", { machine: target.name });
  return (
    <div className="space-y-4">
      {!winget && target.facts && <Notice tone="warning">{t("WinGet is not available to this account on this computer. Applications can be listed, but not installed, updated or removed.")}</Notice>}
      {winget && (
        <Card>
          <CardHeader title={t("Application updates")} hint={t("Asks the package sources of WinGet, which takes some seconds.")} className="pb-4">
            <Button size="sm" variant="outline" busy={updates.isFetching} onClick={() => void updates.refetch()}>
              <Search /> {t("Look for updates")}
            </Button>
          </CardHeader>
          {(updates.data || updates.error) && (
            <FromServer query={updates}>
              {(d) => (
                <DataTable
                  rows={d.updates}
                  id={(u) => u.package_id!}
                  first={["name", 1]}
                  empty={t("Everything is up to date")}
                  columns={[
                    { key: "name", label: t("Name"), sort: (u) => u.name, cell: (u) => <span dir="auto">{u.name}</span> },
                    { key: "id", label: t("WinGet package id"), className: "max-md:hidden", cell: (u) => <span className="ltr font-mono text-[13px]">{u.package_id}</span> },
                    { key: "now", label: t("Installed"), cell: (u) => <span className="ltr text-[13px]">{u.version}</span> },
                    { key: "new", label: t("Available"), cell: (u) => <span className="ltr text-[13px]">{u.available}</span> },
                    {
                      key: "do",
                      label: t("Update"),
                      quiet: true,
                      cell: (u) =>
                        change &&
                        u.complete_id && (
                          <Button size="sm" variant="ghost" disabled={busy} onClick={() => void start("windows_update_application", { package_id: u.package_id }, { title: t("Update {name}?", { name: u.name }), text: on, action: t("Update") })}>
                            <ArrowUpCircle /> {t("Update")}
                          </Button>
                        ),
                    },
                  ]}
                />
              )}
            </FromServer>
          )}
        </Card>
      )}
      <Card>
        <div className="flex flex-wrap items-center gap-2 p-4">
          <SearchInput value={text} onChange={setText} placeholder={t("Search applications")} />
          <div className="ms-auto flex flex-wrap gap-2">
            {change && winget && (
              <Button variant="outline" disabled={busy} onClick={() => setAsking({ kind: "install" })}>
                <PackagePlus /> {t("Install")}
              </Button>
            )}
            <Refresh busy={list.isFetching} onClick={() => void list.refetch()} />
          </div>
        </div>
        <FromServer query={list}>
          {(d) => (
            <DataTable
              rows={d.applications.filter((a) => !find || `${a.name} ${a.publisher ?? ""}`.toLowerCase().includes(find))}
              id={(a) => a.name + a.version + a.scope}
              first={["name", 1]}
              empty={t("Nothing matches your search")}
              columns={[
                { key: "name", label: t("Name"), sort: (a) => a.name, cell: (a) => <span className="font-medium" dir="auto">{a.name}</span> },
                { key: "version", label: t("Version"), cell: (a) => <span className="ltr text-[13px]">{a.version || "–"}</span> },
                { key: "publisher", label: t("Publisher"), className: "max-md:hidden", sort: (a) => a.publisher, cell: (a) => <span dir="auto">{a.publisher ?? "–"}</span> },
                { key: "size", label: t("Size"), className: "max-md:hidden", sort: (a) => a.size, cell: (a) => (a.size ? bytes(a.size) : "–") },
                { key: "scope", label: t("For"), className: "max-md:hidden", sort: (a) => a.scope, cell: (a) => (a.scope === "user" ? t("This account") : t("Everyone")) },
                {
                  key: "do",
                  label: t("Uninstall"),
                  quiet: true,
                  cell: (a) =>
                    change &&
                    winget && (
                      <Button size="sm" variant="ghost" disabled={busy} onClick={() => setAsking({ kind: "uninstall", name: a.name })}>
                        <Trash2 /> {t("Uninstall")}
                      </Button>
                    ),
                },
              ]}
            />
          )}
        </FromServer>
      </Card>
      {asking && (
        <PackageId
          {...asking}
          onClose={() => setAsking(null)}
          onGo={(id, version) =>
            asking.kind === "install"
              ? start("windows_install_application", { package_id: id, ...(version && { version }) }, { title: t("Install {name}?", { name: id }), text: on, action: t("Install") })
              : start("windows_uninstall_application", { package_id: id }, { title: t("Uninstall {name}?", { name: id }), text: on, action: t("Uninstall") })
          }
        />
      )}
      {dialog}
    </div>
  );
}

type WinUpdate = { id: string; title: string; kb: string[]; severity?: string | null; size: number; downloaded: boolean; driver: boolean; optional: boolean; reboot: boolean; categories: string[] };
type Past = { title: string; date: number; action: string; result: string; error?: string | null };
export const updateResults: Record<string, { label: string; tone: "good" | "bad" | "warning" | "neutral" }> = {
  installed: { label: mark("Installed"), tone: "good" },
  "installed with errors": { label: mark("Installed with errors"), tone: "warning" },
  failed: { label: mark("Failed"), tone: "bad" },
  aborted: { label: mark("Cancelled"), tone: "neutral" },
  "in progress": { label: mark("Running"), tone: "neutral" },
};

export function WindowsUpdates({ target }: { target: Target }) {
  const { t } = useI18n();
  const { can } = useSession();
  const [picked, setPicked] = useState<string[]>([]);
  const { start, busy, dialog } = useInstall(target);
  const check = useOp<{ checked_at: number; updates: WinUpdate[] }>("windows_check_updates", target.id, {}, { manual: true });
  const past = useOp<{ history: Past[]; installed: { kb: string; kind: string; installed?: number | null }[] }>("windows_update_history", target.id, { limit: 100 });
  const reboot = useOp<{ pending: boolean; reasons: string[] }>("windows_pending_reboot", target.id);
  const change = can("operator");
  return (
    <div className="space-y-4">
      {reboot.data?.pending && (
        <Notice tone="warning">
          <p className="font-medium">{t("Windows waits for a restart")}</p>
          {reboot.data.reasons.map((r) => (
            <p key={r} dir="auto">
              {r}
            </p>
          ))}
          <p>{t("The hub never restarts it by itself. You can schedule a restart on the computer's own page.")}</p>
        </Notice>
      )}
      <Card>
        <CardHeader
          title={t("Pending updates")}
          hint={check.data ? <>{t("Checked")} <Time at={check.data.checked_at} /></> : target.facts?.updates_checked_at ? <>{t("{n} were waiting at the last check", { n: target.facts.updates_pending })}, <Time at={target.facts.updates_checked_at} /></> : t("Windows Update is asked only when you press the button. It can take a minute.")}
          className="pb-4"
        >
          <Button size="sm" variant="outline" busy={check.isFetching} onClick={() => (setPicked([]), void check.refetch())}>
            <Search /> {t("Look for updates")}
          </Button>
          {change && picked.length > 0 && (
            <Button size="sm" disabled={busy} onClick={() => void start("windows_install_updates", { update_ids: picked }, { title: t("Install {n} updates?", { n: picked.length }), text: t("On {machine}. The computer is not restarted; Windows may ask for that later.", { machine: target.name }), action: t("Install") })}>
              <Download /> {t("Install {n} chosen", { n: picked.length })}
            </Button>
          )}
        </CardHeader>
        {(check.data || check.error) && (
          <FromServer query={check}>
            {(d) => (
              <DataTable
                rows={d.updates}
                id={(u) => u.id}
                empty={t("Everything is up to date")}
                columns={[
                  {
                    key: "pick",
                    label: t("Choose"),
                    quiet: true,
                    cell: (u) => change && <Checkbox aria-label={u.title} checked={picked.includes(u.id)} onCheckedChange={(v) => setPicked(v ? [...picked, u.id] : picked.filter((x) => x !== u.id))} />,
                  },
                  {
                    key: "title",
                    label: t("Update"),
                    sort: (u) => u.title,
                    cell: (u) => (
                      <div className="min-w-52">
                        <p dir="auto">{u.title}</p>
                        <p className="mt-1 flex flex-wrap gap-1.5">
                          {u.kb.map((k) => (
                            <Badge key={k}>{k}</Badge>
                          ))}
                          {u.driver && <Badge>{t("Driver")}</Badge>}
                          {u.optional && <Badge>{t("Optional")}</Badge>}
                          {u.reboot && <Badge tone="warning">{t("May need a restart")}</Badge>}
                          {u.downloaded && <Badge tone="good">{t("Downloaded")}</Badge>}
                        </p>
                      </div>
                    ),
                  },
                  { key: "severity", label: t("Severity"), sort: (u) => u.severity, cell: (u) => u.severity || "–" },
                  { key: "size", label: t("Size"), sort: (u) => u.size, cell: (u) => (u.size ? bytes(u.size) : "–") },
                ]}
              />
            )}
          </FromServer>
        )}
      </Card>
      <FromServer query={past}>
        {(d) => (
          <>
            <Card>
              <CardHeader title={t("Update history")} className="pb-3" />
              <DataTable
                rows={d.history}
                id={(h) => h.date + h.title}
                first={["date", -1]}
                empty={t("Windows has no history of updates")}
                columns={[
                  { key: "date", label: t("Date"), sort: (h) => h.date, cell: (h) => <Time at={h.date} /> },
                  { key: "title", label: t("Update"), sort: (h) => h.title, cell: (h) => <span dir="auto">{h.title}</span> },
                  { key: "action", label: t("Action"), className: "max-md:hidden", cell: (h) => (h.action === "remove" ? t("Remove") : t("Install")) },
                  {
                    key: "result",
                    label: t("Result"),
                    sort: (h) => h.result,
                    cell: (h) => (
                      <span className="inline-flex items-center gap-2">
                        <Badge tone={updateResults[h.result]?.tone}>{updateResults[h.result] ? t(updateResults[h.result]!.label) : h.result}</Badge>
                        {h.error && <span className="ltr font-mono text-xs text-muted-foreground">{h.error}</span>}
                      </span>
                    ),
                  },
                ]}
              />
            </Card>
            <Card>
              <CardHeader title={t("Installed updates")} hint={t("Updates of Windows itself")} className="pb-3" />
              <DataTable
                rows={d.installed}
                id={(x) => x.kb}
                first={["at", -1]}
                empty={t("Windows lists none")}
                columns={[
                  { key: "kb", label: t("Number"), sort: (x) => x.kb, cell: (x) => x.kb },
                  { key: "kind", label: t("Kind"), sort: (x) => x.kind, cell: (x) => <span dir="auto">{x.kind || "–"}</span> },
                  { key: "at", label: t("Installed"), sort: (x) => x.installed, cell: (x) => (x.installed ? date(x.installed) : "–") },
                ]}
              />
            </Card>
          </>
        )}
      </FromServer>
      {dialog}
    </div>
  );
}
