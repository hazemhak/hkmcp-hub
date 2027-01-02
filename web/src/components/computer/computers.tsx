import { CircleArrowUp, EllipsisVertical, LockOpen, Pencil, Power, ScreenShare, ShieldCheck, ShieldOff, Trash2 } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { CopyButton, Field, Loading, Notice, Time, useConfirm } from "@/components/common";
import { AccessBadge, AccessBox, AccessBulk, AccessFilter, accessMatches, AccessRow, useAccess } from "@/components/native/access";
import { PendingApprovals } from "@/components/native/approvals";
import { DeviceCard, DeviceCards, LiveButton, useView, ViewSwitch } from "@/components/native/cards";
import { DataTable } from "@/components/native/data-table";
import { Facts, Meter, used } from "@/components/native/shared";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Menu, MenuContent, MenuItem, MenuSeparator, MenuTrigger } from "@/components/ui/menu";
import { api, errorText, useAction } from "@/lib/api";
import { canSignIn, canUnlock, type Computer, type Computers, moodOf, useComputers } from "@/lib/computer";
import { dateTime, ms, number, useNow } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useSession } from "@/lib/session";
import { Controls, LockItem, MoodBadge } from "./shared";

type Open = (tab: string, id: string) => void;

export function Overview({ data, onOpen }: { data: Computers; onOpen: Open }) {
  const { t } = useI18n();
  const { can } = useSession();
  const online = data.computers.filter((c) => c.online);
  const tiles = [
    { label: t("Connected"), value: t("{a} of {b}", { a: number(online.length), b: number(data.computers.length) }) },
    { label: t("AI is working on"), value: number(online.filter((c) => c.status?.mood === "working").length) },
    { label: t("Paused or stopped"), value: number(online.filter((c) => c.status?.mood === "paused" || c.status?.mood === "stopped").length) },
  ];
  return (
    <div className="space-y-4">
      <div className="grid gap-3 sm:grid-cols-3">
        {tiles.map((x) => (
          <Card key={x.label} className="px-4 py-3">
            <p className="text-[13px] text-muted-foreground">{x.label}</p>
            <p className="text-2xl font-semibold">{x.value}</p>
          </Card>
        ))}
      </div>
      <PendingApprovals manager="computer" />
      <div className="grid gap-4 lg:grid-cols-2">
        {data.computers.map((c) => (
          <Card key={c.id} className="flex flex-col gap-4 p-4" aria-label={c.name}>
            <div className="flex flex-wrap items-center justify-between gap-2">
              <h2 className="text-sm font-semibold" dir="auto">
                {c.name}
              </h2>
              <span className="flex flex-wrap gap-2"><AccessBadge on={c.mcp_enabled} /> <MoodBadge computer={c} /></span>
            </div>
            {c.status && c.online ? (
              <Facts
                items={[
                  [t("Active program"), c.status.app && `${c.status.app}${c.status.title ? ` · ${c.status.title}` : ""}`],
                  [t("Current task"), c.status.task ?? t("None")],
                  [t("Delay"), ms(c.latency_ms)],
                  [t("Processor"), <Meter value={c.status.cpu} label={t("Processor")} />],
                  [t("Memory"), used(c.status.memory_used, c.status.memory_total)],
                  [t("Agent"), <Version c={c} />],
                ]}
              />
            ) : (
              <p className="text-sm text-muted-foreground">
                {t("Last seen")} <Time at={c.last_seen_at} />
              </p>
            )}
            {(c.online || c.service) && can("operator") && (
              <div className="mt-auto flex flex-wrap items-center gap-2">
                {c.online && (
                  <Button size="sm" variant="outline" onClick={() => onOpen("live", c.id)}>
                    <ScreenShare /> {t("Live view")}
                  </Button>
                )}
                <Controls computer={c} />
                {(moodOf(c) === "locked" || moodOf(c) === "signed_out") && !canUnlock(c) && !canSignIn(c).length && (
                  <Button size="sm" variant="outline" onClick={() => onOpen("permissions", c.id)}>
                    <LockOpen /> {moodOf(c) === "locked" ? t("Set up remote unlock") : t("Permissions")}
                  </Button>
                )}
              </div>
            )}
          </Card>
        ))}
      </div>
    </div>
  );
}

function Version({ c }: { c: Computer }) {
  const { t } = useI18n();
  return (
    <span className="inline-flex flex-wrap items-center gap-1.5">
      <bdi>{c.info.agent_version || "–"}</bdi>
      {c.newer && <Badge tone="warning">{t("{v} is available", { v: c.newer })}</Badge>}
    </span>
  );
}

export function ComputerList({ data, onOpen }: { data: Computers; onOpen: Open }) {
  const { t } = useI18n();
  const { can } = useSession();
  const confirm = useConfirm();
  const { run } = useAction();
  const [naming, setNaming] = useState<Computer | null>(null);
  const [access, setAccess] = useState("");
  const [view, setView] = useView("computer");
  const shown = data.computers.filter((c) => accessMatches(access, c.mcp_enabled));
  const revoke = async (c: Computer) => {
    if (await confirm({ title: t("Take away the access of {name}?", { name: c.name }), text: t("It is disconnected at once and its token stops working. To use it again you connect it with a new code."), action: t("Take access away"), danger: true }))
      await run(() => api("POST", `/computers/${c.id}/revoke`), t("Access taken away"));
  };
  const remove = async (c: Computer) => {
    if (await confirm({ title: t("Remove {name}?", { name: c.name }), text: t("Its access ends and its rules are deleted. The history stays. The agent on the computer is not uninstalled."), action: t("Remove"), danger: true }))
      await run(() => api("DELETE", `/computers/${c.id}`), t("{name} was removed", { name: c.name }));
  };
  const update = async (c: Computer) => {
    if (await confirm({ title: t("Update the agent on {name}?", { name: c.name }), text: t("The agent checks the signature, replaces itself and connects again. Work in progress is ended."), action: t("Update") }))
      await run(() => api("POST", `/computers/${c.id}/update`), t("The update was sent"));
  };
  const menu = (c: Computer) =>
    can("operator") && (
      <Menu>
        <MenuTrigger asChild>
          <Button size="icon-sm" variant="ghost" aria-label={t("Actions for {name}", { name: c.name })}>
            <EllipsisVertical />
          </Button>
        </MenuTrigger>
        <MenuContent>
          <MenuItem disabled={!c.online} onSelect={() => onOpen("live", c.id)}>
            <ScreenShare /> {t("Live view")}
          </MenuItem>
          <LockItem computer={c} />
          <MenuItem onSelect={() => onOpen("permissions", c.id)}>
            <ShieldCheck /> {t("Permissions")}
          </MenuItem>
          {can("admin") && (
            <>
              <MenuItem onSelect={() => setNaming(c)}>
                <Pencil /> {t("Rename")}
              </MenuItem>
              {c.newer && (c.online ? c.info.updates : c.service?.updates) && data.signed && (
                <MenuItem onSelect={() => void update(c)}>
                  <CircleArrowUp /> {t("Update the agent")}
                </MenuItem>
              )}
              <MenuItem onSelect={() => void run(() => api("PATCH", `/computers/${c.id}`, { enabled: !c.enabled }), c.enabled ? t("{name} is off", { name: c.name }) : t("{name} is on", { name: c.name }))}>
                <Power /> {c.enabled ? t("Turn off") : t("Turn on")}
              </MenuItem>
              <MenuSeparator />
              {!c.revoked && (
                <MenuItem danger onSelect={() => void revoke(c)}>
                  <ShieldOff /> {t("Take access away")}
                </MenuItem>
              )}
              <MenuItem danger onSelect={() => void remove(c)}>
                <Trash2 /> {t("Remove")}
              </MenuItem>
            </>
          )}
        </MenuContent>
      </Menu>
    );
  return (
    <Card>
      <div className="flex flex-wrap items-center gap-2 p-4">
        <AccessFilter value={access} onChange={setAccess} />
        <div className="ms-auto flex flex-wrap items-center gap-2">
          <ViewSwitch value={view} onChange={setView} />
          <AccessBulk devices={shown} />
        </div>
      </div>
      {view === "cards" ? (
        <DeviceCards rows={shown} empty={t("Nothing matches your search")}>
          {(c) => (
            <DeviceCard
              label={c.name}
              title={
                <>
                  <span className="font-medium" dir="auto">
                    {c.name}
                  </span>
                  <p className="truncate text-xs text-muted-foreground">
                    <bdi>{[c.info.os, c.info.arch].filter(Boolean).join(" · ")}</bdi>
                  </p>
                </>
              }
              menu={menu(c)}
              badges={<MoodBadge computer={c} />}
              actions={<LiveButton wide on={c.online} onOpen={() => onOpen("live", c.id)} />}
            >
              <dl className="space-y-1.5 text-[13px]">
                {(
                  [
                    [t("Active program"), <span className="block truncate" dir="auto">{(c.online && c.status?.app) || "–"}</span>],
                    [t("Processor"), <Meter wide value={c.online ? c.status?.cpu : null} label={t("Processor")} />],
                    [t("Memory"), c.online ? used(c.status?.memory_used, c.status?.memory_total) : "–"],
                    [t("Agent"), <Version c={c} />],
                    [t("Last seen"), c.online ? t("now") : <Time at={c.last_seen_at} />],
                  ] as const
                ).map(([label, value]) => (
                  <div key={label} className="grid grid-cols-[7rem_1fr] items-center gap-2">
                    <dt className="text-muted-foreground">{label}</dt>
                    <dd className="min-w-0">{value}</dd>
                  </div>
                ))}
              </dl>
              <div className="flex items-center justify-between gap-2 text-[13px]">
                <span className="text-muted-foreground">{t("MCP Access")}</span> <AccessBox device={c} />
              </div>
            </DeviceCard>
          )}
        </DeviceCards>
      ) : (
        <DataTable
          rows={shown}
          empty={t("Nothing matches your search")}
          id={(c) => c.id}
          first={["name", 1]}
          columns={[
            {
              key: "name",
              label: t("Name"),
              sort: (c) => c.name,
              cell: (c) => (
                <>
                  <span className="font-medium" dir="auto">
                    {c.name}
                  </span>
                  <span className="block text-xs text-muted-foreground">
                    <bdi>{[c.info.os, c.info.arch].filter(Boolean).join(" · ")}</bdi>
                  </span>
                </>
              ),
            },
            { key: "open", label: t("Open"), cell: (c) => <LiveButton on={c.online} onOpen={() => onOpen("live", c.id)} /> },
            { key: "mcp", label: t("MCP Access"), sort: (c) => Number(!c.mcp_enabled), cell: (c) => <AccessBox device={c} /> },
            { key: "state", label: t("Status"), sort: (c) => Number(!c.online), cell: (c) => <MoodBadge computer={c} /> },
            {
              key: "app",
              label: t("Active program"),
              className: "max-w-56",
              cell: (c) => (
                <span className="block truncate" dir="auto" title={c.status?.title}>
                  {(c.online && c.status?.app) || "–"}
                </span>
              ),
            },
            { key: "latency", label: t("Delay"), sort: (c) => c.latency_ms, cell: (c) => <span className="tabular-nums">{ms(c.online ? c.latency_ms : null)}</span> },
            { key: "cpu", label: t("Processor"), sort: (c) => c.status?.cpu, cell: (c) => <Meter value={c.online ? c.status?.cpu : null} label={t("Processor")} /> },
            { key: "memory", label: t("Memory"), sort: (c) => c.status?.memory_used, cell: (c) => <span className="whitespace-nowrap">{c.online ? used(c.status?.memory_used, c.status?.memory_total) : "–"}</span> },
            { key: "agent", label: t("Agent"), sort: (c) => c.info.agent_version, cell: (c) => <Version c={c} /> },
            { key: "seen", label: t("Last seen"), sort: (c) => (c.online ? Infinity : c.last_seen_at), cell: (c) => (c.online ? t("now") : <Time at={c.last_seen_at} />) },
            {
              key: "menu",
              label: t("Actions"),
              quiet: true,
              cell: menu,
            },
          ]}
        />
      )}
      {naming && <Rename computer={naming} onClose={() => setNaming(null)} />}
    </Card>
  );
}

function Rename({ computer: c, onClose }: { computer: Computer; onClose: () => void }) {
  const { t } = useI18n();
  const { run, busy } = useAction();
  const [name, setName] = useState(c.name);
  const save = async () => void ((await run(() => api("PATCH", `/computers/${c.id}`, { name }), t("Saved"))) && onClose());
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent
        title={t("Rename")}
        footer={
          <Button busy={busy} disabled={!name.trim()} onClick={save}>
            {t("Save")}
          </Button>
        }
      >
        <Field label={t("Name")} hint={t("AI apps can use this name instead of the id.")}>
          {(id) => <Input id={id} value={name} maxLength={60} dir="auto" onChange={(e) => setName(e.target.value)} onKeyDown={(e) => e.key === "Enter" && name.trim() && void save()} />}
        </Field>
      </DialogContent>
    </Dialog>
  );
}

type Code = { code: string; expires_at: number; url: string; secure: boolean; fingerprint: string | null };
/** A code that adds one computer. The dialog sees by itself when the computer arrives. */
export function PairDialog({ known, onClose, onDownloads }: { known: Computer[]; onClose: () => void; onDownloads: () => void }) {
  const { t } = useI18n();
  const [code, setCode] = useState<Code | null>(null);
  const [error, setError] = useState("");
  const [before] = useState(() => new Set(known.map((c) => c.id)));
  const now = useNow();
  const access = useAccess();
  const added = useComputers().data?.computers.find((c) => !before.has(c.id));
  const make = useCallback(() => {
    api<Code>("POST", "/computers/pairing").then(
      (c) => {
        setCode(c);
        setError("");
      },
      (e) => setError(errorText(e)),
    );
  }, []);
  useEffect(make, [make]);
  const left = code ? Math.max(0, Math.round((code.expires_at - now) / 1000)) : 0;
  const local = !!code && /^http:\/\/(localhost|127\.|\[::1\])/.test(code.url);
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="max-w-xl" title={t("Add a computer")} description={t("The agent needs Windows 10 or 11 on a 64-bit computer. Nothing has to be opened in its firewall or router.")} footer={<Button onClick={onClose}>{added ? t("Done") : t("Close")}</Button>}>
        {error ? (
          <Notice tone="bad">
            <p>{error}</p>
            <Button size="sm" variant="outline" onClick={make}>
              {t("Try again")}
            </Button>
          </Notice>
        ) : !code ? (
          <Loading rows={3} />
        ) : added ? (
          <Notice>
            <p className="font-medium">{t("{name} is connected", { name: added.name })}</p>
            <p>{t("AI apps cannot see it yet. Turn MCP access on when they should use it, within the limits on the Permissions page.")}</p>
            <AccessRow value={added.mcp_enabled} onChange={(on) => void access.set([added], on)} />
          </Notice>
        ) : (
          <div className="space-y-4 text-sm">
            {!code.secure && !local && (
              <Notice tone="warning">
                {t("This hub has no https address, so an agent on another computer refuses to connect. Set a public https address under Settings, Network, or turn on the hub's own certificate there.")}
              </Notice>
            )}
            <ol className="list-decimal space-y-2 ps-5">
              <li>
                {t("On the Windows computer, download and run the setup.")}{" "}
                <Button variant="link" onClick={onDownloads}>
                  {t("Agent Downloads")}
                </Button>
              </li>
              <li>{t("In the window of the agent, enter this address and this code, and press Connect.")}</li>
            </ol>
            <div className="grid gap-3 sm:grid-cols-2">
              <Shown label={t("Hub address")} text={code.url} />
              <Shown label={t("Code")} text={code.code} big={left > 0} />
            </div>
            {code.fingerprint && <Shown label={t("The agent shows a fingerprint. Accept it only if it is this one")} text={code.fingerprint} />}
            {left > 0 ? (
              <p className="text-muted-foreground">{t("The code works once, and only until {time}. This window sees when the computer arrives.", { time: dateTime(code.expires_at) })}</p>
            ) : (
              <Notice tone="warning">
                <p>{t("The code has expired.")}</p>
                <Button size="sm" variant="outline" onClick={make}>
                  {t("Make a new code")}
                </Button>
              </Notice>
            )}
          </div>
        )}
      </DialogContent>
    </Dialog>
  );
}
function Shown({ label, text, big }: { label: string; text: string; big?: boolean }) {
  return (
    <div className="min-w-0 rounded-lg border p-3">
      <p className="text-[13px] text-muted-foreground">{label}</p>
      <div className="flex items-center justify-between gap-2">
        <span className={big ? "ltr font-mono text-lg font-semibold tracking-wider" : "ltr min-w-0 font-mono text-[13px] break-all"}>{text}</span>
        <CopyButton text={text} />
      </div>
    </div>
  );
}
