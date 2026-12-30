import { KeyRound, Plus } from "lucide-react";
import { useState } from "react";
import { CopyButton, Empty, Field, ListEditor, Loaded, Notice, PasswordInput, Row, Time, useConfirm } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardHeader } from "@/components/ui/card";
import { Select, Switch } from "@/components/ui/controls";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import { Input, Textarea } from "@/components/ui/input";
import { Menu, MenuContent, MenuItem, MenuSeparator, MenuTrigger } from "@/components/ui/menu";
import { Table, Td, Th } from "@/components/ui/table";
import { api, useAction, useApi } from "@/lib/api";
import { mark, translate as t } from "@/lib/i18n";
import { Out } from "./shared";

type Part<T> = { data?: T; error?: string };
type TailUser = { id: string; name: string; login: string; role: string; status: string; devices: number; online: boolean; last_seen: string | null };
type AuthKey = { id: string; description: string; created: string; expires: string | null; ended: boolean; reusable: boolean; ephemeral: boolean; approved: boolean; tags: string[] };
type Dns = { nameservers: string[]; names: boolean; search: string[]; split: Record<string, string[]> };
type Rules = { text: string; etag: string };
type Network = { users: Part<TailUser[]>; keys: Part<AuthKey[]>; dns: Part<Dns>; rules: Part<Rules> };

/** The key that lets the hub change things for the whole Tailscale account. */
export function AccountKey({ kind }: { kind: "token" | "client" | null }) {
  const { run, busy } = useAction();
  const confirm = useConfirm();
  const [open, setOpen] = useState(false);
  const [way, setWay] = useState<"client" | "token">("client");
  const [v, setV] = useState({ id: "", secret: "", token: "" });
  const save = async () => {
    const body = way === "client" ? { kind: "client", id: v.id.trim(), secret: v.secret.trim() } : { kind: "token", token: v.token.trim() };
    if (await run(() => api("PUT", "/access/tailscale/key", body), t("Saved"))) {
      setOpen(false);
      setV({ id: "", secret: "", token: "" });
    }
  };
  const remove = async () => {
    if (await confirm({ title: t("Forget this key?"), text: t("The hub can then no longer change devices, users, DNS and access rules. Delete the key at Tailscale too."), action: t("Forget"), danger: true }))
      await run(() => api("DELETE", "/access/tailscale/key"));
  };
  return (
    <Card>
      <CardHeader title={t("Account key")} hint={t("With a key of your Tailscale account you can also approve, rename and remove devices, and change users, invitation keys, DNS and access rules.")}>
        {kind && <Badge tone="good">{kind === "client" ? t("OAuth client") : t("Access token")}</Badge>}
      </CardHeader>
      <div className="flex flex-wrap gap-2 p-4">
        <Button size="sm" variant={kind ? "outline" : "default"} onClick={() => setOpen(true)}><KeyRound /> {kind ? t("Replace the key") : t("Add an account key")}</Button>
        {kind && <Button size="sm" variant="outline" disabled={busy} onClick={remove}>{t("Forget the key")}</Button>}
      </div>
      <Dialog open={open} onOpenChange={setOpen}>
        <DialogContent
          title={t("Account key")}
          description={t("The hub stores it encrypted and never shows it again.")}
          footer={<Button busy={busy} disabled={way === "client" ? !v.id || !v.secret : !v.token} onClick={save}>{t("Save")}</Button>}
        >
          <form className="space-y-4" onSubmit={(e) => { e.preventDefault(); void save(); }}>
            <Field label={t("Kind of key")} hint={way === "client" ? t("Recommended. It does not expire, and you choose what it may do.") : t("It can do everything your account can, and ends after 90 days at most.")}>
              {(id) => <Select id={id} value={way} onChange={(x) => setWay(x as "client" | "token")} options={[{ value: "client", label: t("OAuth client") }, { value: "token", label: t("Access token") }]} />}
            </Field>
            {way === "client" ? (
              <>
                <p className="text-sm text-muted-foreground">{t("Create an OAuth client at Tailscale and allow it to read and write devices, users, invitation keys, DNS and the policy file. Leave out what you do not want to change here.")}</p>
                <Out href="https://login.tailscale.com/admin/settings/oauth">{t("Create an OAuth client")}</Out>
                <Field label={t("Client ID")} required>{(id) => <Input id={id} value={v.id} className="ltr" autoComplete="off" onChange={(e) => setV({ ...v, id: e.target.value })} />}</Field>
                <Field label={t("Client secret")} required>{(id) => <PasswordInput id={id} value={v.secret} autoComplete="off" onChange={(e) => setV({ ...v, secret: e.target.value })} />}</Field>
              </>
            ) : (
              <>
                <Out href="https://login.tailscale.com/admin/settings/keys">{t("Create an access token")}</Out>
                <Field label={t("Access token")} required>{(id) => <PasswordInput id={id} value={v.token} autoComplete="off" placeholder="tskey-api-…" onChange={(e) => setV({ ...v, token: e.target.value })} />}</Field>
              </>
            )}
          </form>
        </DialogContent>
      </Dialog>
    </Card>
  );
}

export function Tailnet({ kind }: { kind: "token" | "client" | null }) {
  const q = useApi<Network>(kind ? "/access/tailscale/network" : null);
  return (
    <div className="space-y-5">
      <AccountKey kind={kind} />
      {kind && (
        <Loaded query={q}>
          {(n) => (
            <>
              <Card>
                <CardHeader title={t("Users")} hint={t("People in your Tailscale network. Invite new ones at Tailscale.")}><Out href="https://login.tailscale.com/admin/users">{t("Open at Tailscale")}</Out></CardHeader>
                <Piece part={n.users}>{(list) => <Users list={list} />}</Piece>
              </Card>
              <Keys part={n.keys} />
              <Card>
                <CardHeader title="DNS" hint={t("Name servers and names for all devices of the network")} />
                <Piece part={n.dns}>{(d) => <DnsForm key={JSON.stringify(d)} saved={d} />}</Piece>
              </Card>
              <Card>
                <CardHeader title={t("Access rules")} hint={t("Who may reach what in your network. Tailscale checks the rules before they are saved.")}><Out href="https://tailscale.com/kb/1018/acls">{t("How rules work")}</Out></CardHeader>
                <Piece part={n.rules}>{(r) => <RulesForm key={r.etag} saved={r} />}</Piece>
              </Card>
            </>
          )}
        </Loaded>
      )}
    </div>
  );
}

function Piece<T>({ part, children }: { part: Part<T>; children: (v: T) => React.ReactNode }) {
  return part.data === undefined ? <Notice tone="warning" className="m-4">{part.error}</Notice> : children(part.data);
}

const roles: Record<string, string> = {
  owner: mark("Owner"), admin: mark("Admin"), "it-admin": mark("IT admin"), "network-admin": mark("Network admin"), "billing-admin": mark("Billing admin"), auditor: mark("Auditor"), member: mark("Member"),
};
const statuses: Record<string, string> = { active: mark("Active"), idle: mark("Idle"), suspended: mark("Suspended"), "needs-approval": mark("Waits for approval"), "over-billing-limit": mark("Over the limit of the plan") };

function Users({ list }: { list: TailUser[] }) {
  const { run, busy } = useAction();
  const confirm = useConfirm();
  const act = (u: TailUser, body: object) => run(() => api("POST", `/access/tailscale/users/${u.id}`, body), t("Saved"));
  const ask = async (u: TailUser, action: "suspend" | "remove") => {
    const title = action === "remove" ? t("Remove {name}?", { name: u.login }) : t("Suspend {name}?", { name: u.login });
    if (await confirm({ title, text: action === "remove" ? t("The user and all their devices leave the network.") : t("Their devices cannot connect until you restore the user."), action: action === "remove" ? t("Remove") : t("Suspend"), danger: true })) await act(u, { action });
  };
  return (
    <Table className="mt-2">
      <thead><tr><Th>{t("Name")}</Th><Th>{t("Role")}</Th><Th>{t("State")}</Th><Th>{t("Devices")}</Th><Th>{t("Last seen")}</Th><Th /></tr></thead>
      <tbody>
        {list.map((u) => (
          <tr key={u.id}>
            <Td><p className="font-medium">{u.name || u.login}</p>{u.name && <p className="ltr text-[13px] text-muted-foreground">{u.login}</p>}</Td>
            <Td>
              {u.role === "owner" || !roles[u.role] ? (roles[u.role] ? t(roles[u.role]!) : u.role) : (
                <Select className="w-40" aria-label={t("Role")} disabled={busy} value={u.role} onChange={(role) => act(u, { action: "role", role })} options={Object.entries(roles).filter(([k]) => k !== "owner").map(([value, label]) => ({ value, label: t(label) }))} />
              )}
            </Td>
            <Td><Badge tone={u.status === "active" ? "good" : u.status === "idle" ? "neutral" : "warning"}>{statuses[u.status] ? t(statuses[u.status]!) : u.status}</Badge></Td>
            <Td>{u.devices}</Td>
            <Td>{u.online ? t("Now") : <Time at={u.last_seen} />}</Td>
            <Td className="text-end">
              {u.role !== "owner" && (
                <Menu>
                  <MenuTrigger asChild><Button size="sm" variant="ghost" disabled={busy}>{t("More")}</Button></MenuTrigger>
                  <MenuContent>
                    {u.status === "needs-approval" && <MenuItem onSelect={() => act(u, { action: "approve" })}>{t("Approve")}</MenuItem>}
                    {u.status === "suspended" ? <MenuItem onSelect={() => act(u, { action: "restore" })}>{t("Restore")}</MenuItem> : <MenuItem onSelect={() => ask(u, "suspend")}>{t("Suspend")}</MenuItem>}
                    <MenuSeparator />
                    <MenuItem danger onSelect={() => ask(u, "remove")}>{t("Remove")}</MenuItem>
                  </MenuContent>
                </Menu>
              )}
            </Td>
          </tr>
        ))}
      </tbody>
    </Table>
  );
}

function Keys({ part }: { part: Part<AuthKey[]> }) {
  const { run, busy } = useAction();
  const confirm = useConfirm();
  const [open, setOpen] = useState(false);
  const fresh = { description: "", days: "7", reusable: false, ephemeral: false, approved: true, tags: [] as string[] };
  const [v, setV] = useState(fresh);
  const [made, setMade] = useState("");
  const add = async () => {
    const r = await run(() => api("POST", "/access/tailscale/auth-keys", { ...v, days: Number(v.days), tags: v.tags.filter(Boolean) }));
    if (r) setMade(r.key);
  };
  const remove = async (k: AuthKey) => {
    if (await confirm({ title: t("Delete this key?"), text: t("New devices cannot join with it any more. Devices that already joined stay."), action: t("Delete"), danger: true })) await run(() => api("DELETE", `/access/tailscale/auth-keys/${k.id}`));
  };
  return (
    <Card>
      <CardHeader title={t("Invitation keys")} hint={t("A device joins your network with such a key, without a sign-in in the browser.")}>
        <Button size="sm" onClick={() => { setV(fresh); setMade(""); setOpen(true); }}><Plus /> {t("New key")}</Button>
      </CardHeader>
      <Piece part={part}>
        {(list) =>
          list.length ? (
            <Table className="mt-2">
              <thead><tr><Th>{t("Description")}</Th><Th>{t("Kind")}</Th><Th>{t("Expires")}</Th><Th /></tr></thead>
              <tbody>
                {list.map((k) => (
                  <tr key={k.id}>
                    <Td><p>{k.description || t("No description")}</p><p className="ltr font-mono text-[13px] text-muted-foreground">{k.id}</p></Td>
                    <Td><div className="flex flex-wrap gap-1">
                      <Badge>{k.reusable ? t("Many devices") : t("One device")}</Badge>
                      {k.ephemeral && <Badge>{t("Temporary devices")}</Badge>}
                      {k.approved && <Badge>{t("Approved at once")}</Badge>}
                      {k.tags.map((x) => <Badge key={x} className="ltr">{x}</Badge>)}
                    </div></Td>
                    <Td>{k.ended ? <Badge tone="neutral">{t("Ended")}</Badge> : <Time at={k.expires} />}</Td>
                    <Td className="text-end"><Button size="sm" variant="ghost" disabled={busy} onClick={() => remove(k)}>{t("Delete")}</Button></Td>
                  </tr>
                ))}
              </tbody>
            </Table>
          ) : <Empty icon={KeyRound} title={t("No invitation keys")} />
        }
      </Piece>
      <Dialog open={open} onOpenChange={setOpen}>
        <DialogContent title={t("New invitation key")} footer={made ? <Button onClick={() => setOpen(false)}>{t("Done")}</Button> : <Button busy={busy} onClick={add}>{t("Create")}</Button>}>
          {made ? (
            <div className="space-y-3 text-sm">
              <Notice tone="warning">{t("Copy the key now. It is not shown again.")}</Notice>
              <div className="flex items-center gap-2"><code className="ltr min-w-0 flex-1 rounded-lg border bg-muted/60 p-3 font-mono text-[12.5px] break-all">{made}</code><CopyButton text={made} /></div>
              <p>{t("On the new device, run:")}</p>
              <div className="flex items-center gap-2"><code className="ltr min-w-0 flex-1 rounded-lg border bg-muted/60 p-3 font-mono text-[12.5px] break-all">sudo tailscale up --auth-key={made}</code><CopyButton text={`sudo tailscale up --auth-key=${made}`} /></div>
            </div>
          ) : (
            <div className="space-y-4">
              <Field label={t("Description")}>{(id) => <Input id={id} value={v.description} maxLength={50} onChange={(e) => setV({ ...v, description: e.target.value })} />}</Field>
              <Field label={t("Valid for days")} hint={t("1 to 90. Devices that joined stay longer.")}>{(id) => <Input id={id} type="number" min={1} max={90} value={v.days} onChange={(e) => setV({ ...v, days: e.target.value })} />}</Field>
              <div className="divide-y">
                <Row label={t("For many devices")}>{(id) => <Switch id={id} checked={v.reusable} onCheckedChange={(x) => setV({ ...v, reusable: x })} />}</Row>
                <Row label={t("Temporary devices")} hint={t("A device leaves the network soon after it goes offline.")}>{(id) => <Switch id={id} checked={v.ephemeral} onCheckedChange={(x) => setV({ ...v, ephemeral: x })} />}</Row>
                <Row label={t("Approved at once")} hint={t("Only matters when your network asks for approval of new devices.")}>{(id) => <Switch id={id} checked={v.approved} onCheckedChange={(x) => setV({ ...v, approved: x })} />}</Row>
              </div>
              <Field label={t("Tags")} hint={t("Needed when the hub uses an OAuth client. The access rules must know the tag.")}>{(id) => <ListEditor id={id} value={v.tags} onChange={(tags) => setV({ ...v, tags })} placeholder="tag:server" />}</Field>
            </div>
          )}
        </DialogContent>
      </Dialog>
    </Card>
  );
}

function DnsForm({ saved }: { saved: Dns }) {
  const { run, busy } = useAction();
  const lines = (s: Record<string, string[]>) => Object.entries(s).map(([d, ips]) => `${d} ${(ips ?? []).join(" ")}`.trim());
  const [v, setV] = useState({ ...saved, split: lines(saved.split) });
  const body = () => ({
    names: v.names,
    nameservers: v.nameservers.map((x) => x.trim()).filter(Boolean),
    search: v.search.map((x) => x.trim()).filter(Boolean),
    split: Object.fromEntries(v.split.map((l) => l.split(/[\s,]+/).filter(Boolean)).filter((p) => p.length).map(([d, ...ips]) => [d, ips])),
  });
  return (
    <div className="space-y-4 p-4">
      <Row label={t("Names for devices (MagicDNS)")} hint={t("Devices reach each other by name instead of address.")}>{(id) => <Switch id={id} checked={v.names} onCheckedChange={(names) => setV({ ...v, names })} />}</Row>
      <div className="grid gap-5 lg:grid-cols-3">
        <Field label={t("Name servers")}>{(id) => <ListEditor id={id} value={v.nameservers} onChange={(nameservers) => setV({ ...v, nameservers })} placeholder="1.1.1.1" />}</Field>
        <Field label={t("Name servers for one domain")} hint={t("The domain first, then its name servers")}>{(id) => <ListEditor id={id} value={v.split} onChange={(split) => setV({ ...v, split })} placeholder="home.lan 192.168.1.1" />}</Field>
        <Field label={t("Search domains")}>{(id) => <ListEditor id={id} value={v.search} onChange={(search) => setV({ ...v, search })} placeholder="home.lan" />}</Field>
      </div>
      <Button size="sm" busy={busy} disabled={JSON.stringify(body()) === JSON.stringify({ names: saved.names, nameservers: saved.nameservers, search: saved.search, split: saved.split })} onClick={() => run(() => api("PUT", "/access/tailscale/dns", body()), t("Saved"))}>{t("Save")}</Button>
    </div>
  );
}

function RulesForm({ saved }: { saved: Rules }) {
  const { run, busy } = useAction();
  const confirm = useConfirm();
  const [text, setText] = useState(saved.text);
  const send = (save: boolean) => run(() => api("PUT", "/access/tailscale/rules", { text, etag: saved.etag ?? "", save }), save ? t("Saved") : t("The rules have no mistakes"));
  return (
    <div className="space-y-3 p-4">
      <Textarea aria-label={t("Access rules")} spellCheck={false} className="ltr min-h-80 font-mono text-[12.5px]" value={text} onChange={(e) => setText(e.target.value)} />
      <div className="flex flex-wrap gap-2">
        <Button size="sm" disabled={busy || text === saved.text} onClick={async () => {
          if (await confirm({ title: t("Save the access rules?"), text: t("They count at once for all devices. A wrong rule can cut off your own way to this hub."), action: t("Save") })) await send(true);
        }}>{t("Save")}</Button>
        <Button size="sm" variant="outline" busy={busy} onClick={() => send(false)}>{t("Check only")}</Button>
      </div>
    </div>
  );
}
