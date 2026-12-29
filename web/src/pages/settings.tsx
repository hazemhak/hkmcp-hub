import { Container, RotateCcw, ShieldAlert } from "lucide-react";
import { type ReactNode, useEffect, useState } from "react";
import { useSearchParams } from "react-router";
import { toast } from "sonner";
import { Field, ListEditor, Loaded, Notice, PageHeader, PasswordInput, Row, Time, useConfirm } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardHeader } from "@/components/ui/card";
import { Select, Switch, Tabs, TabsContent, TabsList, TabsTrigger, Tip } from "@/components/ui/controls";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import { Input, Textarea } from "@/components/ui/input";
import { api, type Network, type Settings as All, useAction, useApi } from "@/lib/api";
import { date } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";

type Section = Exclude<keyof All, "network">;
type State = { settings: All; defaults: All; docker: boolean; pending: unknown; last_rollback: string | null; listeners: { address: string }[]; local_ip: string | null; confirm_seconds: number; certificates: { self_signed: any; custom: any }; backup_passphrase: boolean; update_repository: string; update_token: boolean };
const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

/** Save and undo buttons for one tab. */
function Bar({ dirty, busy, onSave, onUndo, onDefaults, atDefaults, save }: { dirty: boolean; busy: boolean; onSave: () => void; onUndo: () => void; onDefaults: () => void; atDefaults: boolean; save?: string }) {
  const { t } = useI18n();
  return (
    <div className={cn("sticky bottom-0 z-20 flex flex-wrap items-center gap-2 rounded-xl border bg-card p-3", dirty && "shadow-lg")}>
      <Button onClick={onSave} disabled={!dirty} busy={busy}>
        {save ?? t("Save and apply")}
      </Button>
      <Button variant="outline" onClick={onUndo} disabled={!dirty || busy}>
        {t("Undo changes")}
      </Button>
      <Button variant="ghost" className="ms-auto" onClick={onDefaults} disabled={atDefaults || busy}>
        {t("Fill in defaults")}
      </Button>
    </div>
  );
}

function Num({ label, hint, value, onChange, min = 0, max }: { label: string; hint?: string; value: number; onChange: (n: number) => void; min?: number; max?: number }) {
  return <Field label={label} hint={hint}>{(id) => <Input id={id} type="number" min={min} max={max} value={Number.isNaN(value) ? "" : value} onChange={(e) => onChange(e.target.valueAsNumber)} />}</Field>;
}

type Draft = { v: any; set: (p: object) => void };
function useSection(state: State, name: Section) {
  const saved = state.settings[name] as any;
  const [draft, setDraft] = useState<any>(null);
  const v = draft ?? saved;
  return { v, set: (p: object) => setDraft({ ...v, ...p }), dirty: draft !== null && !same(draft, saved), reset: () => setDraft(null), defaults: () => setDraft(state.defaults[name]), atDefaults: same(v, state.defaults[name]) };
}

function Tab({ state, name, children, after }: { state: State; name: Section; children: (d: Draft) => ReactNode; after?: ReactNode }) {
  const { t } = useI18n();
  const s = useSection(state, name);
  const { run, busy } = useAction();
  useGuard(s.dirty);
  const save = async () => {
    const clean = Object.fromEntries(Object.entries(s.v).map(([k, x]) => [k, Array.isArray(x) ? x.map((y) => String(y).trim()).filter(Boolean) : x]));
    // The rest comes fresh from the hub, so an old page cannot undo somebody else's change.
    const ok = await run(async () => {
      const now = await api<State>("GET", "/settings");
      await api("PUT", "/settings", { settings: { ...now.settings, [name]: clean } });
      return true;
    }, t("Saved and in use"));
    if (ok) s.reset();
  };
  return (
    <div className="max-w-3xl space-y-4">
      <Card className="space-y-4 p-4">{children(s)}</Card>
      {after}
      <Bar dirty={s.dirty} busy={busy} onSave={save} onUndo={s.reset} onDefaults={s.defaults} atDefaults={s.atDefaults} />
    </div>
  );
}

/** The browser asks before unsaved changes are lost with the page. */
function useGuard(dirty: boolean) {
  useEffect(() => {
    if (!dirty) return;
    const stop = (e: BeforeUnloadEvent) => e.preventDefault();
    addEventListener("beforeunload", stop);
    return () => removeEventListener("beforeunload", stop);
  }, [dirty]);
}

function Certificates({ state }: { state: State }) {
  const { t } = useI18n();
  const { run, busy } = useAction();
  const [form, setForm] = useState<"upload" | "make" | null>(null);
  const [cert, setCert] = useState("");
  const [key, setKey] = useState("");
  const [names, setNames] = useState<string[]>([]);
  const show = (title: string, c: any) => (
    <div className="space-y-1 text-sm">
      <p className="font-medium">{title}</p>
      {c ? (
        <>
          <p className="ltr break-all text-muted-foreground rtl:text-right">{c.names.join(", ") || c.subject}</p>
          <p className="text-muted-foreground">{t("valid until {date}", { date: date(c.not_after) })}</p>
          <p className="ltr font-mono text-[11px] break-all text-muted-foreground rtl:text-right">SHA-256 {c.sha256}</p>
        </>
      ) : (
        <p className="text-muted-foreground">{t("None yet")}</p>
      )}
    </div>
  );
  const file = (set: (v: string) => void, label: string) => (
    <input type="file" aria-label={label} className="block w-full text-sm file:me-3 file:h-8 file:cursor-pointer file:rounded-lg file:border-0 file:bg-muted file:px-3" onChange={async (e) => set((await e.target.files?.[0]?.text()) ?? "")} />
  );
  return (
    <Card>
      <CardHeader title={t("Certificates")}>
        <Button size="sm" variant="outline" onClick={() => setForm("make")}>
          {t("Create self-signed")}
        </Button>
        <Button size="sm" variant="outline" onClick={() => setForm("upload")}>
          {t("Upload")}
        </Button>
      </CardHeader>
      <div className="grid grid-cols-1 gap-4 p-4 sm:grid-cols-2">
        {show(t("Self-signed"), state.certificates.self_signed)}
        {show(t("Your own"), state.certificates.custom)}
      </div>
      {form && (
        <Dialog open onOpenChange={(o) => !o && setForm(null)}>
          <DialogContent title={form === "make" ? t("Create a self-signed certificate") : t("Upload a certificate")}>
            <form
              className="space-y-4"
              onSubmit={async (e) => {
                e.preventDefault();
                const r = await run(() => (form === "make" ? api("POST", "/tls/self-signed", { names: names.filter((n) => n.trim()) }) : api("POST", "/tls/upload", { certificate: cert, key })), t("Certificate stored"));
                if (r) {
                  setForm(null);
                  setKey("");
                }
              }}
            >
              {form === "make" ? (
                <>
                  <p className="text-sm text-muted-foreground">{t("Browsers show a warning until you trust it. It covers this machine's name and addresses.")}</p>
                  <Field label={t("More names or addresses")}>{(id) => <ListEditor id={id} value={names} onChange={setNames} placeholder="hub.home.arpa" />}</Field>
                </>
              ) : (
                <>
                  <Field label={t("Certificate chain (PEM)")}>
                    {(id) => (
                      <>
                        {file(setCert, t("Certificate chain (PEM)"))}
                        <Textarea id={id} required rows={4} value={cert} className="ltr font-mono text-xs" placeholder="-----BEGIN CERTIFICATE-----" onChange={(e) => setCert(e.target.value)} />
                      </>
                    )}
                  </Field>
                  <Field label={t("Private key (PEM)")}>
                    {(id) => (
                      <>
                        {file(setKey, t("Private key (PEM)"))}
                        <Textarea id={id} required rows={4} value={key} className="ltr font-mono text-xs" placeholder="-----BEGIN PRIVATE KEY-----" autoComplete="off" onChange={(e) => setKey(e.target.value)} />
                      </>
                    )}
                  </Field>
                </>
              )}
              <Button type="submit" className="w-full" busy={busy}>
                {form === "make" ? t("Create") : t("Upload")}
              </Button>
            </form>
          </DialogContent>
        </Dialog>
      )}
    </Card>
  );
}

function NetworkTab({ state, wanted, onApplied }: { state: State; wanted: Network | null; onApplied: () => void }) {
  const { t } = useI18n();
  const confirm = useConfirm();
  const { run, busy } = useAction();
  const saved = state.settings.network;
  const [draft, setDraft] = useState<Network | null>(wanted);
  const [checks, setChecks] = useState<Record<string, string>>({});
  const n = draft ?? saved;
  const set = (p: Partial<Network>) => setDraft({ ...n, ...p });
  const dirty = draft !== null && !same(draft, saved);
  const clean = (): Network => {
    const list = (v: string[]) => v.map((x) => x.trim()).filter(Boolean);
    return { ...n, public_url: n.public_url.trim().replace(/\/$/, ""), trusted_proxies: list(n.trusted_proxies), allowed_ips: list(n.allowed_ips), allowed_origins: list(n.allowed_origins) };
  };
  const check = async (port: number, key: string) => {
    const r = await run(() => api("POST", "/network/check", { bind: n.bind, port }));
    if (r) setChecks({ ...checks, [key]: r.in_use_by_hub ? t("Used by this hub now") : r.free ? t("Free") : t("Not available: {why}", { why: r.error }) });
  };
  const ports = n.port !== saved.port || n.mcp_port !== saved.mcp_port;
  const apply = async () => {
    const ok = await confirm({
      title: t("Try these network settings?"),
      text: (
        <div className="space-y-2">
          <p>{t("The hub opens the new address and keeps the old one open too. You go to the new address and press Keep settings. If that does not happen within {n} seconds, everything goes back.", { n: state.confirm_seconds })}</p>
          {state.docker && ports && <p className="font-medium">{t("In Docker you must first change the port mapping of the container, or the new port cannot be reached.")}</p>}
        </div>
      ),
      action: t("Try them"),
    });
    if (!ok) return;
    const r = await run(() => api<{ url: string }>("POST", "/network/apply", { network: clean() }));
    if (!r) return;
    onApplied();
    setDraft(null);
    const here = window.location;
    const next = new URL(r.url);
    const moves = saved.port !== n.port || saved.tls !== n.tls || saved.bind !== n.bind;
    // Behind a reverse proxy the public address stays the same, and the banner there confirms the change.
    const direct = here.port === String(saved.port) || (here.port === "" && [80, 443].includes(saved.port));
    if (moves && direct) here.assign(`${next.origin}/settings?tab=network`);
  };
  const portField = (key: "port" | "mcp_port", label: string, hint: string, badge?: ReactNode) => (
    <Field label={label} hint={checks[key] ?? hint} badge={badge}>
      {(id) => (
        <div className="flex gap-2">
          <Input id={id} type="number" min={key === "port" ? 1 : 0} max={65535} value={Number.isNaN(n[key]) ? "" : n[key]} onChange={(e) => set({ [key]: e.target.valueAsNumber })} />
          <Button variant="outline" disabled={busy || !n[key]} onClick={() => check(n[key], key)}>
            {t("Check")}
          </Button>
        </div>
      )}
    </Field>
  );
  const docker = state.docker && (
    <Tip text={t("Also change the port mapping of the container")}>
      <Badge tone="warning">
        <Container /> Docker
      </Badge>
    </Tip>
  );
  return (
    <div className="max-w-3xl space-y-4">
      {state.last_rollback && <Notice tone="warning">{state.last_rollback}</Notice>}
      <Card className="space-y-4 p-4">
        <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
          <Field label={t("Listen on address")} hint={t("0.0.0.0 means every network. This machine is {ip}.", { ip: state.local_ip ?? "?" })}>
            {(id) => <Input id={id} value={n.bind} className="ltr" list="addresses" onChange={(e) => set({ bind: e.target.value.trim() })} />}
          </Field>
          <datalist id="addresses">
            {["0.0.0.0", "127.0.0.1", "::", state.local_ip].filter(Boolean).map((a) => (
              <option key={a} value={a!} />
            ))}
          </datalist>
          {portField("port", t("Dashboard port"), t("Default: 8030"), docker)}
          {portField("mcp_port", t("Separate MCP port"), t("0 shares the dashboard port."), docker)}
          <Field label={t("MCP path")} hint={t("Endpoints are below it, such as {path}/home.", { path: n.mcp_path })}>
            {(id) => <Input id={id} value={n.mcp_path} className="ltr" onChange={(e) => set({ mcp_path: e.target.value.trim() })} />}
          </Field>
        </div>
        <Field label="HTTPS">
          {(id) => (
            <Select
              id={id}
              value={n.tls}
              onChange={(tls) => set({ tls: tls as Network["tls"] })}
              options={[
                { value: "off", label: t("Off, or handled by a reverse proxy") },
                { value: "self_signed", label: t("On, with a self-signed certificate") },
                { value: "custom", label: t("On, with your own certificate") },
              ]}
            />
          )}
        </Field>
        {n.tls === "custom" && !state.certificates.custom && <Notice tone="warning">{t("Upload your certificate below first.")}</Notice>}
        <Field label={t("Public address")} hint={t("Set this when clients reach the hub through a domain or tunnel. It appears in endpoint addresses and OAuth.")}>
          {(id) => <Input id={id} value={n.public_url} placeholder="https://hub.example.com" className="ltr" onChange={(e) => set({ public_url: e.target.value })} />}
        </Field>
        <Field label={t("Reverse proxies to trust")} hint={t("Only from these addresses does the hub believe the visitor address and https state that a proxy reports.")}>
          {(id) => <ListEditor id={id} value={n.trusted_proxies} onChange={(trusted_proxies) => set({ trusted_proxies })} placeholder="127.0.0.1" />}
        </Field>
        <Field label={t("Allowed client addresses")} hint={t("Empty means anyone who can reach the hub. Include your own address, or you lock yourself out.")}>
          {(id) => <ListEditor id={id} value={n.allowed_ips} onChange={(allowed_ips) => set({ allowed_ips })} placeholder="192.168.1.0/24" />}
        </Field>
        <Field label={t("Allowed browser origins (CORS)")} hint={t("Web apps on other addresses that may call the hub. MCP clients outside a browser do not need this.")}>
          {(id) => <ListEditor id={id} value={n.allowed_origins} onChange={(allowed_origins) => set({ allowed_origins })} placeholder="https://app.example.com" />}
        </Field>
      </Card>
      <Certificates state={state} />
      <Bar dirty={dirty} busy={busy} save={t("Try the new settings")} onSave={apply} onUndo={() => setDraft(null)} onDefaults={() => setDraft(state.defaults.network)} atDefaults={same(n, state.defaults.network)} />
    </div>
  );
}

function BackupPassphrase({ set: isSet }: { set: boolean }) {
  const { t } = useI18n();
  const { run, busy } = useAction();
  const [value, setValue] = useState("");
  return (
    <Card className="space-y-3 p-4">
      <Field label={t("Passphrase for scheduled backups")} badge={<Badge tone={isSet ? "good" : "warning"}>{isSet ? t("Set") : t("Not set")}</Badge>} hint={t("With a passphrase the backups can be restored on another machine.")}>
        {(id) => <PasswordInput id={id} autoComplete="new-password" value={value} onChange={(e) => setValue(e.target.value)} />}
      </Field>
      <div className="flex gap-2">
        <Button size="sm" busy={busy} disabled={value.length < 10} onClick={async () => (await run(() => api("PUT", "/backup-passphrase", { passphrase: value }), t("Passphrase saved"))) && setValue("")}>
          {t("Save passphrase")}
        </Button>
        {isSet && (
          <Button size="sm" variant="outline" disabled={busy} onClick={() => run(() => api("PUT", "/backup-passphrase", { passphrase: null }), t("Passphrase removed"))}>
            {t("Remove passphrase")}
          </Button>
        )}
      </div>
    </Card>
  );
}

function UpdateToken({ set: isSet }: { set: boolean }) {
  const { t } = useI18n();
  const { run, busy } = useAction();
  const [value, setValue] = useState("");
  return (
    <Card className="space-y-3 p-4">
      <Field
        label={t("GitHub access token")}
        badge={<Badge tone={isSet ? "good" : "neutral"}>{isSet ? t("Set") : t("Not set")}</Badge>}
        hint={t("Only needed when the repository is private. Make a fine-grained token for that one repository, with read-only access to Contents. It is stored encrypted and only sent to GitHub.")}
      >
        {(id) => <PasswordInput id={id} autoComplete="off" value={value} onChange={(e) => setValue(e.target.value)} />}
      </Field>
      <div className="flex flex-wrap items-center gap-2">
        <Button size="sm" busy={busy} disabled={!value.trim()} onClick={async () => (await run(() => api("PUT", "/update-token", { token: value }), t("Token saved"))) && setValue("")}>
          {t("Save token")}
        </Button>
        {isSet && (
          <Button size="sm" variant="outline" disabled={busy} onClick={() => run(() => api("PUT", "/update-token", { token: null }), t("Token removed"))}>
            {t("Remove token")}
          </Button>
        )}
        <a href="https://github.com/settings/personal-access-tokens/new" target="_blank" rel="noreferrer" className="ms-auto text-sm text-primary underline-offset-4 hover:underline">
          {t("Make a token on GitHub")}
        </a>
      </div>
    </Card>
  );
}

function History({ onNetwork }: { onNetwork: (n: Network) => void }) {
  const { t } = useI18n();
  const confirm = useConfirm();
  const q = useApi<{ id: number; changed_at: number; user: string | null; changes: string[] }[]>("/settings/history");
  const { run, busy } = useAction();
  const back = async (id: number) => {
    if (!(await confirm({ title: t("Go back to before this change?"), text: t("Later changes are undone as well. You can come back here to return."), action: t("Go back") }))) return;
    const r = await run(() => api<{ network: Network | null }>("POST", "/settings/rollback", { id }), t("Earlier settings are in use"));
    if (r?.network) {
      onNetwork(r.network);
      toast.info(t("The network settings differ too. Review them and try them here."));
    }
  };
  return (
    <Card className="max-w-3xl">
      <CardHeader title={t("History")} hint={t("The last 50 changes")} />
      <Loaded query={q}>
        {(list) => (
          <ul className="divide-y pt-2">
            {list.map((h) => (
              <li key={h.id} className="flex flex-wrap items-center gap-4 px-4 py-3 text-sm">
                <div className="min-w-0 flex-1">
                  <p className="ltr font-mono text-[13px] break-words rtl:text-right">{h.changes.join(", ") || "–"}</p>
                  <p className="text-[13px] text-muted-foreground">
                    {h.user ?? t("Hub")} · <Time at={h.changed_at} />
                  </p>
                </div>
                <Button size="sm" variant="outline" disabled={busy} onClick={() => back(h.id)}>
                  <RotateCcw /> {t("Go back to before this")}
                </Button>
              </li>
            ))}
            {!list.length && <li className="px-4 py-6 text-sm text-muted-foreground">{t("No changes yet")}</li>}
          </ul>
        )}
      </Loaded>
    </Card>
  );
}

export function Settings() {
  const { t } = useI18n();
  const [params, setParams] = useSearchParams();
  const q = useApi<State>("/settings");
  const [network, setNetwork] = useState<Network | null>(null);
  const tab = params.get("tab") ?? "general";
  const tabs: [string, string][] = [
    ["general", t("General")],
    ["network", t("Network")],
    ["security", t("Security")],
    ["gateway", t("Performance")],
    ["marketplace", t("Marketplace")],
    ["logs", t("Logs")],
    ["backup", t("Backups")],
    ["updates", t("Updates")],
    ["history", t("History")],
  ];
  return (
    <>
      <PageHeader title={t("Settings")} hint={t("Changes take effect at once, without a restart. Network changes are tried first and undone unless you keep them.")} />
      <Loaded query={q}>
        {(s) => (
          <Tabs value={tab} onValueChange={(v) => setParams({ tab: v })}>
            <TabsList className="mb-4">
              {tabs.map(([k, label]) => (
                <TabsTrigger key={k} value={k}>
                  {label}
                </TabsTrigger>
              ))}
            </TabsList>
            <TabsContent value="general">
              <Tab state={s} name="general">
                {({ v, set }) => (
                  <>
                    <Field label={t("Name of this hub")}>{(id) => <Input id={id} maxLength={80} value={v.server_name} onChange={(e) => set({ server_name: e.target.value })} />}</Field>
                    <Field label={t("Language for new visitors")} hint={t("Everyone can switch for themselves at the top of the page.")}>
                      {(id) => <Select id={id} value={v.language} onChange={(language) => set({ language })} options={[{ value: "en", label: "English" }, { value: "ar", label: "العربية" }]} />}
                    </Field>
                    <Field label={t("Appearance for new visitors")}>
                      {(id) => <Select id={id} value={v.theme} onChange={(theme) => set({ theme })} options={[{ value: "system", label: t("Same as device") }, { value: "light", label: t("Light") }, { value: "dark", label: t("Dark") }]} />}
                    </Field>
                  </>
                )}
              </Tab>
            </TabsContent>
            <TabsContent value="network">
              <NetworkTab key={network ? "w" : "s"} state={s} wanted={network} onApplied={() => setNetwork(null)} />
            </TabsContent>
            <TabsContent value="security">
              <Tab state={s} name="security">
                {({ v, set }) => (
                  <>
                    <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                      <Num label={t("Stay signed in for (hours)")} value={v.session_hours} min={1} max={720} onChange={(session_hours) => set({ session_hours })} />
                      <Num label={t("Sign-in attempts per minute")} hint={t("Per address and per user")} value={v.login_attempts_per_minute} min={1} onChange={(login_attempts_per_minute) => set({ login_attempts_per_minute })} />
                    </div>
                    <Row label={t("Let apps sign in with OAuth")} hint={t("Needed by Claude and ChatGPT. You approve every app yourself.")}>
                      {(id) => <Switch id={id} checked={v.oauth_enabled} onCheckedChange={(oauth_enabled) => set({ oauth_enabled })} />}
                    </Row>
                    <Field label={t("Programs that servers may run")} hint={t("By name, or with the full path for your own programs. Anything else is refused.")}>
                      {(id) => <ListEditor id={id} value={v.allowed_commands} onChange={(allowed_commands) => set({ allowed_commands })} placeholder="npx" />}
                    </Field>
                    <Field label={t("Packages that may be installed")} hint={t("Empty means any package an administrator approves. Use * for a group, such as @modelcontextprotocol/*.")}>
                      {(id) => <ListEditor id={id} value={v.allowed_packages} onChange={(allowed_packages) => set({ allowed_packages })} placeholder="@modelcontextprotocol/*" />}
                    </Field>
                    <Field label={t("Private networks that servers may reach")} hint={t("Only counts for servers where private addresses are allowed. All others can reach only the internet.")}>
                      {(id) => <ListEditor id={id} value={v.lan_allowlist} onChange={(lan_allowlist) => set({ lan_allowlist })} placeholder="192.168.0.0/16" />}
                    </Field>
                    <Notice tone="warning">
                      <span className="flex items-start gap-2">
                        <ShieldAlert className="mt-0.5 size-4 shrink-0" /> {t("Shells such as bash or PowerShell are always refused, even when listed.")}
                      </span>
                    </Notice>
                  </>
                )}
              </Tab>
            </TabsContent>
            <TabsContent value="gateway">
              <Tab state={s} name="gateway">
                {({ v, set }) => (
                  <>
                    <Field label={t("Tool names")} hint={t("Prefixes keep names stable when you add servers.")}>
                      {(id) => <Select id={id} value={v.tool_prefix} onChange={(tool_prefix) => set({ tool_prefix })} options={[{ value: "always", label: t("Always start with the server's short name") }, { value: "on_conflict", label: t("Only when two tools have the same name") }]} />}
                    </Field>
                    <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                      <Num label={t("Connection timeout (seconds)")} value={v.connect_timeout_secs} min={1} onChange={(x) => set({ connect_timeout_secs: x })} />
                      <Num label={t("Request timeout (seconds)")} value={v.call_timeout_secs} min={1} onChange={(x) => set({ call_timeout_secs: x })} />
                      <Num label={t("Requests at the same time")} value={v.max_concurrency} min={1} onChange={(x) => set({ max_concurrency: x })} />
                      <Num label={t("Requests that may wait")} hint={t("Beyond this the hub answers “busy”.")} value={v.max_queue} onChange={(x) => set({ max_queue: x })} />
                      <Num label={t("Requests at the same time per server")} value={v.per_server_concurrency} min={1} onChange={(x) => set({ per_server_concurrency: x })} />
                      <Num label={t("Largest request (MB)")} value={v.max_body_mb} min={1} onChange={(x) => set({ max_body_mb: x })} />
                      <Num label={t("Stop idle servers after (seconds)")} hint={t("0 keeps them running.")} value={v.idle_shutdown_secs} onChange={(x) => set({ idle_shutdown_secs: x })} />
                      <Num label={t("Remember tool lists for (seconds)")} value={v.cache_secs} min={5} onChange={(x) => set({ cache_secs: x })} />
                      <Num label={t("Check servers every (seconds)")} value={v.health_interval_secs} min={5} onChange={(x) => set({ health_interval_secs: x })} />
                      <Num label={t("Pause a server after failures in a row")} value={v.breaker_threshold} min={1} onChange={(x) => set({ breaker_threshold: x })} />
                      <Num label={t("Length of that pause (seconds)")} value={v.breaker_cooldown_secs} min={1} onChange={(x) => set({ breaker_cooldown_secs: x })} />
                    </div>
                  </>
                )}
              </Tab>
            </TabsContent>
            <TabsContent value="marketplace">
              <Tab state={s} name="marketplace">
                {({ v, set }) => (
                  <>
                    <Row label={t("Keep the catalog up to date")} hint={t("Downloads only what changed. This never installs anything.")}>
                      {(id) => <Switch id={id} checked={v.auto_sync} onCheckedChange={(auto_sync) => set({ auto_sync })} />}
                    </Row>
                    <Num label={t("Check every (minutes)")} value={v.interval_minutes} min={15} onChange={(x) => set({ interval_minutes: x })} />
                    <Row label={t("Show logos")} hint={t("Your browser loads them from the publishers' sites, which then see your address.")}>
                      {(id) => <Switch id={id} checked={v.load_icons} onCheckedChange={(load_icons) => set({ load_icons })} />}
                    </Row>
                    <Row label={t("Update installed servers without asking")} hint={t("Off is safer. When on, new versions from publishers run on this machine without your approval.")}>
                      {(id) => <Switch id={id} checked={v.auto_upgrade} onCheckedChange={(auto_upgrade) => set({ auto_upgrade })} />}
                    </Row>
                  </>
                )}
              </Tab>
            </TabsContent>
            <TabsContent value="logs">
              <Tab state={s} name="logs">
                {({ v, set }) => (
                  <>
                    <Field label={t("How much to log")}>
                      {(id) => (
                        <Select
                          id={id}
                          value={v.level}
                          onChange={(level) => set({ level })}
                          options={[
                            { value: "error", label: t("Errors") },
                            { value: "warn", label: t("Warnings and up") },
                            { value: "info", label: t("Information and up") },
                            { value: "debug", label: t("Everything") },
                          ]}
                        />
                      )}
                    </Field>
                    <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
                      <Num label={t("Keep requests (days)")} value={v.request_log_days} min={1} onChange={(x) => set({ request_log_days: x })} />
                      <Num label={t("Keep the audit log (days)")} value={v.audit_log_days} min={1} onChange={(x) => set({ audit_log_days: x })} />
                      <Num label={t("Keep log files (days)")} value={v.file_days} min={1} onChange={(x) => set({ file_days: x })} />
                    </div>
                  </>
                )}
              </Tab>
            </TabsContent>
            <TabsContent value="backup">
              <Tab state={s} name="backup" after={<BackupPassphrase set={s.backup_passphrase} />}>
                {({ v, set }) => (
                  <>
                    <Row label={t("Make backups automatically")}>{(id) => <Switch id={id} checked={v.scheduled} onCheckedChange={(scheduled) => set({ scheduled })} />}</Row>
                    <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                      <Num label={t("Every (hours)")} value={v.interval_hours} min={1} onChange={(x) => set({ interval_hours: x })} />
                      <Num label={t("Backups to keep")} value={v.keep} min={1} onChange={(x) => set({ keep: x })} />
                    </div>
                  </>
                )}
              </Tab>
            </TabsContent>
            <TabsContent value="updates">
              <Tab state={s} name="updates" after={<UpdateToken set={s.update_token} />}>
                {({ v, set }) => (
                  <>
                    <Row label={t("Look for new versions of the hub")} hint={t("Only tells you. Installing always needs your approval.")}>
                      {(id) => <Switch id={id} checked={v.check} onCheckedChange={(check) => set({ check })} />}
                    </Row>
                    <Field label={t("Update address")} hint={t("Leave it empty for the releases of this project on GitHub. Another GitHub repository or the address of a latest.json file also works. Updates must carry the signature this build trusts.")}>
                      {(id) => <Input id={id} value={v.feed_url} className="ltr" placeholder={s.update_repository} onChange={(e) => set({ feed_url: e.target.value.trim() })} />}
                    </Field>
                  </>
                )}
              </Tab>
            </TabsContent>
            <TabsContent value="history">
              <History
                onNetwork={(n) => {
                  setNetwork(n);
                  setParams({ tab: "network" });
                }}
              />
            </TabsContent>
          </Tabs>
        )}
      </Loaded>
    </>
  );
}
