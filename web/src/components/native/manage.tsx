import { Ban, CircleStop, Ellipsis, Info, Play, RefreshCw, RotateCcw, Square } from "lucide-react";
import { useState } from "react";
import { Field, Notice, SearchInput, Time, useConfirm } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Select } from "@/components/ui/controls";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Menu, MenuContent, MenuItem, MenuSeparator, MenuTrigger } from "@/components/ui/menu";
import { bytes, dateTime, number } from "@/lib/format";
import { mark, useI18n } from "@/lib/i18n";
import { type Target, useCatalog, useOp, useRun } from "@/lib/native";
import { useSession } from "@/lib/session";
import { DataTable } from "./data-table";
import { Facts, FromServer } from "./shared";

export function Refresh({ busy, onClick }: { busy: boolean; onClick: () => void }) {
  const { t } = useI18n();
  return (
    <Button variant="outline" busy={busy} onClick={onClick}>
      {!busy && <RefreshCw />} {t("Refresh")}
    </Button>
  );
}

type Process = { pid: number; name: string; cpu: number | null; memory: number | null; started_at: number | null; user?: string | null; owner?: string | null; command?: string | null; session?: number; critical?: boolean };

function StartProgram({ target, onClose }: { target: Target; onClose: () => void }) {
  const { t } = useI18n();
  const { run, busy } = useRun(useConfirm());
  const [path, setPath] = useState("");
  const [args, setArgs] = useState("");
  const [dir, setDir] = useState("");
  const list = args.split("\n").filter((x) => x !== "");
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent
        title={t("Start a program")}
        footer={
          <Button
            busy={!!busy}
            disabled={!path.trim()}
            onClick={async () => {
              const r = await run("windows_start_application", target.id, { path: path.trim(), ...(list.length && { arguments: list }), ...(dir.trim() && { directory: dir.trim() }) }, { title: t("Start this program on {name}?", { name: target.name }), text: <span className="ltr font-mono break-all">{[path, ...list].join(" ")}</span>, action: t("Start") }, t("Started"));
              if (r) onClose();
            }}
          >
            <Play /> {t("Start")}
          </Button>
        }
      >
        <div className="space-y-4">
          <Notice>{t("It runs in the background and does not appear on the desktop of the person at the computer. Programs with windows are of no use this way.")}</Notice>
          <Field label={t("Full path of the program")} required>
            {(id) => <Input id={id} value={path} className="ltr font-mono text-[13px]" placeholder="C:\Program Files\App\app.exe" spellCheck={false} onChange={(e) => setPath(e.target.value)} />}
          </Field>
          <Field label={t("Arguments")} hint={t("One per line. Spaces need no quotes.")}>
            {(id) => <textarea id={id} rows={3} value={args} className="ltr w-full rounded-lg border border-input bg-card px-3 py-2 font-mono text-[13px] outline-none focus-visible:ring-2 focus-visible:ring-ring" spellCheck={false} onChange={(e) => setArgs(e.target.value)} />}
          </Field>
          <Field label={t("Working directory")}>{(id) => <Input id={id} value={dir} className="ltr font-mono text-[13px]" spellCheck={false} onChange={(e) => setDir(e.target.value)} />}</Field>
        </div>
      </DialogContent>
    </Dialog>
  );
}

function ProcessInfo({ target, pid, onClose }: { target: Target; pid: number; onClose: () => void }) {
  const { t } = useI18n();
  const q = useOp<any>("windows_process_info", target.id, { pid });
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="max-w-2xl" title={t("Process {pid}", { pid })}>
        <FromServer query={q}>
          {(p) => (
            <Facts
              items={[
                [t("Name"), p.name],
                [t("Process owner"), p.owner ?? p.user],
                [t("CPU"), p.cpu == null ? null : `${number(p.cpu, 1)}%`],
                [t("Memory"), p.memory && bytes(p.memory)],
                [t("Started"), p.started_at && dateTime(p.started_at)],
                [t("Session"), p.session],
                [t("Program file"), p.path && <span className="ltr">{p.path}</span>],
                [t("Command line"), p.command && <span className="ltr font-mono text-[13px]">{p.command}</span>],
              ]}
            />
          )}
        </FromServer>
      </DialogContent>
    </Dialog>
  );
}

/** A list of processes like the one in Task Manager. */
export function Processes({ target }: { target: Target }) {
  const { t } = useI18n();
  const { can } = useSession();
  const win = target.manager === "windows";
  const every = (useCatalog().data?.refresh_secs ?? 15) * 1000;
  const [text, setText] = useState("");
  const [starting, setStarting] = useState(false);
  const [info, setInfo] = useState(0);
  const { run, busy } = useRun(useConfirm());
  const q = useOp<{ processes: Process[]; total: number }>(`${target.manager}_list_processes`, target.id, { limit: 1000 }, { every });
  const find = text.trim().toLowerCase();
  const stop = (p: Process, action: "terminate" | "kill") =>
    run(
      win ? "windows_stop_process" : "ssh_process_action",
      target.id,
      { pid: p.pid, name: p.name, ...(!win && { action }) },
      { title: t("Stop {name}?", { name: p.name }), text: win || action === "kill" ? t("Process {pid} on {machine} ends at once. Unsaved work in it is lost.", { pid: p.pid, machine: target.name }) : t("Process {pid} on {machine} is asked to end.", { pid: p.pid, machine: target.name }), action: t("Stop") },
      t("{name} was stopped", { name: p.name }),
    );
  return (
    <Card>
      <div className="flex flex-wrap items-center gap-2 p-4">
        <SearchInput value={text} onChange={setText} placeholder={t("Search processes")} />
        <div className="ms-auto flex flex-wrap gap-2">
          {win && can("operator") && (
            <Button variant="outline" onClick={() => setStarting(true)}>
              <Play /> {t("Start a program")}
            </Button>
          )}
          <Refresh busy={q.isFetching} onClick={() => void q.refetch()} />
        </div>
      </div>
      <FromServer query={q}>
        {(d) => (
          <>
            {d.total > d.processes.length && <p className="px-4 pb-2 text-[13px] text-muted-foreground">{t("The busiest {n} of {total} are shown.", { n: d.processes.length, total: d.total })}</p>}
            <DataTable
              rows={d.processes.filter((p) => !find || `${p.name} ${p.pid} ${p.user ?? p.owner ?? ""} ${p.command ?? ""}`.toLowerCase().includes(find))}
              id={(p) => p.pid}
              first={["cpu", -1]}
              empty={t("Nothing matches your search")}
              columns={[
                {
                  key: "name",
                  label: t("Name"),
                  sort: (p) => p.name,
                  cell: (p) => (
                    <div className="max-w-80 min-w-36">
                      <span className="ltr block truncate font-medium">{p.name}</span>
                      {p.command && p.command !== p.name && <span className="ltr block truncate text-xs text-muted-foreground">{p.command}</span>}
                    </div>
                  ),
                },
                { key: "pid", label: t("Process ID"), sort: (p) => p.pid, cell: (p) => <span className="tabular-nums">{p.pid}</span> },
                { key: "cpu", label: t("CPU"), sort: (p) => p.cpu, cell: (p) => <span className="tabular-nums">{p.cpu == null ? "–" : `${number(p.cpu, 1)}%`}</span> },
                { key: "memory", label: t("Memory"), sort: (p) => p.memory, cell: (p) => <span className="whitespace-nowrap tabular-nums">{p.memory == null ? "–" : bytes(p.memory)}</span> },
                { key: "user", label: t("Process owner"), className: "max-md:hidden", sort: (p) => p.user ?? p.owner, cell: (p) => <span className="ltr">{p.user ?? p.owner ?? "–"}</span> },
                { key: "at", label: t("Started"), className: "max-md:hidden", sort: (p) => p.started_at, cell: (p) => (p.started_at ? <Time at={p.started_at} /> : "–") },
                {
                  key: "do",
                  label: t("Actions"),
                  quiet: true,
                  cell: (p) =>
                    win || (can("operator") && p.pid > 1) ? (
                      <Menu>
                        <MenuTrigger asChild>
                          <Button variant="ghost" size="icon-sm" aria-label={t("Actions for {name}", { name: `${p.name} ${p.pid}` })} disabled={!!busy}>
                            <Ellipsis />
                          </Button>
                        </MenuTrigger>
                        <MenuContent>
                          {win && (
                            <MenuItem onSelect={() => setInfo(p.pid)}>
                              <Info /> {t("Details")}
                            </MenuItem>
                          )}
                          {can("operator") && win && p.pid > 4 && (
                            <>
                              <MenuItem
                                onSelect={() =>
                                  void run("windows_restart_application", target.id, { pid: p.pid, name: p.name }, { title: t("Restart {name}?", { name: p.name }), text: t("It is stopped and started again in the background, with the same command line. Its window does not come back. Unsaved work is lost."), action: t("Restart") }, t("{name} was restarted", { name: p.name }))
                                }
                              >
                                <RotateCcw /> {t("Restart")}
                              </MenuItem>
                              <MenuSeparator />
                              <MenuItem className="text-destructive" onSelect={() => void stop(p, "kill")}>
                                <CircleStop /> {t("Stop")}
                              </MenuItem>
                            </>
                          )}
                          {can("operator") && !win && (
                            <>
                              <MenuItem onSelect={() => void stop(p, "terminate")}>
                                <Square /> {t("Ask to end")}
                              </MenuItem>
                              <MenuItem className="text-destructive" onSelect={() => void stop(p, "kill")}>
                                <Ban /> {t("End by force")}
                              </MenuItem>
                            </>
                          )}
                        </MenuContent>
                      </Menu>
                    ) : null,
                },
              ]}
            />
          </>
        )}
      </FromServer>
      {starting && <StartProgram target={target} onClose={() => setStarting(false)} />}
      {info > 0 && <ProcessInfo target={target} pid={info} onClose={() => setInfo(0)} />}
    </Card>
  );
}

const startups: Record<string, string> = { automatic: mark("Automatic"), automatic_delayed: mark("Automatic (delayed)"), manual: mark("Manual"), disabled: mark("Disabled") };
const serviceStates: Record<string, { label: string; tone: "good" | "bad" | "neutral" | "warning" }> = {
  running: { label: mark("Running"), tone: "good" },
  active: { label: mark("Running"), tone: "good" },
  stopped: { label: mark("Stopped"), tone: "neutral" },
  inactive: { label: mark("Stopped"), tone: "neutral" },
  failed: { label: mark("Failed"), tone: "bad" },
};
type Service = { name: string; display_name?: string; state: string; detail?: string | null; startup?: string | null; description?: string | null; pid?: number | null };
const isUp = (s: Service) => s.state === "running" || s.state === "active";

function ServiceState({ state }: { state: string }) {
  const { t } = useI18n();
  const s = serviceStates[state];
  return <Badge tone={s?.tone}>{s ? t(s.label) : state}</Badge>;
}

function ServiceDialog({ target, name, onClose }: { target: Target; name: string; onClose: () => void }) {
  const { t } = useI18n();
  const { can } = useSession();
  const win = target.manager === "windows";
  const { run, busy } = useRun(useConfirm());
  const q = useOp<any>(win ? "windows_service_info" : "ssh_service_status", target.id, { service: name });
  const list = (v: unknown) => (Array.isArray(v) && v.length ? v.map((x) => (typeof x === "string" ? x : (x.display_name ?? x.name))).join(", ") : null);
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="max-w-2xl" title={<span className="ltr">{name}</span>}>
        <FromServer query={q}>
          {(s) => (
            <div className="space-y-5">
              <Facts
                items={[
                  [t("Display name"), s.display_name],
                  [t("Description"), s.description],
                  [t("Status"), <ServiceState state={s.state} />],
                  [t("Details"), s.detail],
                  [t("Startup type"), s.startup && t(startups[s.startup] ?? s.startup)],
                  [t("Account"), s.account],
                  [t("Process ID"), s.pid],
                  [t("Memory"), s.memory && bytes(s.memory)],
                  [t("Running since"), s.since],
                  [t("Last exit code"), s.exit_code],
                  [t("Program file"), s.path && <span className="ltr font-mono text-[13px]">{s.path}</span>],
                  [t("Depends on"), list(s.depends_on)],
                  [t("Needed by"), list(s.needed_by)],
                ]}
              />
              {win && can("operator") && startups[s.startup] && (
                <Field label={t("Change the startup type")}>
                  {(id) => (
                    <Select
                      id={id}
                      className="max-w-64"
                      disabled={!!busy}
                      value={s.startup}
                      onChange={(startup) => void run("windows_set_service_startup", target.id, { service: name, startup }, { title: t("Change how {name} starts?", { name }), text: t("From {a} to {b}, on {machine}.", { a: t(startups[s.startup]!), b: t(startups[startup]!), machine: target.name }), action: t("Change") }, t("Startup type changed"))}
                      options={Object.entries(startups).map(([value, label]) => ({ value, label: t(label) }))}
                    />
                  )}
                </Field>
              )}
            </div>
          )}
        </FromServer>
      </DialogContent>
    </Dialog>
  );
}

export function Services({ target }: { target: Target }) {
  const { t } = useI18n();
  const { can } = useSession();
  const [text, setText] = useState("");
  const [state, setState] = useState("");
  const [open, setOpen] = useState("");
  const { run, busy } = useRun(useConfirm());
  const q = useOp<{ services: Service[] }>(`${target.manager}_list_services`, target.id, { limit: 1000 });
  const find = text.trim().toLowerCase();
  const act = (s: Service, action: "start" | "stop" | "restart") =>
    run(
      `${target.manager}_service_action`,
      target.id,
      { service: s.name, action },
      {
        title: action === "start" ? t("Start {name}?", { name: s.name }) : action === "stop" ? t("Stop {name}?", { name: s.name }) : t("Restart {name}?", { name: s.name }),
        text: t("On {machine}. What depends on this service is interrupted.", { machine: target.name }),
        action: action === "start" ? t("Start") : action === "stop" ? t("Stop") : t("Restart"),
      },
      t("Done"),
    );
  return (
    <Card>
      <div className="flex flex-wrap items-center gap-2 p-4">
        <SearchInput value={text} onChange={setText} placeholder={t("Search services")} />
        <Select
          aria-label={t("Status")}
          className="w-40"
          value={state}
          onChange={setState}
          options={[
            { value: "", label: t("Any status") },
            { value: "up", label: t("Running") },
            { value: "down", label: t("Not running") },
          ]}
        />
        <div className="ms-auto">
          <Refresh busy={q.isFetching} onClick={() => void q.refetch()} />
        </div>
      </div>
      <FromServer query={q}>
        {(d) => (
          <DataTable
            rows={d.services.filter((s) => (!state || isUp(s) === (state === "up")) && (!find || `${s.name} ${s.display_name ?? ""} ${s.description ?? ""}`.toLowerCase().includes(find)))}
            id={(s) => s.name}
            first={["name", 1]}
            onPick={(s) => setOpen(s.name)}
            empty={t("Nothing matches your search")}
            columns={[
              {
                key: "name",
                label: t("Name"),
                sort: (s) => s.display_name ?? s.name,
                cell: (s) => (
                  <button type="button" onClick={() => setOpen(s.name)} className="block max-w-96 min-w-40 text-start outline-none hover:underline focus-visible:underline">
                    <span className="block truncate font-medium" dir="auto">
                      {s.display_name ?? s.name}
                    </span>
                    <span className="block truncate text-xs text-muted-foreground" dir="auto">
                      {s.description || (s.display_name ? s.name : "")}
                    </span>
                  </button>
                ),
              },
              { key: "state", label: t("Status"), sort: (s) => s.state, cell: (s) => <ServiceState state={s.state} /> },
              { key: "startup", label: t("Startup type"), sort: (s) => s.startup, cell: (s) => (s.startup ? t(startups[s.startup] ?? s.startup) : "–") },
              {
                key: "do",
                label: t("Actions"),
                quiet: true,
                cell: (s) =>
                  can("operator") && (
                    <div className="flex justify-end gap-1">
                      {!isUp(s) && (
                        <Button size="sm" variant="ghost" disabled={!!busy || s.startup === "disabled"} onClick={() => void act(s, "start")}>
                          <Play /> {t("Start")}
                        </Button>
                      )}
                      {isUp(s) && (
                        <>
                          <Button size="sm" variant="ghost" disabled={!!busy} onClick={() => void act(s, "restart")}>
                            <RotateCcw /> {t("Restart")}
                          </Button>
                          <Button size="sm" variant="ghost" disabled={!!busy} onClick={() => void act(s, "stop")}>
                            <Square /> {t("Stop")}
                          </Button>
                        </>
                      )}
                    </div>
                  ),
              },
            ]}
          />
        )}
      </FromServer>
      {open && <ServiceDialog target={target} name={open} onClose={() => setOpen("")} />}
    </Card>
  );
}
