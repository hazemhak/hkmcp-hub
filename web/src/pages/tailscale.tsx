import { EllipsisVertical, Laptop, LogIn, Network, Unplug } from "lucide-react";
import { useState } from "react";
import { useSearchParams } from "react-router";
import { Facts, InstallCard, LogCard, Out, ProgramCard, SecureAddress, Trouble, type Common, running, usePublicWarning } from "@/components/access/shared";
import { Tailnet } from "@/components/access/tailnet";
import { CopyButton, Empty, Field, ListEditor, Loaded, Notice, PageHeader, PasswordInput, Row, SearchInput, Time, useConfirm } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardHeader } from "@/components/ui/card";
import { Select, Switch, Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/controls";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Menu, MenuContent, MenuItem, MenuSeparator, MenuTrigger } from "@/components/ui/menu";
import { Table, Td, Th } from "@/components/ui/table";
import { api, useAction, useApi } from "@/lib/api";
import { bytes, dateTime, ms } from "@/lib/format";
import { mark, translate as t } from "@/lib/i18n";

type Device = {
  id: string; name: string; host: string; os: string; owner: string | null; addresses: string[]; tags: string[]; routes: string[];
  online: boolean; last_seen: string | null; created: string | null; active: boolean; direct: string | null; relay: string | null; received: number; sent: number;
  exit_node: boolean; offers_exit_node: boolean; expired: boolean; key_expiry: string | null; city: string | null; country: string | null;
};
/** The same device as the account knows it. */
type Known = {
  id: string; name: string; host: string; os: string; owner: string; addresses: string[]; tags: string[]; authorized: boolean; online: boolean | null; last_seen: string | null; created: string | null;
  key_expires: string | null; key_never_expires: boolean; version: string; update: boolean; external: boolean; ephemeral: boolean; offered_routes: string[]; routes: string[];
};
type Prefs = {
  hostname: string; accept_routes: boolean; accept_dns: boolean; offer_exit_node: boolean; share_routes: string[]; exit_node: string; exit_node_lan: boolean; shields_up: boolean; ssh: boolean; auto_update: boolean;
};
type State = { state: string; version: string; sign_in: string | null; health: string[]; network: string | null; suffix: string | null; https_names: string[]; me: Device | null; allowed_routes: string[]; devices: Device[]; settings: Prefs };
type Published = { port: number; host: string; url: string; public: boolean; hub: boolean; paths: string[]; shows: string | null };
type View = Common & { state?: State; problem?: string; visiting?: boolean; https: Published[]; key: "token" | "client" | null };

const states: Record<string, [string, "good" | "warning" | "neutral" | "bad"]> = {
  Running: [mark("Connected"), "good"],
  Starting: [mark("Connecting"), "warning"],
  Stopped: [mark("Disconnected"), "neutral"],
  NeedsLogin: [mark("Sign-in needed"), "warning"],
  NeedsMachineAuth: [mark("Waits for approval"), "warning"],
};
const isExit = (r: string) => r === "0.0.0.0/0" || r === "::/0";
const system = (os: string) => ({ macOS: "macOS", iOS: "iOS", linux: "Linux", windows: "Windows", android: "Android", tvOS: "tvOS", freebsd: "FreeBSD" })[os] ?? os;

export function Tailscale() {
  const [fast, setFast] = useState(false);
  const q = useApi<View>("/access/tailscale", { every: fast ? 1500 : 6000 });
  const wait = running(q.data) || !!q.data?.undo || (!!q.data?.state && ["NeedsLogin", "Starting", "NeedsMachineAuth"].includes(q.data.state.state));
  if (wait !== fast) setFast(wait);
  return (
    <Loaded query={q}>
      {(d) => {
        const s = d.state && states[d.state.state];
        return (
          <>
            <PageHeader title={<span className="flex flex-wrap items-center gap-2.5">Tailscale {d.program.installed && s && <Badge tone={s[1]}>{t(s[0])}</Badge>}</span>} hint={t("A private network between your devices, and a secure https address for this hub.")}>
              {d.state && <Connect d={d} state={d.state} />}
            </PageHeader>
            <div className="space-y-5">
              <Trouble d={d} program="tailscale" />
              {!d.program.installed ? (
                <InstallCard d={d} program="tailscale" guide="https://tailscale.com/download">
                  <p>{t("With Tailscale you reach this hub from your own devices anywhere, without opening a port on your router. It can also give the hub a public https address, without a domain of your own.")}</p>
                </InstallCard>
              ) : !d.state ? (
                <>
                  <Notice tone="warning"><p>{t("Tailscale is installed, but it does not answer.")}</p>{d.problem && <p className="ltr text-[13px]">{d.problem}</p>}</Notice>
                  <ProgramCard d={d} program="tailscale" unit="tailscale" keep />
                </>
              ) : (
                <Installed d={d} state={d.state} />
              )}
            </div>
          </>
        );
      }}
    </Loaded>
  );
}

function Installed({ d, state }: { d: View; state: State }) {
  const [params, setParams] = useSearchParams();
  const signedIn = !["NeedsLogin", "NoState"].includes(state.state);
  const tab = params.get("tab") ?? "devices";
  if (!signedIn)
    return (
      <>
        <SignIn d={d} state={state} />
        <ProgramCard d={d} program="tailscale" unit="tailscale" keep />
      </>
    );
  return (
    <>
      {state.state === "NeedsMachineAuth" && (
        <Notice tone="warning"><p>{t("This computer is signed in, but your network asks for approval of new devices.")}</p><Out href="https://login.tailscale.com/admin/machines">{t("Approve it at Tailscale")}</Out></Notice>
      )}
      <Tabs value={tab} onValueChange={(x) => setParams(x === "devices" ? {} : { tab: x }, { replace: true })}>
        <TabsList>
          <TabsTrigger value="devices">{t("Devices")}</TabsTrigger>
          <TabsTrigger value="address">{t("Secure address")}</TabsTrigger>
          <TabsTrigger value="computer">{t("This computer")}</TabsTrigger>
          <TabsTrigger value="account">{t("Account")}</TabsTrigger>
          <TabsTrigger value="health">{t("Health and log")}</TabsTrigger>
        </TabsList>
        <TabsContent value="devices" className="pt-5 outline-none"><Devices d={d} state={state} /></TabsContent>
        <TabsContent value="address" className="pt-5 outline-none"><Address d={d} state={state} /></TabsContent>
        <TabsContent value="computer" className="pt-5 outline-none"><Computer d={d} state={state} /></TabsContent>
        <TabsContent value="account" className="pt-5 outline-none"><Tailnet kind={d.key} /></TabsContent>
        <TabsContent value="health" className="space-y-5 pt-5 outline-none"><Health state={state} /><LogCard unit="tailscale" /></TabsContent>
      </Tabs>
    </>
  );
}

const cutOff = () => t("You are using the hub through Tailscale right now, so this page stops working for you too. To undo it you need another way to the server.");

function Connect({ d, state }: { d: View; state: State }) {
  const { run, busy } = useAction();
  const confirm = useConfirm();
  const off = busy || running(d) || !d.helper;
  const down = async () => {
    const text = <>{t("Your devices cannot reach this computer over Tailscale until you connect again. Its https address stops too.")}{d.visiting && <strong className="mt-2 block text-foreground">{cutOff()}</strong>}</>;
    if (await confirm({ title: t("Disconnect from Tailscale?"), text, action: t("Disconnect"), danger: true })) await run(() => api("POST", "/access/tailscale/down"));
  };
  if (state.state === "Stopped") return <Button busy={busy} disabled={off} onClick={() => run(() => api("POST", "/access/tailscale/up", {}))}>{t("Connect")}</Button>;
  if (state.state === "Running" || state.state === "Starting") return <Button variant="outline" disabled={off} onClick={down}><Unplug /> {t("Disconnect")}</Button>;
  return null;
}

function SignIn({ d, state }: { d: View; state: State }) {
  const { run, busy } = useAction();
  const [link, setLink] = useState("");
  const [withKey, setWithKey] = useState(false);
  const [key, setKey] = useState("");
  const url = link || state.sign_in;
  const start = async (auth_key?: string) => {
    const r = await run(() => api<{ link: string | null }>("POST", "/access/tailscale/up", { auth_key }));
    if (r?.link) setLink(r.link);
  };
  return (
    <Card>
      <CardHeader title={t("Sign this computer in to Tailscale")} hint={t("With the same account as on your other devices. An account is free for personal use.")} />
      <div className="space-y-4 p-4 text-sm">
        {url ? (
          <>
            <p>{t("Open this page, sign in and connect the computer. Then come back here; this page notices it by itself.")}</p>
            <div className="flex flex-wrap items-center gap-2">
              <Button asChild><a href={url} target="_blank" rel="noreferrer"><LogIn /> {t("Open the sign-in page")}</a></Button>
              <CopyButton text={url} label={t("Copy the link")} />
              <Button variant="outline" disabled={busy || !d.helper} busy={busy} onClick={() => start()}>{t("New link")}</Button>
            </div>
          </>
        ) : (
          <Button busy={busy} disabled={!d.helper} onClick={() => start()}><LogIn /> {t("Sign in with the browser")}</Button>
        )}
        {withKey ? (
          <form className="max-w-lg space-y-3" onSubmit={(e) => { e.preventDefault(); void start(key).then(() => setKey("")); }}>
            <Field label={t("Invitation key")} hint={t("It is used once and not stored.")}>{(id) => <PasswordInput id={id} value={key} placeholder="tskey-auth-…" autoComplete="off" onChange={(e) => setKey(e.target.value)} />}</Field>
            <Button type="submit" size="sm" busy={busy} disabled={!key}>{t("Join")}</Button>
          </form>
        ) : (
          <p><Button variant="link" onClick={() => setWithKey(true)}>{t("Use an invitation key instead")}</Button></p>
        )}
      </div>
    </Card>
  );
}

// Devices

type Line = Device & { me?: boolean; known?: Known };
function Devices({ d, state }: { d: View; state: State }) {
  const known = useApi<Known[]>(d.key ? "/access/tailscale/devices" : null, { every: 30_000 });
  const [find, setFind] = useState("");
  const [only, setOnly] = useState("all");
  const [open, setOpen] = useState<string>();
  const byId = new Map(known.data?.map((k) => [k.id, k]));
  const local = [...(state.me ? [{ ...state.me, me: true }] : []), ...state.devices] as Line[];
  const lines: Line[] = local.map((x) => ({ ...x, known: byId.get(x.id) }));
  // Devices this computer may not see, such as those that wait for approval.
  for (const k of known.data ?? [])
    if (!local.some((x) => x.id === k.id))
      lines.push({ id: k.id, name: k.name, host: k.host, os: k.os, owner: k.owner, addresses: k.addresses ?? [], tags: k.tags, routes: k.routes, online: !!k.online, last_seen: k.last_seen, created: k.created, active: false, direct: null, relay: null, received: 0, sent: 0, exit_node: false, offers_exit_node: false, expired: false, key_expiry: k.key_expires, city: null, country: null, known: k });
  const waits = (x: Line) => x.known?.authorized === false;
  const text = find.trim().toLowerCase();
  const shown = lines.filter(
    (x) =>
      (only === "all" || (only === "online" ? x.online || x.me : only === "offline" ? !x.online && !x.me : only === "waiting" ? waits(x) : x.offers_exit_node || x.routes.length > 0)) &&
      (!text || [x.name, x.host, x.os, x.owner, ...x.addresses, ...x.tags].some((v) => v?.toLowerCase().includes(text))),
  );
  const current = lines.find((x) => x.id === open);
  return (
    <Card>
      <CardHeader title={t("{n} devices", { n: lines.length })} hint={t("{n} online now", { n: lines.filter((x) => x.online || x.me).length })}>
        <Select
          className="w-44"
          aria-label={t("Show")}
          value={only}
          onChange={setOnly}
          options={[{ value: "all", label: t("All devices") }, { value: "online", label: t("Online") }, { value: "offline", label: t("Offline") }, { value: "gateway", label: t("Exit nodes and routers") }, ...(d.key ? [{ value: "waiting", label: t("Waits for approval") }] : [])]}
        />
        <SearchInput value={find} onChange={setFind} placeholder={t("Search devices")} />
      </CardHeader>
      {known.error && <Notice tone="warning" className="mx-4 mt-3">{known.error.message}</Notice>}
      {shown.length ? (
        <Table className="mt-3">
          <thead><tr><Th>{t("Name")}</Th><Th>{t("Address")}</Th><Th>{t("System")}</Th><Th>{t("State")}</Th><Th>{t("Connection")}</Th><Th /></tr></thead>
          <tbody>
            {shown.map((x) => (
              <tr key={x.id || x.name}>
                <Td>
                  <button type="button" onClick={() => setOpen(x.id)} className="ltr rounded text-start font-medium outline-none hover:underline focus-visible:ring-2 focus-visible:ring-ring">{x.name.split(".")[0] || x.host}</button>
                  <div className="mt-0.5 flex flex-wrap items-center gap-1 text-[13px] text-muted-foreground">
                    {x.owner && x.owner !== "Tagged Devices" && <span className="me-1">{x.owner}</span>}
                    {x.me && <Badge tone="accent">{t("This computer")}</Badge>}
                    {waits(x) && <Badge tone="warning">{t("Waits for approval")}</Badge>}
                    {x.exit_node && <Badge tone="accent">{t("Exit node in use")}</Badge>}
                    {x.offers_exit_node && !x.exit_node && <Badge>{t("Exit node")}</Badge>}
                    {x.known?.update && <Badge>{t("Update available")}</Badge>}
                    {x.expired && <Badge tone="bad">{t("Sign-in expired")}</Badge>}
                    {x.tags.map((g) => <Badge key={g} className="ltr">{g}</Badge>)}
                  </div>
                </Td>
                <Td><span className="inline-flex items-center gap-1"><span className="ltr font-mono text-[13px]">{x.addresses[0]}</span>{x.addresses[0] && <CopyButton text={x.addresses[0]} />}</span></Td>
                <Td>{system(x.os)}</Td>
                <Td>{x.online || x.me ? <Badge tone="good">{t("Online")}</Badge> : <span className="text-muted-foreground">{t("seen")} <Time at={x.last_seen} /></span>}</Td>
                <Td>{x.me ? "–" : x.direct ? t("Direct") : x.active && x.relay ? t("Over a relay ({name})", { name: x.relay }) : <span className="text-muted-foreground">{t("Idle")}</span>}</Td>
                <Td className="text-end"><DeviceMenu x={x} d={d} state={state} onOpen={() => setOpen(x.id)} /></Td>
              </tr>
            ))}
          </tbody>
        </Table>
      ) : (
        <Empty icon={Laptop} title={lines.length > 1 ? t("No device fits") : t("No other devices yet")}>
          {lines.length <= 1 && <p>{t("Install Tailscale on your phone or computer and sign in with the same account. It then shows up here.")}</p>}
        </Empty>
      )}
      <DeviceDialog x={current} d={d} onClose={() => setOpen(undefined)} />
    </Card>
  );
}

function DeviceMenu({ x, d, state, onOpen }: { x: Line; d: View; state: State; onOpen: () => void }) {
  const { run, busy } = useAction();
  const confirm = useConfirm();
  const change = (body: object) => run(() => api("POST", `/access/tailscale/devices/${x.id}`, body), t("Saved"));
  const ask = async (action: "remove" | "expire_key") => {
    const name = x.name.split(".")[0] || x.host;
    const more = x.me && <strong className="mt-2 block text-foreground">{t("This is the computer the hub runs on. Its Tailscale address and https address stop working.")}</strong>;
    const a = action === "remove" ? { title: t("Remove {name}?", { name }), text: <>{t("The device leaves your network. It can join again with a new sign-in.")}{more}</>, action: t("Remove") } : { title: t("Sign {name} out?", { name }), text: <>{t("The device is offline until somebody signs in on it again.")}{more}</>, action: t("Sign out") };
    if (await confirm({ ...a, danger: true })) await change({ action });
  };
  const exit = async (address: string) => run(() => api("PATCH", "/access/tailscale/settings", { exit_node: address }));
  return (
    <Menu>
      <MenuTrigger asChild><Button size="icon-sm" variant="ghost" disabled={busy} aria-label={t("Actions for {name}", { name: x.name.split(".")[0] || x.host })}><EllipsisVertical /></Button></MenuTrigger>
      <MenuContent>
        <MenuItem onSelect={onOpen}>{t("Details")}</MenuItem>
        {!x.me && x.addresses[0] && <MenuItem onSelect={onOpen}>{t("Ping")}</MenuItem>}
        {x.offers_exit_node && !x.exit_node && d.helper && <MenuItem disabled={!!d.undo} onSelect={() => exit(x.addresses[0]!)}>{t("Use as exit node")}</MenuItem>}
        {x.exit_node && d.helper && state.settings.exit_node && <MenuItem disabled={!!d.undo} onSelect={() => exit("")}>{t("Stop using as exit node")}</MenuItem>}
        {x.known && (
          <>
            <MenuSeparator />
            {!x.known.authorized && <MenuItem onSelect={() => change({ action: "approve" })}>{t("Approve")}</MenuItem>}
            <MenuItem onSelect={() => change({ action: "key_expiry", enabled: x.known!.key_never_expires })}>{x.known.key_never_expires ? t("Let the sign-in expire") : t("Never let the sign-in expire")}</MenuItem>
            <MenuItem danger onSelect={() => ask("expire_key")}>{t("Sign out")}</MenuItem>
            <MenuItem danger onSelect={() => ask("remove")}>{t("Remove")}</MenuItem>
          </>
        )}
      </MenuContent>
    </Menu>
  );
}

function DeviceDialog({ x, d, onClose }: { x?: Line; d: View; onClose: () => void }) {
  return (
    <Dialog open={!!x} onOpenChange={(o) => !o && onClose()}>
      {x && (
        <DialogContent title={<span className="ltr">{x.name || x.host}</span>} className="max-w-xl" description={[system(x.os), x.owner].filter(Boolean).join(", ")}>
          <DeviceDetails key={x.id} x={x} d={d} />
        </DialogContent>
      )}
    </Dialog>
  );
}

type Pinged = { ok: boolean; ms?: number; relayed?: boolean; error?: string };
function DeviceDetails({ x, d }: { x: Line; d: View }) {
  const { run, busy } = useAction();
  const [ping, setPing] = useState<Pinged>();
  const k = x.known;
  const [name, setName] = useState(x.name.split(".")[0] ?? "");
  const [tags, setTags] = useState(x.tags);
  const change = (body: object) => run(() => api("POST", `/access/tailscale/devices/${x.id}`, body), t("Saved"));
  const offered = k ? [...new Set([...k.offered_routes, ...k.routes])] : [];
  const nets = offered.filter((r) => !isExit(r));
  const exits = offered.filter(isExit);
  const allow = (list: string[], on: boolean) => change({ action: "routes", routes: on ? [...new Set([...k!.routes, ...list])] : k!.routes.filter((r) => !list.includes(r)) });
  return (
    <div className="-mx-4 -mt-4">
      <Facts
        items={[
          [t("Addresses"), <span key="a" className="ltr font-mono text-[13px]">{x.addresses.join(", ")}</span>],
          [t("State"), x.online || x.me ? t("Online") : <Time at={x.last_seen} />],
          [t("Connection"), x.me ? null : x.direct ? <span className="ltr">{t("Direct")} {x.direct}</span> : x.active && x.relay ? t("Over a relay ({name})", { name: x.relay }) : t("Idle")],
          [t("Received and sent"), x.me || !(x.received || x.sent) ? null : `${bytes(x.received)} / ${bytes(x.sent)}`],
          [t("Shares networks"), x.routes.filter((r) => !isExit(r)).join(", ")],
          [t("Place"), [x.city, x.country].filter(Boolean).join(", ")],
          [t("Version"), k?.version && <span className="ltr">{k.version}</span>],
          [t("Joined"), x.created && dateTime(x.created)],
          [t("Sign-in expires"), k?.key_never_expires ? t("never") : x.key_expiry ? dateTime(x.key_expiry) : null],
        ]}
      />
      <div className="space-y-5 px-4">
        {!x.me && x.addresses[0] && (
          <div className="flex flex-wrap items-center gap-3">
            <Button size="sm" variant="outline" busy={busy && !ping} onClick={async () => { setPing(undefined); setPing(await run(() => api<Pinged>("POST", "/access/tailscale/ping", { address: x.addresses[0] }))); }}>{t("Ping")}</Button>
            {ping && <span className="text-sm">{!ping.ok ? <span className="text-destructive">{t("The device does not answer")}</span> : <>{ping.ms != null && ms(ping.ms)} {ping.relayed ? t("over a relay") : t("directly")}</>}</span>}
          </div>
        )}
        {k ? (
          <>
            <form className="flex items-end gap-2" onSubmit={(e) => { e.preventDefault(); void change({ action: "rename", name }); }}>
              <div className="flex-1"><Field label={t("Name in the network")} hint={t("Its https address changes with the name.")}>{(id) => <Input id={id} className="ltr" value={name} onChange={(e) => setName(e.target.value)} />}</Field></div>
              <Button type="submit" size="sm" variant="outline" className="mb-6" disabled={busy || !name || name === x.name.split(".")[0]}>{t("Rename")}</Button>
            </form>
            {(nets.length > 0 || exits.length > 0) && (
              <div>
                <p className="text-sm font-medium">{t("Networks this device offers")}</p>
                <div className="divide-y">
                  {nets.map((r) => <Row key={r} label={<span className="ltr font-mono text-[13px]">{r}</span>}>{(id) => <Switch id={id} disabled={busy} checked={k.routes.includes(r)} onCheckedChange={(on) => allow([r], on)} />}</Row>)}
                  {exits.length > 0 && <Row label={t("Exit node")} hint={t("Other devices may send all their internet traffic through it.")}>{(id) => <Switch id={id} disabled={busy} checked={exits.some((r) => k.routes.includes(r))} onCheckedChange={(on) => allow(exits, on)} />}</Row>}
                </div>
              </div>
            )}
            <div className="space-y-2">
              <Field label={t("Tags")} hint={t("A tagged device belongs to nobody, and the access rules decide by its tags. The rules must know a tag first.")}>{(id) => <ListEditor id={id} value={tags} onChange={setTags} placeholder="tag:server" />}</Field>
              <Button size="sm" variant="outline" disabled={busy || tags.filter(Boolean).join() === x.tags.join()} onClick={() => change({ action: "tags", tags: tags.filter(Boolean) })}>{t("Save tags")}</Button>
            </div>
          </>
        ) : (
          !d.key && <p className="text-[13px] text-muted-foreground">{t("To rename, approve or remove devices, add an account key in the Account tab.")}</p>
        )}
      </div>
    </div>
  );
}

// The https address

function Address({ d, state }: { d: View; state: State }) {
  const { run, busy } = useAction();
  const confirm = useConfirm();
  const warn = usePublicWarning(d);
  const [chosen, setChosen] = useState<number>();
  const [link, setLink] = useState("");
  const own = d.https.find((p) => p.hub);
  const port = chosen ?? own?.port ?? 443;
  const at = d.https.find((p) => p.port === port);
  const mine = at?.hub ? at : undefined;
  const online = state.state === "Running";
  const off = busy || !d.helper || !!d.blocked || !online;
  const open = async (reach: "private" | "public") => {
    if (at && !at.hub && !(await confirm({ title: t("Replace what answers there now?"), text: t("{url} leads to {target} now. It then leads to the hub.", { url: at.url, target: at.shows ?? "?" }), action: t("Replace"), danger: true }))) return;
    if (reach === "public" && !(await warn())) return;
    if (reach === "private" && mine?.public && d.visiting && !(await confirm({ title: t("Close it to the internet?"), text: t("Visitors from outside your Tailscale network can no longer open it."), action: t("Close it to the internet"), danger: true }))) return;
    const r = await run(() => api<{ link?: string }>("POST", "/access/tailscale/https", { reach, port }));
    setLink(r?.link ?? "");
  };
  const close = async () => {
    const text = <>{t("Nobody can open the hub through {url} any more.", { url: at!.url })}{d.public_url === at!.url && <span className="mt-2 block">{t("It is also the hub's public address. The hub forgets it, and AI apps that use it stop working.")}</span>}{d.visiting && <strong className="mt-2 block text-foreground">{cutOff()}</strong>}</>;
    if (await confirm({ title: t("Turn this address off?"), text, action: t("Turn off"), danger: true })) await run(() => api("POST", "/access/tailscale/https", { reach: "off", port }));
  };
  return (
    <div className="space-y-5">
      {d.blocked && <Notice tone="warning">{d.blocked}</Notice>}
      {!online && <Notice>{t("Connect to Tailscale first.")}</Notice>}
      {link && (
        <Notice tone="warning">
          <p>{t("Your Tailscale network does not allow this yet. Open this page, turn it on, then press the button here again.")}</p>
          <p><Out href={link}>{t("Turn it on at Tailscale")}</Out></p>
        </Notice>
      )}
      <Card>
        <CardHeader title={t("Secure https address for the hub")} hint={t("Tailscale gives this computer a name and a real certificate. No domain, open port or router setting is needed.")} />
        <div className="space-y-5 p-4">
          {at && !at.hub && <Notice tone="warning">{t("{url} leads to {target}, not to the hub.", { url: at.url, target: at.shows ?? "?" })}</Notice>}
          {mine && <SecureAddress url={mine.url} d={d} open={mine.public} ready={online} />}
          <div className="divide-y">
            <Row label={t("In my Tailscale network")} hint={t("Only your own devices, and people you invited, can open the address.")}>
              {(id) => <Switch id={id} disabled={off} checked={!!mine} onCheckedChange={(on) => (on ? open("private") : close())} />}
            </Row>
            <Row label={t("Also on the internet (Tailscale Funnel)")} hint={t("Everyone can open it. AI apps in the cloud, such as Claude and ChatGPT, need this. Traffic runs through Tailscale's servers, which cannot read it.")}>
              {(id) => <Switch id={id} disabled={off} checked={!!mine?.public} onCheckedChange={(on) => open(on ? "public" : "private")} />}
            </Row>
          </div>
          <Field label={t("Port")} hint={t("443 needs no port in the address. Choose another one when something else uses 443. Tailscale allows only these.")}>
            {(id) => <Select id={id} className="w-40" value={String(port)} onChange={(v) => setChosen(Number(v))} options={[443, 8443, 10000].map((p) => ({ value: String(p), label: String(p) }))} />}
          </Field>
        </div>
      </Card>
      {d.https.some((p) => p.port !== port) && (
        <Card>
          <CardHeader title={t("Other addresses on this computer")} />
          <ul className="divide-y p-4 text-sm">
            {d.https.filter((p) => p.port !== port).map((p) => (
              <li key={p.url} className="flex flex-wrap items-center justify-between gap-2 py-2">
                <span className="ltr font-mono text-[13px]">{p.url}</span>
                <span className="flex items-center gap-2"><span className="ltr text-[13px] text-muted-foreground">{p.hub ? t("The hub") : p.shows}</span>{p.public ? <Badge tone="warning">{t("On the internet")}</Badge> : <Badge>{t("Private")}</Badge>}</span>
              </li>
            ))}
          </ul>
        </Card>
      )}
    </div>
  );
}

// This computer

function Computer({ d, state }: { d: View; state: State }) {
  const { run, busy } = useAction();
  const confirm = useConfirm();
  const s = state.settings;
  const [routes, setRoutes] = useState<string[]>();
  const [name, setName] = useState<string>();
  const set = (p: Partial<Prefs>) => run(() => api("PATCH", "/access/tailscale/settings", p), t("Saved"));
  const off = busy || !d.helper || !!d.undo;
  const sure = async (p: Partial<Prefs>, title: string, text: string) => {
    if (await confirm({ title, text, action: t("Change") })) await set(p);
  };
  const nodes = state.devices.filter((x) => x.offers_exit_node);
  const waiting = [...s.share_routes, ...(s.offer_exit_node ? ["0.0.0.0/0"] : [])].some((r) => !state.allowed_routes.includes(r));
  const toggle = (key: "accept_routes" | "accept_dns" | "exit_node_lan" | "auto_update" | "offer_exit_node") => (id: string) => <Switch id={id} disabled={off} checked={s[key]} onCheckedChange={(v) => set({ [key]: v })} />;
  return (
    <div className="grid grid-cols-1 items-start gap-5 lg:grid-cols-2">
      <Card>
        <CardHeader title={t("This computer")} />
        <Facts
          items={[
            [t("Address"), state.me && <span className="ltr font-mono text-[13px]">{state.me.addresses.join(", ")}</span>],
            [t("Full name"), state.me?.name && <span className="ltr">{state.me.name}</span>],
            [t("Network"), state.network && <span className="ltr">{state.network}</span>],
            [t("Signed in as"), state.me?.owner],
            [t("Sign-in expires"), state.me ? (state.me.key_expiry ? dateTime(state.me.key_expiry) : t("never")) : null],
          ]}
        />
        <form className="flex items-end gap-2 px-4 pb-4" onSubmit={(e) => { e.preventDefault(); void set({ hostname: name ?? "" }).then(() => setName(undefined)); }}>
          <div className="flex-1"><Field label={t("Name of this computer")} hint={t("Empty uses the name of the system. The https address changes with it.")}>{(id) => <Input id={id} className="ltr" value={name ?? s.hostname} onChange={(e) => setName(e.target.value)} />}</Field></div>
          <Button type="submit" size="sm" variant="outline" className="mb-6" disabled={off || name === undefined || name === s.hostname}>{t("Save")}</Button>
        </form>
        <Accounts d={d} />
      </Card>
      <ProgramCard d={d} program="tailscale" unit="tailscale" keep />
      <Card>
        <CardHeader title={t("Traffic")} />
        <div className="divide-y px-4">
          <Row label={t("Use networks that other devices share")}>{toggle("accept_routes")}</Row>
          <Row label={t("Use the DNS settings of the network")} hint={t("Needed to open devices by name from this computer.")}>{toggle("accept_dns")}</Row>
          <div className="py-3">
            <Field label={t("Send internet traffic through an exit node")} hint={t("The page asks you to confirm afterwards. Without an answer it goes back by itself.")}>
              {(id) => <Select id={id} disabled={off} value={nodes.some((x) => x.addresses[0] === s.exit_node) || !s.exit_node ? s.exit_node : "other"} onChange={(v) => set({ exit_node: v })} options={[{ value: "", label: t("Do not use one") }, ...nodes.map((x) => ({ value: x.addresses[0]!, label: <span className="ltr">{x.name.split(".")[0]}</span> })), ...(s.exit_node && !nodes.some((x) => x.addresses[0] === s.exit_node) ? [{ value: "other", label: s.exit_node }] : [])]} />}
            </Field>
          </div>
          <Row label={t("Keep reaching the local network")} hint={t("While an exit node is in use")}>{toggle("exit_node_lan")}</Row>
        </div>
      </Card>
      <Card>
        <CardHeader title={t("Offer to other devices")} />
        <div className="divide-y px-4">
          <Row label={t("Be an exit node")} hint={t("Other devices can send their internet traffic through this computer.")}>{toggle("offer_exit_node")}</Row>
          <div className="space-y-2 py-3">
            <Field label={t("Share local networks")} hint={t("Your devices then reach everything in these networks, for example a NAS or a printer without Tailscale.")}>{(id) => <ListEditor id={id} value={routes ?? s.share_routes} onChange={setRoutes} placeholder="192.168.1.0/24" />}</Field>
            <Button size="sm" variant="outline" disabled={off || routes === undefined || routes.filter(Boolean).join() === s.share_routes.join()} onClick={async () => { if (await set({ share_routes: routes!.map((r) => r.trim()).filter(Boolean) })) setRoutes(undefined); }}>{t("Save")}</Button>
          </div>
          {waiting && (
            <Notice className="my-3"><p>{t("Tailscale has not approved all of this yet. Approve it in the details of this computer under Devices, or at Tailscale.")}</p><Out href="https://login.tailscale.com/admin/machines">{t("Open at Tailscale")}</Out></Notice>
          )}
        </div>
      </Card>
      <Card className="lg:col-span-2">
        <CardHeader title={t("Protection")} />
        <div className="divide-y px-4">
          <Row label={t("Block incoming connections")} hint={t("Other devices cannot reach this computer, also not the hub on it.")}>
            {(id) => <Switch id={id} disabled={off} checked={s.shields_up} onCheckedChange={(v) => (v ? sure({ shields_up: true }, t("Block incoming connections?"), t("Your devices can no longer open the hub over Tailscale. You have 60 seconds to confirm that you still reach this page; otherwise it is undone.")) : set({ shields_up: false }))} />}
          </Row>
          <Row label="Tailscale SSH" hint={t("Sign in to this computer over SSH with your Tailscale account instead of a key. The access rules decide who may.")}>
            {(id) => <Switch id={id} disabled={off} checked={s.ssh} onCheckedChange={(v) => sure({ ssh: v }, v ? t("Turn Tailscale SSH on?") : t("Turn Tailscale SSH off?"), t("Tailscale then answers SSH connections that come over it. Open SSH connections over Tailscale may end."))} />}
          </Row>
          <Row label={t("Update Tailscale by itself")}>{toggle("auto_update")}</Row>
        </div>
      </Card>
    </div>
  );
}

type AccountLine = { id: string; nickname?: string; tailnet?: string; account?: string; selected?: boolean };
function Accounts({ d }: { d: View }) {
  const { run, busy } = useAction();
  const confirm = useConfirm();
  const list = useApi<AccountLine[]>(d.helper ? "/access/tailscale/accounts" : null).data ?? [];
  const off = busy || !d.helper || running(d);
  const others = list.filter((a) => !a.selected);
  const warn = d.visiting && <strong className="mt-2 block text-foreground">{cutOff()}</strong>;
  const logout = async () => {
    if (await confirm({ title: t("Sign this computer out?"), text: <>{t("It leaves your Tailscale network. Its https address stops too.")}{warn}</>, action: t("Sign out"), danger: true })) await run(() => api("POST", "/access/tailscale/logout"));
  };
  const change = async (a: AccountLine) => {
    if (await confirm({ title: t("Switch to {name}?", { name: a.account ?? a.id }), text: <>{t("This computer leaves the network it is in now.")}{warn}</>, action: t("Switch") })) await run(() => api("POST", "/access/tailscale/accounts", { id: a.id }));
  };
  return (
    <div className="space-y-2 border-t p-4 text-sm">
      {others.map((a) => (
        <div key={a.id} className="flex flex-wrap items-center justify-between gap-2">
          <span className="ltr">{a.account ?? a.id} {a.tailnet && a.tailnet !== a.account && <span className="text-muted-foreground">{a.tailnet}</span>}</span>
          <span className="flex gap-2">
            <Button size="sm" variant="outline" disabled={off} onClick={() => change(a)}>{t("Switch")}</Button>
            <Button size="sm" variant="ghost" disabled={off} onClick={() => run(() => api("POST", "/access/tailscale/accounts", { id: a.id, forget: true }))}>{t("Forget")}</Button>
          </span>
        </div>
      ))}
      <Button size="sm" variant="outline" disabled={off} onClick={logout}>{t("Sign out")}</Button>
    </div>
  );
}

type Check = { udp: boolean; ipv4: boolean; ipv6: boolean; hard_nat: boolean | null; port_mapping: boolean; address: string | null; ms: number | null };
function Health({ state }: { state: State }) {
  const [on, setOn] = useState(false);
  const q = useApi<Check>(on ? "/access/tailscale/netcheck" : null);
  const yes = (v: boolean) => (v ? <Badge tone="good">{t("Yes")}</Badge> : <Badge>{t("No")}</Badge>);
  return (
    <Card>
      <CardHeader title={t("Health")}>
        <Button size="sm" variant="outline" busy={q.isFetching} onClick={() => (on ? q.refetch() : setOn(true))}><Network /> {t("Check the connection")}</Button>
      </CardHeader>
      <div className="space-y-3 p-4 text-sm">
        {state.health.length ? state.health.map((h) => <Notice key={h} tone="warning"><span className="ltr">{h}</span></Notice>) : <p className="text-muted-foreground">{t("Tailscale reports no problems.")}</p>}
      </div>
      {on && (
        <Loaded query={q}>
          {(c) => (
            <>
              <Facts
                items={[
                  [t("Nearest Tailscale server"), c.ms != null && ms(c.ms)],
                  [t("Public address of this network"), c.address && <span className="ltr">{c.address}</span>],
                  [t("Direct connections possible (UDP)"), yes(c.udp)],
                  ["IPv6", yes(c.ipv6)],
                  [t("The router opens ports by itself"), yes(c.port_mapping)],
                ]}
              />
              {(!c.udp || c.hard_nat) && <Notice className="m-4 mt-0">{t("Some connections run over Tailscale's relay servers here, which is slower. They are just as private.")}</Notice>}
            </>
          )}
        </Loaded>
      )}
    </Card>
  );
}
