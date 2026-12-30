import { ArrowLeft, KeyRound, Pencil, Plug, Power, RotateCcw, Unplug } from "lucide-react";
import { useState } from "react";
import { Link, Navigate, useNavigate, useParams, useSearchParams } from "react-router";
import { Field, Notice, PageHeader, Time, useConfirm } from "@/components/common";
import { Button } from "@/components/ui/button";
import { Card, CardHeader } from "@/components/ui/card";
import { Select, Tabs, TabsList, TabsTrigger } from "@/components/ui/controls";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { api, useAction, useApi } from "@/lib/api";
import { dateTime, ms } from "@/lib/format";
import { mark, useI18n } from "@/lib/i18n";
import { authNames, base, type Manager, type Target, useCatalog, useRun } from "@/lib/native";
import { useSession } from "@/lib/session";
import { Activity } from "./activity";
import { Commands } from "./console";
import { EventViewer, Logs } from "./events";
import { FileManager } from "./files";
import { FullControl, FullControlBadge } from "./full-control";
import { HostKey } from "./host-key";
import { Processes, Services } from "./manage";
import { managerNames } from "./page";
import { PermissionsDialog } from "./permissions";
import { Facts, FromServer, LinkBadge, Problem, ProfileBadge } from "./shared";
import { Applications, Packages, WindowsUpdates } from "./software";
import { SystemInformation } from "./system";
import { TargetEditor } from "./target-editor";
import { TargetMenu, useTargetActions } from "./targets";
import { ScheduledTasks } from "./tasks";
import { TerminalCount, Terminals } from "./terminals";

function PowerDialog({ target, onClose }: { target: Target; onClose: () => void }) {
  const { t } = useI18n();
  const win = target.manager === "windows";
  const { run, busy } = useRun(useConfirm());
  const [kind, setKind] = useState<"restart" | "shutdown">("restart");
  const [delay, setDelay] = useState(win ? "5" : "1");
  const [message, setMessage] = useState("");
  const minutes = Math.max(1, Number(delay) || 1);
  const go = async () => {
    const r = await run(
      win ? `windows_${kind}` : kind === "restart" ? "ssh_reboot" : "ssh_shutdown",
      target.id,
      win ? { delay_seconds: minutes * 60, ...(message.trim() && { message: message.trim() }) } : { delay_minutes: minutes },
      {
        title: kind === "restart" ? t("Restart {name}?", { name: target.name }) : t("Turn off {name}?", { name: target.name }),
        text: kind === "restart" ? t("In {n} minutes. Everything that runs on it stops.", { n: minutes }) : t("In {n} minutes. It does not start again by itself; somebody has to turn it on.", { n: minutes }),
        action: kind === "restart" ? t("Restart") : t("Turn off"),
      },
      t("Scheduled in {n} minutes", { n: minutes }),
    );
    if (r) onClose();
  };
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent
        title={t("Restart or turn off {name}", { name: target.name })}
        description={win ? t("People who are signed in see a message and have this time to save their work.") : undefined}
        footer={
          <>
            {win && (
              <Button variant="outline" className="me-auto" disabled={!!busy} onClick={() => void run("windows_cancel_shutdown", target.id, {}, { title: t("Cancel the waiting restart or shutdown?"), action: t("Cancel it") }, t("The restart or shutdown is cancelled"))}>
                {t("Cancel a waiting one")}
              </Button>
            )}
            <Button variant="destructive" busy={!!busy} onClick={go}>
              {kind === "restart" ? t("Restart") : t("Turn off")}
            </Button>
          </>
        }
      >
        <div className="space-y-4">
          <Field label={t("What to do")}>
            {(id) => (
              <Select
                id={id}
                value={kind}
                onChange={(v) => setKind(v as typeof kind)}
                options={[
                  { value: "restart", label: t("Restart") },
                  { value: "shutdown", label: t("Turn off") },
                ]}
              />
            )}
          </Field>
          <Field label={t("Wait this long (minutes)")}>{(id) => <Input id={id} type="number" min={1} max={1440} value={delay} onChange={(e) => setDelay(e.target.value)} />}</Field>
          {win && <Field label={t("Message for people who are signed in")}>{(id) => <Input id={id} maxLength={200} value={message} onChange={(e) => setMessage(e.target.value)} />}</Field>}
        </div>
      </DialogContent>
    </Dialog>
  );
}

function About({ target: x }: { target: Target }) {
  const { t } = useI18n();
  const { can } = useSession();
  const { run, busy } = useAction();
  const answer = (trust: boolean) => run(() => api("POST", `/native/targets/${x.id}/host-key`, { fingerprint: x.seen_fingerprint, trust }), trust ? t("The fingerprint is trusted now") : t("Dismissed. The hub still does not connect."));
  return (
    <div className="space-y-4">
      {can("admin") && x.seen_fingerprint && <HostKey fingerprint={x.seen_fingerprint} changed={!!x.fingerprint} old={x.fingerprint} busy={busy} onTrust={() => void answer(true)} onDismiss={() => void answer(false)} />}
      {x.enabled && x.connection?.state === "failed" && !x.seen_fingerprint && <Problem error={{ code: x.connection.code ?? "", message: x.connection.error ?? "" }} />}
      {x.limits.length > 0 && (
        <Notice tone="warning">
          <p className="font-medium">{t("What does not work here")}</p>
          {x.limits.map((l) => (
            <p key={l} dir="auto">
              {l}
            </p>
          ))}
        </Notice>
      )}
      {can("admin") && x.manager === "ssh" && (
        <Card className="px-4 py-1">
          <FullControl key={String(x.config.full_control)} target={x} />
        </Card>
      )}
      <Card>
        <CardHeader title={t("Connection")} className="pb-4" />
        <div className="px-4 pb-4">
          <Facts
            items={[
              [t("Description"), x.description],
              [t("Address"), x.local ? t("This computer") : <span className="ltr font-mono text-[13px]">{`${x.username}@${x.host}:${x.port}`}</span>],
              [t("Sign in with"), x.local ? null : `${t(authNames[x.auth])}${x.credential ? ` (${x.credential})` : ""}`],
              [t("Latency"), x.connection?.state === "connected" ? ms(x.connection.latency_ms) : null],
              [t("Last connection"), <Time at={x.last_connected_at} />],
              [t("Group"), x.group],
              [t("Tags"), x.tags.join(", ")],
              [t("Permission profile"), <ProfileBadge profile={x.profile} />],
              [t("Allowed folders"), x.config.allowed_paths.length ? <span className="ltr font-mono text-[13px]">{x.config.allowed_paths.join(", ")}</span> : x.profile === "administrator" ? t("Every folder") : t("None yet")],
              [t("Fingerprint"), x.fingerprint && <span className="ltr font-mono text-xs break-all">{x.fingerprint}</span>],
              [t("Confirmed by"), x.trusted_by && <><bdi>{x.trusted_by}</bdi> · <bdi>{dateTime(x.trusted_at!)}</bdi></>],
            ]}
          />
        </div>
      </Card>
    </div>
  );
}

type Tab = { key: string; label: string; operator?: boolean; admin?: boolean; count?: boolean; show: (t: Target) => React.ReactNode };
const tabs: Record<Manager, Tab[]> = {
  ssh: [
    { key: "overview", label: mark("Overview"), show: (t) => <div className="space-y-4"><About target={t} /><SystemInformation target={t} /></div> },
    { key: "terminal", label: mark("Terminal"), admin: true, count: true, show: (t) => <Terminals key={t.id} target={t} /> },
    { key: "processes", label: mark("Processes"), show: (t) => <Processes target={t} /> },
    { key: "services", label: mark("Services"), show: (t) => <Services target={t} /> },
    { key: "logs", label: mark("System log"), show: (t) => <Logs target={t} /> },
    { key: "packages", label: mark("Packages"), show: (t) => <Packages target={t} /> },
    { key: "files", label: mark("File Manager"), operator: true, show: (t) => <FileManager target={t} /> },
    { key: "commands", label: mark("Commands"), operator: true, show: (t) => <Commands target={t} /> },
    { key: "history", label: mark("Command History"), operator: true, show: (t) => <Activity manager="ssh" target={t.id} /> },
  ],
  windows: [
    { key: "overview", label: mark("Overview"), show: (t) => <div className="space-y-4"><About target={t} /><SystemInformation target={t} /></div> },
    { key: "processes", label: mark("Processes"), show: (t) => <Processes target={t} /> },
    { key: "services", label: mark("Services"), show: (t) => <Services target={t} /> },
    { key: "applications", label: mark("Applications"), show: (t) => <Applications target={t} /> },
    { key: "files", label: mark("File Manager"), operator: true, show: (t) => <FileManager target={t} /> },
    { key: "updates", label: mark("Windows Updates"), show: (t) => <WindowsUpdates target={t} /> },
    { key: "events", label: mark("Event Viewer"), show: (t) => <EventViewer target={t} /> },
    { key: "tasks", label: mark("Scheduled Tasks"), show: (t) => <ScheduledTasks target={t} /> },
    { key: "commands", label: mark("PowerShell"), operator: true, show: (t) => <Commands target={t} /> },
    { key: "history", label: mark("Command History"), operator: true, show: (t) => <Activity manager="windows" target={t.id} /> },
  ],
};

export function TargetPage({ manager }: { manager: Manager }) {
  const { t } = useI18n();
  const { can } = useSession();
  const { id } = useParams();
  const go = useNavigate();
  const [params, setParams] = useSearchParams();
  const every = (useCatalog().data?.refresh_secs ?? 15) * 1000;
  const q = useApi<Target>(`/native/targets/${id}`, { every });
  const act = useTargetActions(manager);
  const [open, setOpen] = useState<"edit" | "rights" | "power" | "">("");
  const mine = tabs[manager].filter((x) => can(x.admin ? "admin" : x.operator ? "operator" : "viewer"));
  const tab = mine.find((x) => x.key === params.get("tab")) ?? mine[0]!;
  if (q.data && q.data.manager !== manager) return <Navigate to={`${base[q.data.manager]}/${id}`} replace />;
  const x = q.data;
  const on = x?.connection?.state === "connected";
  return (
    <>
      <Link to={`${base[manager]}?tab=${manager === "ssh" ? "servers" : "computers"}`} className="mb-2 inline-flex items-center gap-1.5 text-sm text-muted-foreground hover:text-foreground">
        <ArrowLeft className="size-4 rtl:-scale-x-100" /> {t(managerNames[manager])}
      </Link>
      <PageHeader
        title={
          <span className="flex flex-wrap items-center gap-3">
            <span dir="auto">{x?.name ?? (manager === "ssh" ? t("Server") : t("Computer"))}</span> {x && <LinkBadge enabled={x.enabled} link={x.connection} />}
            {x && <FullControlBadge target={x} />}
          </span>
        }
        hint={x?.facts?.os}
      >
        {x && can("operator") && (
          <>
            {x.enabled && (
              <Button variant="outline" busy={act.busy} onClick={() => (on ? act.disconnect(x) : act.connect(x))}>
                {!act.busy && (on ? <Unplug /> : <Plug />)} {on ? t("Disconnect") : t("Connect")}
              </Button>
            )}
            {x.enabled && (
              <Button variant="outline" onClick={() => setOpen("power")}>
                <RotateCcw /> {t("Restart or turn off")}
              </Button>
            )}
            {can("admin") && (
              <>
                <Button variant="outline" onClick={() => setOpen("rights")}>
                  <KeyRound /> {t("Permissions")}
                </Button>
                <Button variant="outline" onClick={() => setOpen("edit")}>
                  <Pencil /> {t("Edit")}
                </Button>
              </>
            )}
            <TargetMenu target={x} onEdit={() => setOpen("edit")} onPermissions={() => setOpen("rights")} onGone={() => void go(`${base[manager]}?tab=${manager === "ssh" ? "servers" : "computers"}`)} />
          </>
        )}
      </PageHeader>
      <FromServer query={q}>
        {(x) =>
          !x.enabled ? (
            <div className="space-y-4">
              <Notice>
                <p>{t("This machine is turned off in the hub, so nothing connects to it.")}</p>
                {can("admin") && (
                  <Button size="sm" variant="outline" busy={act.busy} onClick={() => act.enable(x, true)}>
                    <Power /> {t("Turn on")}
                  </Button>
                )}
              </Notice>
              <About target={x} />
            </div>
          ) : (
            <>
              <Tabs value={tab.key} onValueChange={(v) => setParams({ tab: v }, { replace: true })}>
                <TabsList className="mb-4" aria-label={x.name}>
                  {mine.map((k) => (
                    <TabsTrigger key={k.key} value={k.key}>
                      {t(k.label)}
                      {k.count && <TerminalCount target={x} />}
                    </TabsTrigger>
                  ))}
                </TabsList>
              </Tabs>
              {tab.show(x)}
            </>
          )
        }
      </FromServer>
      {x && open === "edit" && <TargetEditor manager={manager} target={x} onClose={() => setOpen("")} />}
      {x && open === "rights" && <PermissionsDialog target={x} onClose={() => setOpen("")} />}
      {x && open === "power" && <PowerDialog target={x} onClose={() => setOpen("")} />}
    </>
  );
}
