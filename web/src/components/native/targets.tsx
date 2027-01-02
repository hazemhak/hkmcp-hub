import { Copy, Ellipsis, Import, KeyRound, Pencil, Plug, Plus, Power, RefreshCw, Trash2, Unplug, Zap } from "lucide-react";
import { useMemo, useState } from "react";
import { useNavigate, useSearchParams } from "react-router";
import { Field, Notice, SearchInput, Time, useConfirm } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Select } from "@/components/ui/controls";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import { Menu, MenuContent, MenuItem, MenuSeparator, MenuTrigger } from "@/components/ui/menu";
import { api, useAction, useApi } from "@/lib/api";
import { duration, ms } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { base, idName, web, type Link, type Manager, type Sample, type Target, useTargets } from "@/lib/native";
import { useSession } from "@/lib/session";
import { AccessBox, AccessBulk, AccessFilter, accessMatches } from "./access";
import { DeviceCard, DeviceCards, QuickOpen, useView, ViewSwitch } from "./cards";
import { type Column, DataTable } from "./data-table";
import { FullControlBadge } from "./full-control";
import { PermissionsDialog } from "./permissions";
import { FromServer, LinkBadge, Meter, NoTargets, TargetLink, words } from "./shared";
import { TargetEditor } from "./target-editor";
import { TerminalCount } from "./terminals";

export const worst = (s: Sample | null | undefined) => (s?.values.disks?.length ? Math.max(...s.values.disks.map((d) => d.percent)) : null);

/** Current load of the servers. Asked only while a page shows it. */
export function useStatus(m: Manager | null, every: number) {
  return useApi<Record<string, Link>>(m && `/native/status?manager=${m}`, { every, keep: true }).data ?? {};
}

export function useTargetActions(m: Manager) {
  const { t } = useI18n();
  const { run, busy } = useAction();
  const op = (what: string, x: Target) => api("POST", "/native/run", { op: `${m}_${what}`, params: { [idName[m]]: x.id } });
  return {
    busy,
    connect: (x: Target) => run(() => op("connect", x), t("{name} is connected", { name: x.name })),
    disconnect: (x: Target) => run(() => op("disconnect", x), t("{name} is disconnected", { name: x.name })),
    reconnect: (x: Target) => run(async () => (await op("disconnect", x), op("connect", x)), t("{name} is connected again", { name: x.name })),
    test: (x: Target) => run(() => op("test_connection", x), t("{name} answers", { name: x.name })),
    enable: (x: Target, enabled: boolean) => run(() => api("POST", `/native/targets/${x.id}/enabled`, { enabled }), enabled ? t("{name} is on", { name: x.name }) : t("{name} is off", { name: x.name })),
    duplicate: (x: Target) => run(() => api<Target>("POST", `/native/targets/${x.id}/duplicate`), t("Copied without its password or key")),
    remove: (x: Target) => run(async () => (await api("DELETE", `/native/targets/${x.id}`), true), t("{name} was removed", { name: x.name })),
  };
}

export function TargetMenu({ target: x, onEdit, onPermissions, onGone }: { target: Target; onEdit: () => void; onPermissions: () => void; onGone?: () => void }) {
  const { t } = useI18n();
  const { can } = useSession();
  const confirm = useConfirm();
  const act = useTargetActions(x.manager);
  const open = x.connection?.state === "connected";
  if (!can("operator")) return null;
  return (
    <Menu>
      <MenuTrigger asChild>
        <Button variant="ghost" size="icon-sm" busy={act.busy} aria-label={t("Actions for {name}", { name: x.name })}>
          {!act.busy && <Ellipsis />}
        </Button>
      </MenuTrigger>
      <MenuContent>
        {x.enabled && (
          <>
            {!open && !web(x.manager) && (
              <MenuItem onSelect={() => act.connect(x)}>
                <Plug /> {t("Connect")}
              </MenuItem>
            )}
            {open && !web(x.manager) && (
              <MenuItem onSelect={() => act.disconnect(x)}>
                <Unplug /> {t("Disconnect")}
              </MenuItem>
            )}
            {!web(x.manager) && (
              <MenuItem onSelect={() => act.reconnect(x)}>
                <RefreshCw /> {t("Reconnect")}
              </MenuItem>
            )}
            <MenuItem onSelect={() => act.test(x)}>
              <Zap /> {t("Test Connection")}
            </MenuItem>
          </>
        )}
        {can("admin") && (
          <>
            <MenuSeparator />
            <MenuItem onSelect={onEdit}>
              <Pencil /> {t("Edit")}
            </MenuItem>
            <MenuItem onSelect={onPermissions}>
              <KeyRound /> {t("Permissions")}
            </MenuItem>
            <MenuItem onSelect={() => act.duplicate(x)}>
              <Copy /> {t("Duplicate without secrets")}
            </MenuItem>
            <MenuItem onSelect={() => act.enable(x, !x.enabled)}>
              <Power /> {x.enabled ? t("Turn off") : t("Turn on")}
            </MenuItem>
            <MenuSeparator />
            <MenuItem
              className="text-destructive"
              onSelect={async () => {
                if (await confirm({ title: t("Remove {name}?", { name: x.name }), text: t("The hub forgets this machine, its permissions and its fingerprint. Nothing changes on the machine itself."), action: t("Remove"), danger: true })) if (await act.remove(x)) onGone?.();
              }}
            >
              <Trash2 /> {t("Remove")}
            </MenuItem>
          </>
        )}
      </MenuContent>
    </Menu>
  );
}

function ImportDialog({ onClose, onDone }: { onClose: () => void; onDone: (t: Target) => void }) {
  const { t } = useI18n();
  const { run, busy } = useAction();
  const servers = useTargets("ssh").data ?? [];
  const [from, setFrom] = useState("");
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent
        title={t("Use an SSH server as a Windows computer")}
        description={t("Address, account and fingerprint are taken over. Both use the same stored credential, so nothing secret is copied.")}
        footer={
          <Button
            busy={busy}
            disabled={!from}
            onClick={async () => {
              const r = await run(() => api<Target>("POST", "/native/import", { from }), t("Computer added"));
              if (r) onDone(r);
            }}
          >
            {t("Add as a computer")}
          </Button>
        }
      >
        {servers.length ? (
          <Field label={t("SSH server")} hint={t("It starts with the Monitoring profile.")}>
            {(id) => <Select id={id} value={from} onChange={setFrom} placeholder={t("Choose a server")} options={servers.map((s) => ({ value: s.id, label: `${s.name} (${s.host})` }))} />}
          </Field>
        ) : (
          <Notice>{t("There is no server in the SSH Manager yet.")}</Notice>
        )}
      </DialogContent>
    </Dialog>
  );
}

export function Targets({ manager, every }: { manager: Manager; every: number }) {
  const { t } = useI18n();
  const { can } = useSession();
  const go = useNavigate();
  const win = manager === "windows";
  const q = useTargets(manager);
  const live = useStatus(manager, every);
  const [text, setText] = useState("");
  const [group, setGroup] = useState("");
  const [state, setState] = useState("");
  const [access, setAccess] = useState("");
  const [view, setView] = useView(manager);
  const w = words(manager);
  const [params, setParams] = useSearchParams();
  const [editing, setEditing] = useState<Target | "new" | null>(params.get("add") && can("admin") ? "new" : null);
  const [rights, setRights] = useState<Target | null>(null);
  const [importing, setImporting] = useState(false);
  const closeEditor = () => {
    setEditing(null);
    if (params.has("add")) setParams((old) => (old.delete("add"), old), { replace: true });
  };
  const rows = useMemo(() => (q.data ?? []).map((x) => ({ ...x, connection: live[x.id] ?? x.connection, sample: live[x.id]?.sample ?? x.sample })), [q.data, live]);
  const groups = [...new Set(rows.map((x) => x.group).filter((g): g is string => !!g))].sort();
  const find = text.trim().toLowerCase();
  const shown = rows.filter(
    (x) =>
      (!group || x.group === group) &&
      accessMatches(access, x.mcp_enabled) &&
      (!state || (state === "off" ? !x.enabled : x.enabled && (x.connection?.state ?? "disconnected") === state)) &&
      (!find || [x.name, x.host, x.username, x.description, x.group, x.facts?.os, ...x.tags].some((v) => v && String(v).toLowerCase().includes(find))),
  );
  const v = (x: Target) => x.sample?.values;
  const columns: Column<Target>[] = [
    {
      key: "name",
      label: t(w.one),
      sort: (x) => x.name,
      cell: (x) => (
        <div className="min-w-32">
          <TargetLink manager={manager} id={x.id} name={x.name} />
          <FullControlBadge target={x} className="ms-2" />
          {manager === "ssh" && can("admin") && <TerminalCount target={x} />}
          {x.seen_fingerprint && (
            <Badge tone="warning" className="ms-2">
              {web(manager) ? t("Check certificate") : t("Check fingerprint")}
            </Badge>
          )}
          {x.tags.length > 0 && <p className="text-xs text-muted-foreground">{x.tags.join(" · ")}</p>}
        </div>
      ),
    },
    ...(web(manager) ? [] : [{ key: "open", label: t("Open"), cell: (x: Target) => <QuickOpen target={x} /> }]),
    { key: "mcp", label: t("MCP Access"), sort: (x) => Number(!x.mcp_enabled), cell: (x) => <AccessBox device={x} /> },
    { key: "host", label: win ? t("IP address") : t("Host"), sort: (x) => x.host, cell: (x) => (x.local ? t("This computer") : <span className="ltr font-mono text-[13px]">{x.host}</span>) },
    { key: "port", label: t("Port"), sort: (x) => x.port, cell: (x) => (x.local ? "–" : <span className="tabular-nums">{x.port}</span>) },
    ...(win
      ? ([
          { key: "edition", label: t("Edition"), sort: (x) => x.facts?.os, cell: (x) => <span className="whitespace-nowrap">{x.facts?.os?.replace(/^Microsoft /, "") ?? "–"}</span> },
          { key: "version", label: t("Version"), sort: (x) => x.facts?.version, cell: (x) => x.facts?.version ?? "–" },
          { key: "build", label: t("Build"), sort: (x) => x.facts?.build, cell: (x) => <span className="tabular-nums">{x.facts?.build ?? "–"}</span> },
        ] as Column<Target>[])
      : web(manager)
        ? ([
            { key: "model", label: t("Model"), sort: (x) => x.facts?.model, cell: (x) => <span className="ltr whitespace-nowrap">{x.facts?.model ?? "–"}</span> },
            { key: "os", label: t("Product"), sort: (x) => x.facts?.os, cell: (x) => <span className="whitespace-nowrap">{x.facts?.os ?? "–"}</span> },
          ] as Column<Target>[])
      : ([
          { key: "user", label: t("Username"), sort: (x) => x.username, cell: (x) => <span className="ltr">{x.username}</span> },
          { key: "os", label: t("Operating system"), sort: (x) => x.facts?.os, cell: (x) => <span className="whitespace-nowrap">{x.facts?.os ?? "–"}</span> },
        ] as Column<Target>[])),
    { key: "group", label: t("Group"), sort: (x) => x.group, cell: (x) => x.group ?? "–" },
    { key: "state", label: t("Status"), sort: (x) => (x.enabled ? (x.connection?.state ?? "disconnected") : "off"), cell: (x) => <LinkBadge enabled={x.enabled} link={x.connection} /> },
    ...(win ? [] : [{ key: "latency", label: t("Latency"), sort: (x: Target) => x.connection?.latency_ms, cell: (x: Target) => <span className="whitespace-nowrap">{ms(x.connection?.state === "connected" ? x.connection.latency_ms : null)}</span> }]),
    { key: "cpu", label: t("CPU"), sort: (x) => v(x)?.cpu?.percent, cell: (x) => <Meter label={t("CPU")} value={v(x)?.cpu?.percent} /> },
    { key: "ram", label: t("RAM"), sort: (x) => v(x)?.memory?.percent, cell: (x) => <Meter label={t("RAM")} value={v(x)?.memory?.percent} /> },
    { key: "disk", label: t("Disk"), sort: (x) => worst(x.sample), cell: (x) => <Meter label={t("Disk")} value={worst(x.sample)} /> },
    ...(win
      ? ([
          { key: "uptime", label: t("Uptime"), sort: (x) => v(x)?.uptime?.seconds, cell: (x) => <span className="whitespace-nowrap">{v(x)?.uptime ? duration(v(x)!.uptime!.seconds * 1000) : "–"}</span> },
          { key: "who", label: t("Logged-in user"), sort: (x) => v(x)?.user, cell: (x) => <span className="ltr">{v(x)?.user ?? "–"}</span> },
          { key: "updates", label: t("Pending updates"), sort: (x) => x.facts?.updates_pending, cell: (x) => (v(x)?.reboot?.pending ? <Badge tone="warning">{t("Restart needed")}</Badge> : (x.facts?.updates_pending ?? "–")) },
        ] as Column<Target>[])
      : []),
    { key: "last", label: t("Last connection"), sort: (x) => x.last_connected_at, cell: (x) => <Time at={x.last_connected_at} /> },
    { key: "actions", label: t("Actions"), quiet: true, cell: (x) => <TargetMenu target={x} onEdit={() => setEditing(x)} onPermissions={() => setRights(x)} /> },
  ];
  const card = (x: Target) => (
    <DeviceCard
      label={x.name}
      title={
        <>
          <TargetLink manager={manager} id={x.id} name={x.name} />
          {manager === "ssh" && can("admin") && <TerminalCount target={x} />}
          <p className="truncate text-xs text-muted-foreground">{x.local ? t("This computer") : <span className="ltr font-mono">{x.host}</span>}</p>
          <p className="truncate text-xs text-muted-foreground">
            <bdi>{[x.facts?.os?.replace(/^Microsoft /, ""), x.group, ...x.tags].filter(Boolean).join(" · ") || "–"}</bdi>
          </p>
        </>
      }
      menu={<TargetMenu target={x} onEdit={() => setEditing(x)} onPermissions={() => setRights(x)} />}
      badges={
        <>
          <LinkBadge enabled={x.enabled} link={x.connection} />
          <FullControlBadge target={x} />
          {x.seen_fingerprint && <Badge tone="warning">{web(manager) ? t("Check certificate") : t("Check fingerprint")}</Badge>}
          {v(x)?.reboot?.pending && <Badge tone="warning">{t("Restart needed")}</Badge>}
        </>
      }
      actions={web(manager) ? undefined : <QuickOpen target={x} wide />}
    >
      <dl className="space-y-1.5 text-[13px]">
        {(
          [
            [t("CPU"), v(x)?.cpu?.percent],
            [t("RAM"), v(x)?.memory?.percent],
            [t("Disk"), worst(x.sample)],
          ] as const
        ).map(([label, value]) => (
          <div key={label} className="grid grid-cols-[4rem_1fr] items-center gap-2">
            <dt className="text-muted-foreground">{label}</dt>
            <dd>
              <Meter wide label={label} value={value} />
            </dd>
          </div>
        ))}
      </dl>
      <div className="flex items-center justify-between gap-2 text-[13px]">
        <span className="text-muted-foreground">{t("MCP Access")}</span> <AccessBox device={x} />
      </div>
    </DeviceCard>
  );
  const add = can("admin") && (
    <>
      <Button onClick={() => setEditing("new")}>
        <Plus /> {t(w.add)}
      </Button>
      {win && (
        <Button variant="outline" onClick={() => setImporting(true)}>
          <Import /> {t("From an SSH server")}
        </Button>
      )}
    </>
  );
  return (
    <>
      <FromServer query={q}>
        {(all) =>
          all.length ? (
            <Card>
              <div className="flex flex-wrap items-center gap-2 p-4">
                <SearchInput value={text} onChange={setText} placeholder={t(w.search)} />
                <Select
                  aria-label={t("Status")}
                  className="w-40"
                  value={state}
                  onChange={setState}
                  options={[
                    { value: "", label: t("Any status") },
                    { value: "connected", label: t("Connected") },
                    { value: "disconnected", label: t("Disconnected") },
                    { value: "failed", label: t("Failed") },
                    { value: "off", label: t("Off") },
                  ]}
                />
                {groups.length > 0 && <Select aria-label={t("Group")} className="w-40" value={group} onChange={setGroup} options={[{ value: "", label: t("All groups") }, ...groups.map((g) => ({ value: g, label: g }))]} />}
                <AccessFilter value={access} onChange={setAccess} />
                <div className="ms-auto flex flex-wrap items-center gap-2">
                  <ViewSwitch value={view} onChange={setView} />
                  <AccessBulk devices={shown} />
                  {add}
                </div>
              </div>
              {view === "cards" ? (
                <DeviceCards rows={shown} empty={t("Nothing matches your search")}>
                  {card}
                </DeviceCards>
              ) : (
                <DataTable rows={shown} columns={columns} id={(x) => x.id} first={["name", 1]} onPick={(x) => go(`${base[manager]}/${x.id}`)} empty={t("Nothing matches your search")} />
              )}
            </Card>
          ) : (
            <NoTargets manager={manager}>
              <div className="flex flex-wrap justify-center gap-2">{add}</div>
            </NoTargets>
          )
        }
      </FromServer>
      {editing && <TargetEditor manager={manager} target={editing === "new" ? undefined : editing} onClose={closeEditor} />}
      {rights && <PermissionsDialog target={rights} onClose={() => setRights(null)} />}
      {importing && (
        <ImportDialog
          onClose={() => setImporting(false)}
          onDone={(x) => {
            setImporting(false);
            void go(`${base[manager]}/${x.id}`);
          }}
        />
      )}
    </>
  );
}
