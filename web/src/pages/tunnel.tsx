import { Globe, KeyRound, Link2, Plus } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router";
import { Facts, InstallCard, LogCard, Out, ProgramCard, SecureAddress, Trouble, type Common, running, type ServiceState, usePublicWarning } from "@/components/access/shared";
import { Empty, Field, Loaded, Notice, PageHeader, PasswordInput, Row, useConfirm } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardHeader } from "@/components/ui/card";
import { Select, Switch } from "@/components/ui/controls";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import { Input, Textarea } from "@/components/ui/input";
import { Table, Td, Th } from "@/components/ui/table";
import { api, ApiError, useAction, useApi } from "@/lib/api";
import { number } from "@/lib/format";
import { mark, translate as t } from "@/lib/i18n";

type View = Common & {
  health: { connections: number | null; requests: number | null; errors: number | null; places: string[] };
  other: ServiceState;
  key: boolean;
  tunnel: { id: string; name: string; managed: boolean } | null;
};
type Zone = { id: string; name: string; active: boolean; account: string; account_name: string };
type Address = { hostname: string; path: string | null; service: string; hub: boolean; any_certificate: boolean };
type Addresses = { status: string; items: Address[] };

export function Tunnel() {
  const [fast, setFast] = useState(false);
  const q = useApi<View>("/access/cloudflare", { every: fast ? 1500 : 6000 });
  const starting = !!q.data?.tunnel && q.data.program.service.state === "active" && !q.data.health.connections;
  const wait = running(q.data) || starting;
  if (wait !== fast) setFast(wait);
  return (
    <Loaded query={q}>
      {(d) => (
        <>
          <PageHeader title={<span className="flex flex-wrap items-center gap-2.5">{t("Cloudflare Tunnel")} {d.tunnel && <TunnelState d={d} />}</span>} hint={t("A public https address on your own domain. Your router stays closed.")} />
          <div className="space-y-5">
            <Trouble d={d} program="cloudflared" />
            {d.blocked && <Notice tone="warning">{d.blocked}</Notice>}
            {!d.program.installed ? (
              <>
                <NoDomain />
                <InstallCard d={d} program="cloudflared" guide="https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/">
                  <p>{t("Cloudflare answers for your domain with a real certificate and passes visitors on through a connection that this computer opens. You need a domain that uses Cloudflare.")}</p>
                </InstallCard>
              </>
            ) : d.tunnel ? (
              <Existing d={d} tunnel={d.tunnel} />
            ) : (
              <>
                <NoDomain />
                {d.other.exists && <Notice><p>{t("Another Cloudflare tunnel runs on this computer. The hub leaves it alone and makes its own beside it.")}</p></Notice>}
                <NewTunnel d={d} />
                <ProgramCard d={d} program="cloudflared" unit={null} />
              </>
            )}
          </div>
        </>
      )}
    </Loaded>
  );
}

function NoDomain() {
  return (
    <Notice>
      <p>{t("No domain at Cloudflare? Tailscale Funnel gives the hub a public https address without one.")} <Link to="/tailscale?tab=address" className="font-medium underline underline-offset-4">{t("Open the Tailscale page")}</Link></p>
    </Notice>
  );
}

function TunnelState({ d }: { d: View }) {
  if (d.program.service.state !== "active") return <Badge tone="bad">{t("Stopped")}</Badge>;
  return d.health.connections ? <Badge tone="good">{t("Connected")}</Badge> : <Badge tone="warning">{t("Connecting")}</Badge>;
}

/** Runs a change that Cloudflare may refuse because the name leads somewhere else, and asks before it is replaced. */
function useNameChange() {
  const { run, busy } = useAction();
  const confirm = useConfirm();
  const change = async <T,>(send: (replace: boolean) => Promise<T>) => {
    let taken: ApiError | undefined;
    const r = await run(async () => {
      try {
        return await send(false);
      } catch (e) {
        if (!(e instanceof ApiError) || e.code !== "name_in_use") throw e;
        taken = e;
        return undefined;
      }
    });
    if (!taken) return r;
    if (!(await confirm({ title: t("Replace this address?"), text: <><p className="ltr">{taken.message}</p><p className="mt-2">{t("What it leads to now is then no longer reachable under this name.")}</p></>, action: t("Replace"), danger: true }))) return undefined;
    return await run(() => send(true));
  };
  return { change, busy };
}

function KeyForm({ onDone }: { onDone?: () => void }) {
  const { run, busy } = useAction();
  const [key, setKey] = useState("");
  return (
    <form className="max-w-xl space-y-4" onSubmit={(e) => { e.preventDefault(); void run(() => api("PUT", "/access/cloudflare/key", { key }), t("Saved")).then((ok) => { if (ok) { setKey(""); onDone?.(); } }); }}>
      <div className="space-y-2 text-sm text-muted-foreground">
        <p>{t("Create an API token at Cloudflare with exactly these permissions, for the domain you want to use:")}</p>
        <ul className="ltr list-disc ps-5 text-foreground"><li>Account, Cloudflare Tunnel, Edit</li><li>Zone, DNS, Edit</li></ul>
        <Out href="https://dash.cloudflare.com/profile/api-tokens">{t("Create an API token")}</Out>
      </div>
      <Field label={t("API token")} hint={t("The hub stores it encrypted and never shows it again.")}>{(id) => <PasswordInput id={id} value={key} autoComplete="off" onChange={(e) => setKey(e.target.value)} />}</Field>
      <Button type="submit" busy={busy} disabled={!key.trim()}><KeyRound /> {t("Save and check")}</Button>
    </form>
  );
}

function NewTunnel({ d }: { d: View }) {
  const [token, setToken] = useState(false);
  return (
    <Card>
      <CardHeader title={token ? t("Use a tunnel that exists") : t("Make a tunnel for the hub")} hint={token ? t("Paste its token. You then change its addresses at Cloudflare.") : t("The hub makes the tunnel and the address, starts it and checks that it works.")} />
      <div className="space-y-5 p-4">
        {token ? <TokenForm d={d} /> : d.key ? <SetupForm d={d} /> : <KeyForm />}
        <p><Button variant="link" onClick={() => setToken(!token)}>{token ? t("Make a new tunnel instead") : t("I already have a tunnel")}</Button></p>
      </div>
    </Card>
  );
}

function TokenForm({ d }: { d: View }) {
  const { run, busy } = useAction();
  const warn = usePublicWarning(d);
  const [token, setToken] = useState("");
  const port = location.port || "80";
  return (
    <form className="max-w-xl space-y-4" onSubmit={async (e) => { e.preventDefault(); if ((await warn()) && (await run(() => api("POST", "/access/cloudflare/token", { token })))) setToken(""); }}>
      <Field label={t("Token of the tunnel")} hint={t("Paste the whole command that Cloudflare shows for a new connector. The hub finds the token in it.")}>{(id) => <Textarea id={id} className="ltr min-h-24 font-mono text-[12.5px]" autoComplete="off" spellCheck={false} value={token} onChange={(e) => setToken(e.target.value)} />}</Field>
      <Notice>{t("At Cloudflare, let the address lead to the hub's port on this computer, for example {url}.", { url: `http://localhost:${port === "80" || port === "443" ? 8030 : port}` })}</Notice>
      <Button type="submit" busy={busy} disabled={!token.trim() || !d.helper}><Link2 /> {t("Start the tunnel")}</Button>
    </form>
  );
}

function Hostname({ zones, value, onChange }: { zones: Zone[]; value: { sub: string; zone: string }; onChange: (v: { sub: string; zone: string }) => void }) {
  return (
    <div className="grid gap-4 sm:grid-cols-2">
      <Field label={t("Name")} hint={t("Empty uses the domain itself")}>{(id) => <Input id={id} className="ltr" value={value.sub} placeholder="hub" onChange={(e) => onChange({ ...value, sub: e.target.value })} />}</Field>
      <Field label={t("Domain")}>{(id) => <Select id={id} value={value.zone} onChange={(zone) => onChange({ ...value, zone })} options={zones.map((z) => ({ value: z.name, label: <span className="ltr">{z.name}</span> }))} />}</Field>
    </div>
  );
}
const host = (v: { sub: string; zone: string }) => [v.sub.trim().replace(/\.$/, ""), v.zone].filter(Boolean).join(".");

function SetupForm({ d }: { d: View }) {
  const zones = useApi<Zone[]>("/access/cloudflare/zones");
  const { run, busy: forgetting } = useAction();
  const { change, busy } = useNameChange();
  const warn = usePublicWarning(d);
  const [name, setName] = useState("HKMCP Hub");
  const [at, setAt] = useState({ sub: "hub", zone: "" });
  return (
    <Loaded query={zones}>
      {(list) => {
        const v = { ...at, zone: at.zone || (list[0]?.name ?? "") };
        const zone = list.find((z) => z.name === v.zone);
        return (
          <form className="max-w-xl space-y-4" onSubmit={async (e) => { e.preventDefault(); if (await warn()) await change((replace) => api("POST", "/access/cloudflare/setup", { name, hostname: host(v), replace })); }}>
            <Hostname zones={list} value={v} onChange={setAt} />
            <p className="text-sm">{t("The hub answers at")} <span className="ltr font-mono text-[13px] font-medium">https://{host(v)}</span></p>
            {zone && !zone.active && <Notice tone="warning">{t("This domain does not use Cloudflare's name servers yet, so the address does not work until it does.")}</Notice>}
            <Field label={t("Name of the tunnel")} hint={t("Only you see it, at Cloudflare.")}>{(id) => <Input id={id} value={name} maxLength={60} onChange={(e) => setName(e.target.value)} />}</Field>
            <div className="flex flex-wrap gap-2">
              <Button type="submit" busy={busy} disabled={!d.helper || !!d.blocked || !v.zone || !name.trim()}><Globe /> {t("Make the tunnel")}</Button>
              <Button variant="outline" disabled={forgetting || busy} onClick={() => run(() => api("DELETE", "/access/cloudflare/key"))}>{t("Use another key")}</Button>
            </div>
          </form>
        );
      }}
    </Loaded>
  );
}

const tunnelStates: Record<string, [string, "good" | "warning" | "bad" | "neutral"]> = {
  healthy: [mark("Healthy"), "good"], degraded: [mark("Some connections are missing"), "warning"], down: [mark("Down"), "bad"], inactive: [mark("Never connected"), "neutral"],
};

function Existing({ d, tunnel }: { d: View; tunnel: NonNullable<View["tunnel"]> }) {
  const q = useApi<Addresses>(tunnel.managed && d.key ? "/access/cloudflare/addresses" : null, { every: 20_000 });
  const h = d.health;
  const status = q.data && tunnelStates[q.data.status];
  return (
    <>
      {tunnel.managed && !d.key && <Card><CardHeader title={t("Cloudflare key")} hint={t("The tunnel runs without it. To change its addresses, enter a key again.")} /><div className="p-4"><KeyForm /></div></Card>}
      {tunnel.managed && d.key && <Loaded query={q}>{(a) => <AddressList d={d} a={a} />}</Loaded>}
      {!tunnel.managed && <Notice><p>{t("This tunnel was made at Cloudflare. Its addresses are changed there.")}</p><Out href="https://one.dash.cloudflare.com/">{t("Open Cloudflare")}</Out></Notice>}
      <div className="grid grid-cols-1 items-start gap-5 lg:grid-cols-2">
        <Card>
          <CardHeader title={t("Health")}><TunnelState d={d} /></CardHeader>
          <Facts
            items={[
              [t("Name of the tunnel"), tunnel.name],
              [t("Cloudflare says"), status && <Badge tone={status[1]}>{t(status[0])}</Badge>],
              [t("Connections to Cloudflare"), h.connections ?? 0],
              [t("Cloudflare locations"), h.places.length > 0 && <span className="ltr">{h.places.join(", ")}</span>],
              [t("Requests since the start"), h.requests != null && number(h.requests)],
              [t("Failed requests"), h.errors != null && number(h.errors)],
              [t("Tunnel ID"), <span key="i" className="ltr font-mono text-[13px]">{tunnel.id}</span>],
            ]}
          />
          <p className="px-4 pb-4 text-[13px] text-muted-foreground">{t("Cloudflare ends a request after about two minutes without an answer. A tool that works longer than that has to report progress.")}</p>
        </Card>
        <ProgramCard d={d} program="cloudflared" unit="tunnel" onUninstall={<></>} />
        <Manage d={d} managed={tunnel.managed && d.key} />
      </div>
      <LogCard unit="tunnel" />
    </>
  );
}

function AddressList({ d, a }: { d: View; a: Addresses }) {
  const { run, busy } = useAction();
  const confirm = useConfirm();
  const [open, setOpen] = useState<Address | "new">();
  const hub = a.items.filter((x) => x.hub && !x.path);
  const remove = async (x: Address) => {
    const self = d.host.split(":")[0] === x.hostname;
    const text = <>{t("Nobody can open {url} any more. Its name is removed from your domain.", { url: x.hostname })}{d.public_url === `https://${x.hostname}` && <span className="mt-2 block">{t("It is also the hub's public address. The hub forgets it, and AI apps that use it stop working.")}</span>}{self && <strong className="mt-2 block text-foreground">{t("You are using the hub through this address right now, so this page stops working for you too.")}</strong>}</>;
    if (await confirm({ title: t("Remove this address?"), text, action: t("Remove"), danger: true })) await run(() => api("DELETE", `/access/cloudflare/addresses/${x.hostname}`));
  };
  return (
    <>
      {hub.length > 0 && (
        <Card>
          <CardHeader title={t("Secure https address for the hub")} />
          <div className="space-y-5 p-4">{hub.map((x) => <SecureAddress key={x.hostname} url={`https://${x.hostname}`} d={d} open ready={!!d.health.connections} />)}</div>
        </Card>
      )}
      <Card>
        <CardHeader title={t("Addresses")} hint={t("One tunnel can also carry other services in your home, for example a NAS.")}><Button size="sm" onClick={() => setOpen("new")}><Plus /> {t("Add an address")}</Button></CardHeader>
        {a.items.length ? (
          <Table className="mt-2">
            <thead><tr><Th>{t("Address")}</Th><Th>{t("Leads to")}</Th><Th /></tr></thead>
            <tbody>
              {a.items.map((x) => (
                <tr key={`${x.hostname}${x.path ?? ""}`}>
                  <Td><a href={`https://${x.hostname}`} target="_blank" rel="noreferrer" className="ltr font-mono text-[13px] text-primary underline-offset-4 hover:underline">{x.hostname}{x.path && <span className="text-muted-foreground"> {x.path}</span>}</a></Td>
                  <Td>{x.hub ? <Badge tone="accent">{t("The hub")}</Badge> : <span className="ltr font-mono text-[13px]">{x.service}</span>}</Td>
                  <Td className="text-end whitespace-nowrap">
                    {!x.path && <Button size="sm" variant="ghost" disabled={busy} onClick={() => setOpen(x)}>{t("Change")}</Button>}
                    <Button size="sm" variant="ghost" disabled={busy} onClick={() => remove(x)}>{t("Remove")}</Button>
                  </Td>
                </tr>
              ))}
            </tbody>
          </Table>
        ) : <Empty icon={Globe} title={t("No addresses yet")} />}
      </Card>
      <Dialog open={!!open} onOpenChange={(o) => !o && setOpen(undefined)}>
        {open && <AddressForm key={open === "new" ? "new" : open.hostname} d={d} was={open === "new" ? undefined : open} onDone={() => setOpen(undefined)} />}
      </Dialog>
    </>
  );
}

function AddressForm({ d, was, onDone }: { d: View; was?: Address; onDone: () => void }) {
  const zones = useApi<Zone[]>(was ? null : "/access/cloudflare/zones");
  const { change, busy } = useNameChange();
  const warn = usePublicWarning(d);
  const confirm = useConfirm();
  const [to, setTo] = useState(was?.hub ? "hub" : "service");
  const [at, setAt] = useState({ sub: "", zone: "" });
  const [service, setService] = useState(was && !was.hub ? was.service : "");
  const [any, setAny] = useState(was?.any_certificate ?? false);
  const v = { ...at, zone: at.zone || (zones.data?.[0]?.name ?? "") };
  const save = async () => {
    const hostname = was?.hostname ?? host(v);
    const ok = to === "hub" ? await warn() : await confirm({ title: t("Open this service to the internet?"), text: t("Everyone who knows the address can open {service}. Only the service's own sign-in protects it.", { service }), action: t("Open to the internet"), danger: true });
    if (!ok) return;
    const r = await change((replace) => api("POST", "/access/cloudflare/addresses", to === "hub" ? { to, hostname, replace } : { to, hostname, service, any_certificate: any && service.startsWith("https:"), replace }));
    if (r) onDone();
  };
  return (
    <DialogContent title={was ? <span className="ltr">{was.hostname}</span> : t("Add an address")} footer={<Button busy={busy} disabled={(to === "service" && !service.trim()) || (!was && !v.zone)} onClick={save}>{t("Save")}</Button>}>
      <form className="space-y-4" onSubmit={(e) => { e.preventDefault(); void save(); }}>
        {!was && <Loaded query={zones} rows={1}>{(list) => <Hostname zones={list} value={v} onChange={setAt} />}</Loaded>}
        <Field label={t("Leads to")}>{(id) => <Select id={id} value={to} onChange={setTo} options={[{ value: "service", label: t("Another service") }, { value: "hub", label: t("The hub") }]} />}</Field>
        {to === "service" && (
          <>
            <Field label={t("Address of the service")} hint={t("As this computer reaches it, with its port. Without a path.")} required>{(id) => <Input id={id} className="ltr font-mono text-[13px]" value={service} placeholder="http://192.168.1.10:5000" onChange={(e) => setService(e.target.value)} />}</Field>
            {service.startsWith("https:") && <Row label={t("Accept any certificate")} hint={t("Needed for most devices at home, which use a certificate of their own.")}>{(id) => <Switch id={id} checked={any} onCheckedChange={setAny} />}</Row>}
          </>
        )}
      </form>
    </DialogContent>
  );
}

function Manage({ d, managed }: { d: View; managed: boolean }) {
  const { run, busy } = useAction();
  const confirm = useConfirm();
  const off = busy || !d.helper;
  const secret = async () => {
    if (await confirm({ title: t("Give the tunnel a new secret?"), text: t("Do this when somebody may have seen the old one. The tunnel reconnects, which takes a few seconds."), action: t("New secret") })) await run(() => api("POST", "/access/cloudflare/secret"), t("The tunnel has a new secret"));
  };
  const remove = async (everywhere: boolean) => {
    const text = everywhere ? t("The tunnel stops here and is deleted at Cloudflare, together with the names of all its addresses.") : t("The tunnel stops on this computer. At Cloudflare it stays, with its addresses.");
    if (await confirm({ title: t("Remove the tunnel?"), text, action: t("Remove"), danger: true })) await run(() => api("POST", "/access/cloudflare/remove", { everywhere }));
  };
  const forget = async () => {
    if (await confirm({ title: t("Forget this key?"), text: t("The tunnel goes on. To change its addresses you need a key again."), action: t("Forget"), danger: true })) await run(() => api("DELETE", "/access/cloudflare/key"));
  };
  return (
    <Card className="lg:col-span-2">
      <CardHeader title={t("Tunnel")} hint={t("To uninstall cloudflared, remove the tunnel first.")} />
      <div className="flex flex-wrap gap-2 p-4">
        {managed && <Button size="sm" variant="outline" disabled={off} onClick={secret}>{t("New secret")}</Button>}
        {managed && <Button size="sm" variant="outline" disabled={off} onClick={forget}>{t("Forget the key")}</Button>}
        {managed ? <Button size="sm" variant="outline" disabled={off} onClick={() => remove(true)}>{t("Delete the tunnel")}</Button> : <Button size="sm" variant="outline" disabled={off} onClick={() => remove(false)}>{t("Remove from this computer")}</Button>}
      </div>
    </Card>
  );
}
