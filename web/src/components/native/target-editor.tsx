import { useQueryClient } from "@tanstack/react-query";
import { FileUp } from "lucide-react";
import { useState } from "react";
import { toast } from "sonner";
import { Field, ListEditor, Notice, PasswordInput, Row } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Select, Switch } from "@/components/ui/controls";
import { Dialog, SheetContent } from "@/components/ui/dialog";
import { Input, Textarea } from "@/components/ui/input";
import { ApiError, api, type Settings, useApi } from "@/lib/api";
import { ms } from "@/lib/format";
import { mark, useI18n } from "@/lib/i18n";
import { type Auth, authNames, type Credential, folderExample, type Group, idName, type Manager, noRule, osNames, type Rule, type Target, type TargetConfig, useCatalog, web } from "@/lib/native";
import { AccessRow } from "./access";
import { CodeEntry } from "./code";
import { HostKey } from "./host-key";
import { RuleEditor } from "./rule-editor";
import { Problem } from "./shared";
import { SystemFacts } from "./system-facts";

const blank: TargetConfig = {
  os: "", connect_timeout_secs: null, command_timeout_secs: null, keepalive_secs: null, idle_minutes: null, max_parallel: null, reconnect: true, monitor: true, default_dir: "",
  allowed_paths: [], allowed_services: [], allowed_apps: [], allowed_tasks: [], event_logs: [], elevation: "none", shell: "auto", full_control: false, screens: false,
  experimental: true, media: false, privileged_containers: false, capability_hours: null,
};
const ports: Record<Manager, number> = { ssh: 22, windows: 22, esxi: 443, synology: 5001 };
const titles: Record<Manager, [string, string, string]> = {
  ssh: [mark("Add an SSH server"), mark("Any machine with an SSH server: Ubuntu, Debian, Raspberry Pi OS, Synology and others."), mark("Server name")],
  windows: [mark("Add a Windows computer"), mark("The computer needs OpenSSH Server, which is part of Windows. No other program is installed on it."), mark("Computer name")],
  esxi: [mark("Add a VMware ESXi host"), mark("The hub uses the web service of the host itself. Neither vCenter nor SSH is needed."), mark("Name of the host")],
  synology: [mark("Add a Synology NAS"), mark("The hub uses the web service of DSM. An account with administrator rights can do more; a limited one is enough for files."), mark("Name of the NAS")],
};
type Step = "test" | "save" | "connect";
type Asked = { fingerprint: string; key: string; algorithm?: string; changed: boolean; step: Step };
const NEW = "new";
const NEW_GROUP = "\u0001new";

function Section({ title, children }: { title: string; children: React.ReactNode }) {
  return (
    <fieldset className="space-y-4 border-b pb-5 last:border-0">
      <legend className="float-start mb-3 w-full text-sm font-semibold">{title}</legend>
      <div className="clear-both space-y-4">{children}</div>
    </fieldset>
  );
}

/** Adds or changes a server or a computer. Its settings can be tried before they are saved. */
export function TargetEditor({ manager, target, onClose, onSaved }: { manager: Manager; target?: Target; onClose: () => void; onSaved?: (t: Target) => void }) {
  const { t } = useI18n();
  const qc = useQueryClient();
  const win = manager === "windows";
  const device = web(manager);
  const [title, about, nameLabel] = titles[manager];
  const catalog = useCatalog().data;
  const groups = useApi<Group[]>(`/native/groups?manager=${manager}`).data ?? [];
  const stored = useApi<Credential[]>("/native/credentials").data ?? [];
  const defaults = useApi<{ settings: Settings }>("/settings").data?.settings.native ?? {};
  // A computer that was saved for "Save and Connect", and whose connection then failed, is changed and not added twice.
  const [saved, setSaved] = useState(target);
  const domainAt = win && target && !target.local ? target.username.indexOf("\\") : -1;
  const [f, setF] = useState({
    name: target?.name ?? "",
    description: target?.description ?? "",
    local: target?.local ?? false,
    host: target?.host ?? "",
    port: String(target?.port ?? ports[manager]),
    username: domainAt > 0 ? target!.username.slice(domainAt + 1) : (target?.username ?? ""),
    account: domainAt > 0 ? "domain" : "local",
    domain: domainAt > 0 ? target!.username.slice(0, domainAt) : "",
    auth: (target?.auth ?? "password") as Auth,
    credential: target?.credential_id ?? NEW,
    password: "",
    key: "",
    passphrase: "",
    share: false,
    group: target?.group_id ?? "",
    newGroup: "",
    tags: (target?.tags ?? []).join(", "),
    enabled: target?.enabled ?? true,
    access: target?.mcp_enabled ?? false,
    hostKey: "",
  });
  const [config, setConfig] = useState<TargetConfig>(target?.config ?? blank);
  const [rule, setRule] = useState<Rule>(target?.rule ?? noRule);
  const [full, setFull] = useState(target?.config.full_control ?? false);
  const [busy, setBusy] = useState<Step | "">("");
  const [error, setError] = useState<ApiError | null>(null);
  const [asked, setAsked] = useState<Asked | null>(null);
  const [found, setFound] = useState<{ latency_ms: number | null; facts: any; limits: string[] } | null>(null);
  const set = (p: Partial<typeof f>) => {
    setF({ ...f, ...p });
    if ("host" in p || "port" in p) setAsked(null);
  };
  const conf = (p: Partial<TargetConfig>) => setConfig({ ...config, ...p });
  const kept = !!saved && saved.auth === f.auth && !!saved.credential_id;
  const choices = stored.filter((c) => c.kind === f.auth && (c.shared || c.id === saved?.credential_id));

  const body = (hostKey: string) => {
    const secret = f.credential === NEW && (f.auth === "password" ? f.password && { password: f.password } : f.auth === "key" && f.key && { key: f.key, passphrase: f.passphrase });
    return {
      manager,
      name: f.name.trim(),
      description: f.description,
      local: f.local,
      host: f.host.trim(),
      port: Number(f.port) || 0,
      username: f.account === "domain" && f.domain.trim() ? `${f.domain.trim()}\\${f.username.trim()}` : f.username.trim(),
      auth: f.auth,
      credential_id: f.auth === "agent" || f.credential === NEW ? null : f.credential,
      secret: secret || null,
      share: f.share,
      group_id: f.group === NEW_GROUP ? null : f.group || null,
      tags: f.tags.split(",").map((x) => x.trim()).filter(Boolean),
      config: { ...config, ...Object.fromEntries((["allowed_paths", "allowed_services", "allowed_apps", "allowed_tasks", "event_logs"] as const).map((k) => [k, config[k].map((x) => x.trim()).filter(Boolean)])) },
      rule,
      enabled: f.enabled,
      mcp_enabled: f.access,
      host_key: hostKey || null,
    };
  };

  const go = async (step: Step, hostKey = f.hostKey) => {
    setBusy(step);
    setError(null);
    setAsked(null);
    if (step === "test") setFound(null);
    try {
      if (step === "test") {
        setFound(await api("POST", "/native/test", { ...body(hostKey), id: saved?.id ?? null }));
        return;
      }
      const b = body(hostKey);
      if (f.group === NEW_GROUP && f.newGroup.trim()) {
        b.group_id = (await api<{ id: string }>("POST", "/native/groups", { manager, name: f.newGroup.trim() })).id;
        setF({ ...f, group: b.group_id, newGroup: "", hostKey });
      }
      const r = await api<Target>(saved ? "PUT" : "POST", saved ? `/native/targets/${saved.id}` : "/native/targets", b);
      setSaved(r);
      // It has its own request. The hub turns it off by itself when the address or the account changed.
      if (win && full !== (saved?.config.full_control ?? false)) setSaved(await api<Target>("POST", `/native/targets/${r.id}/full-control`, { on: full, understood: full }));
      void qc.invalidateQueries();
      if (step === "connect") await api("POST", "/native/run", { op: `${manager}_${device ? "test_connection" : "connect"}`, params: { [idName[manager]]: r.id } });
      toast.success(step === "connect" ? t("{name} is connected", { name: r.name }) : t("{name} is saved", { name: r.name }));
      void qc.invalidateQueries();
      onSaved?.(r);
      onClose();
    } catch (e) {
      const x = e instanceof ApiError ? e : new ApiError(0, "error", String(e));
      if ((x.code === "host_key_unknown" || x.code === "host_key_changed") && x.data?.key) setAsked({ fingerprint: x.data.fingerprint, key: x.data.key, algorithm: x.data.algorithm, changed: x.code === "host_key_changed", step });
      else setError(x);
    } finally {
      setBusy("");
    }
  };
  const trust = () => {
    const { key, step } = asked!;
    setF({ ...f, hostKey: key });
    void go(step, key);
  };

  const num = (label: string, key: "connect_timeout_secs" | "command_timeout_secs" | "keepalive_secs" | "idle_minutes" | "max_parallel", min: number, max: number, hint?: string) => (
    <Field label={label} hint={hint}>
      {(id) => <Input id={id} type="number" min={min} max={max} placeholder={String(defaults[key] ?? "")} value={config[key] ?? ""} onChange={(e) => conf({ [key]: e.target.value === "" ? null : e.target.valueAsNumber })} />}
    </Field>
  );
  const ready = !!f.name.trim() && (f.local || (!!f.host.trim() && !!f.username.trim()));
  const canTest = f.local || (!!f.host.trim() && !!f.username.trim());
  const group = groups.find((g) => g.id === f.group);
  return (
    <Dialog open onOpenChange={(o) => !o && !busy && onClose()}>
      <SheetContent
        title={target ? t("Edit {name}", { name: target.name }) : t(title)}
        description={t(about)}
        onInteractOutside={(e) => e.preventDefault()}
        footer={
          <>
            <Button variant="outline" className="me-auto" disabled={!canTest || !!busy} busy={busy === "test"} onClick={() => go("test")}>
              {win || device ? t("Test and detect system") : t("Test Connection")}
            </Button>
            <Button variant="outline" disabled={!!busy} onClick={onClose}>
              {t("Cancel")}
            </Button>
            <Button variant="outline" disabled={!ready || !!busy} busy={busy === "save"} onClick={() => go("save")}>
              {t("Save")}
            </Button>
            <Button disabled={!ready || !f.enabled || !!busy} busy={busy === "connect"} onClick={() => go("connect")}>
              {t("Save and Connect")}
            </Button>
          </>
        }
      >
        <form className="space-y-5" autoComplete="off" onSubmit={(e) => e.preventDefault()}>
          <Section title={t("Basic settings")}>
            <Field label={t(nameLabel)} required>
              {(id) => <Input id={id} value={f.name} maxLength={80} onChange={(e) => set({ name: e.target.value })} />}
            </Field>
            <Field label={t("Description")}>{(id) => <Input id={id} value={f.description} maxLength={500} onChange={(e) => set({ description: e.target.value })} />}</Field>
            {win && catalog?.local && (
              <Field label={t("Connection type")}>
                {(id) => (
                  <Select
                    id={id}
                    value={f.local ? "local" : "ssh"}
                    onChange={(v) => set({ local: v === "local" })}
                    options={[
                      { value: "ssh", label: t("Another computer, through SSH") },
                      { value: "local", label: t("This computer, where the hub runs") },
                    ]}
                  />
                )}
              </Field>
            )}
            {f.local ? (
              <Notice>{t("The hub works with the rights of the account it runs under.")}</Notice>
            ) : (
              <>
                <div className="grid gap-4 sm:grid-cols-[1fr_8rem]">
                  <Field label={t("IP address or hostname")} required>
                    {(id) => <Input id={id} value={f.host} className="ltr" spellCheck={false} onChange={(e) => set({ host: e.target.value })} />}
                  </Field>
                  <Field label={device ? t("Port") : t("SSH port")}>{(id) => <Input id={id} type="number" min={1} max={65535} value={f.port} className="ltr" onChange={(e) => set({ port: e.target.value })} />}</Field>
                </div>
                {win && (
                  <div className="grid gap-4 sm:grid-cols-2">
                    <Field label={t("Account type")}>
                      {(id) => (
                        <Select
                          id={id}
                          value={f.account}
                          onChange={(account) => set({ account })}
                          options={[
                            { value: "local", label: t("Local account") },
                            { value: "domain", label: t("Domain account") },
                          ]}
                        />
                      )}
                    </Field>
                    {f.account === "domain" && <Field label={t("Domain")}>{(id) => <Input id={id} value={f.domain} className="ltr" spellCheck={false} onChange={(e) => set({ domain: e.target.value })} />}</Field>}
                  </div>
                )}
                <Field label={t("Username")} required>
                  {(id) => <Input id={id} value={f.username} className="ltr" autoComplete="off" spellCheck={false} onChange={(e) => set({ username: e.target.value })} />}
                </Field>
              </>
            )}
            <div className="grid gap-4 sm:grid-cols-2">
              {manager === "ssh" && (
                <Field label={t("Operating system")}>
                  {(id) => <Select id={id} value={config.os} onChange={(os) => conf({ os })} options={[{ value: "", label: t("Detect automatically") }, ...osNames.map(([value, label]) => ({ value, label }))]} />}
                </Field>
              )}
              <Field label={win ? t("Computer group") : device ? t("Group") : t("Server group")}>
                {(id) => <Select id={id} value={f.group} onChange={(v) => set({ group: v })} options={[{ value: "", label: t("No group") }, ...groups.map((g) => ({ value: g.id, label: g.name })), { value: NEW_GROUP, label: t("New group") }]} />}
              </Field>
              {f.group === NEW_GROUP && <Field label={t("Name of the new group")}>{(id) => <Input id={id} value={f.newGroup} onChange={(e) => set({ newGroup: e.target.value })} />}</Field>}
              <Field label={t("Tags")} hint={t("Separated by commas")}>
                {(id) => <Input id={id} value={f.tags} onChange={(e) => set({ tags: e.target.value })} />}
              </Field>
            </div>
            <Row label={t("Enabled")} hint={t("When off, nothing connects to it.")}>{(id) => <Switch id={id} checked={f.enabled} onCheckedChange={(enabled) => set({ enabled })} />}</Row>
            <AccessRow value={f.access} onChange={(access) => set({ access })} />
          </Section>

          {!f.local && (
            <Section title={t("Authentication")}>
              {!device && <Field label={t("Sign in with")}>
                {(id) => (
                  <Select id={id} value={f.auth} onChange={(v) => set({ auth: v as Auth, credential: v === saved?.auth && saved.credential_id ? saved.credential_id : NEW })} options={(Object.keys(authNames) as Auth[]).map((a) => ({ value: a, label: t(authNames[a]) }))} />
                )}
              </Field>}
              {f.auth === "agent" ? (
                <Notice>{t("The hub asks the SSH agent that runs for its own account. A service often has none; then store a key instead.")}</Notice>
              ) : (
                <>
                  {(kept || choices.length > 0) && (
                    <Field label={t("Credential")}>
                      {(id) => (
                        <Select
                          id={id}
                          value={f.credential}
                          onChange={(credential) => set({ credential })}
                          options={[...choices.map((c) => ({ value: c.id, label: c.id === saved?.credential_id ? t("{name} (in use)", { name: c.name }) : c.name })), { value: NEW, label: f.auth === "password" ? t("Enter a new password") : t("Enter a new key") }]}
                        />
                      )}
                    </Field>
                  )}
                  {f.credential === NEW && (
                    <>
                      {f.auth === "password" ? (
                        <Field label={t("Password")}>{(id) => <PasswordInput id={id} autoComplete="new-password" value={f.password} onChange={(e) => set({ password: e.target.value })} />}</Field>
                      ) : (
                        <>
                          <Field label={t("SSH private key")} hint={t("The whole text of the key file, in OpenSSH or PEM format.")}>
                            {(id) => <Textarea id={id} rows={5} className="ltr font-mono text-xs" spellCheck={false} autoComplete="off" placeholder="-----BEGIN OPENSSH PRIVATE KEY-----" value={f.key} onChange={(e) => set({ key: e.target.value })} />}
                          </Field>
                          <label className="inline-flex h-8 cursor-pointer items-center gap-2 rounded-lg border border-input bg-card px-2.5 text-[13px] font-medium focus-within:ring-2 focus-within:ring-ring hover:bg-accent">
                            <FileUp className="size-4" /> {t("Choose the key file")}
                            <input type="file" className="sr-only" onChange={async (e) => set({ key: (await e.target.files?.[0]?.text()) ?? "" })} />
                          </label>
                          <Field label={t("Passphrase of the key")} hint={t("Leave empty if the key has none.")}>
                            {(id) => <PasswordInput id={id} autoComplete="new-password" value={f.passphrase} onChange={(e) => set({ passphrase: e.target.value })} />}
                          </Field>
                        </>
                      )}
                      <Row label={t("Offer it for other devices too")} hint={t("It can then be chosen when you add another one. It is stored encrypted and never shown again.")}>
                        {(id) => <Switch id={id} checked={f.share} onCheckedChange={(share) => set({ share })} />}
                      </Row>
                    </>
                  )}
                </>
              )}
            </Section>
          )}

          <Section title={t("Permissions for AI apps")}>
            <RuleEditor manager={manager} kind="target" value={rule} onChange={setRule} inherited={group?.rule.profile ?? null} full={win ? { name: f.name.trim() || t("this computer"), on: full, set: setFull } : undefined} />
            <Field label={win ? t("Allowed directories") : device ? t("Allowed folders") : t("Allowed filesystem paths")} hint={t("The file tools stay inside these folders. With the Administrator profile an empty list means every folder; otherwise it means none.")}>
              {(id) => <ListEditor id={id} value={config.allowed_paths} placeholder={folderExample[manager]} addLabel={t("Add a folder")} onChange={(allowed_paths) => conf({ allowed_paths })} />}
            </Field>
            {!device && <Field label={t("Services an Operator may start and stop")} hint={t("Exact names.")}>
              {(id) => <ListEditor id={id} value={config.allowed_services} placeholder={win ? "Spooler" : "nginx"} addLabel={t("Add a service")} onChange={(allowed_services) => conf({ allowed_services })} />}
            </Field>}
            {win && (
              <>
                <Field label={t("Applications an Operator may start and update")} hint={t("Full paths of programs, or WinGet package ids.")}>
                  {(id) => <ListEditor id={id} value={config.allowed_apps} placeholder="Mozilla.Firefox" addLabel={t("Add an application")} onChange={(allowed_apps) => conf({ allowed_apps })} />}
                </Field>
                <Field label={t("Scheduled tasks an Operator may run")}>{(id) => <ListEditor id={id} value={config.allowed_tasks} placeholder="\Backup\Nightly" addLabel={t("Add a task")} onChange={(allowed_tasks) => conf({ allowed_tasks })} />}</Field>
                <Field label={t("More event logs that may be read")} hint={t("Application and System are always readable.")}>
                  {(id) => <ListEditor id={id} value={config.event_logs} placeholder="Microsoft-Windows-TaskScheduler/Operational" addLabel={t("Add a log")} onChange={(event_logs) => conf({ event_logs })} />}
                </Field>
              </>
            )}
          </Section>

          {manager === "synology" && (
            <Section title={t("What this NAS may be used for")}>
              <Row label={t("Functions without a public guide")} hint={t("Containers, backups, Drive, certificates and network settings. Synology does not document them, so an update of DSM can change them.")}>{(id) => <Switch id={id} checked={config.experimental} onCheckedChange={(experimental) => conf({ experimental })} />}</Row>
              <Row label={t("Pictures of cameras for AI apps")} hint={t("When off, AI apps get no picture from Surveillance Station, whatever their permissions are.")}>{(id) => <Switch id={id} checked={config.media} onCheckedChange={(media) => conf({ media })} />}</Row>
              <Row label={t("Containers with full rights")} hint={t("Allows Compose files that ask for privileged mode, the network of the NAS or its system folders. Such a container can take over the NAS.")}>{(id) => <Switch id={id} checked={config.privileged_containers} onCheckedChange={(privileged_containers) => conf({ privileged_containers })} />}</Row>
              <Field label={t("Look for new functions every (hours)")}>{(id) => <Input id={id} type="number" min={1} max={720} placeholder={String(defaults.capability_hours ?? 24)} value={config.capability_hours ?? ""} onChange={(e) => conf({ capability_hours: e.target.value === "" ? null : e.target.valueAsNumber })} />}</Field>
            </Section>
          )}
          <details className="group" open={!!target || undefined}>
            <summary className="cursor-pointer text-sm font-semibold">{t("Advanced settings")}</summary>
            <div className="mt-4 space-y-4">
              <p className="text-[13px] text-muted-foreground">{t("Empty fields use the values from the Settings tab.")}</p>
              <div className="grid gap-4 sm:grid-cols-2">
                {!f.local && num(t("Connection timeout (seconds)"), "connect_timeout_secs", 1, 300)}
                {num(t("Command timeout (seconds)"), "command_timeout_secs", 1, 3600)}
                {!f.local && !device && num(t("Keep-alive (seconds)"), "keepalive_secs", 0, 3600, t("0 turns it off."))}
                {num(t("Disconnect when idle (minutes)"), "idle_minutes", 0, 10080, t("0 keeps the connection open."))}
                {num(t("Operations at the same time"), "max_parallel", 1, 64)}
                {win && (
                  <Field label={t("PowerShell version")}>
                    {(id) => (
                      <Select
                        id={id}
                        value={config.shell}
                        onChange={(v) => conf({ shell: v as TargetConfig["shell"] })}
                        options={[
                          { value: "auto", label: t("PowerShell 7 when installed") },
                          { value: "pwsh", label: "PowerShell 7" },
                          { value: "powershell", label: "Windows PowerShell 5.1" },
                        ]}
                      />
                    )}
                  </Field>
                )}
                {manager === "ssh" && (
                  <Field label={t("Administrator rights")} hint={config.elevation === "sudo_password" ? t("The stored password is sent to sudo on the server, never on a command line.") : undefined}>
                    {(id) => (
                      <Select
                        id={id}
                        value={config.elevation}
                        onChange={(v) => conf({ elevation: v as TargetConfig["elevation"] })}
                        options={[
                          { value: "none", label: t("Only those of the account") },
                          { value: "sudo", label: t("sudo without a password") },
                          ...(f.auth === "password" ? [{ value: "sudo_password", label: t("sudo with the stored password") }] : []),
                        ]}
                      />
                    )}
                  </Field>
                )}
                {!device && <Field label={t("Default working directory")}>{(id) => <Input id={id} value={config.default_dir} className="ltr font-mono text-[13px]" placeholder={win ? "C:\\Users\\Public" : "/home"} onChange={(e) => conf({ default_dir: e.target.value })} />}</Field>}
              </div>
              {!f.local && !device && <Row label={t("Reconnect automatically")} hint={t("After a lost connection, with growing pauses. A command that may have run already is never repeated.")}>{(id) => <Switch id={id} checked={config.reconnect} onCheckedChange={(reconnect) => conf({ reconnect })} />}</Row>}
              <Row label={t("Show CPU, memory and disk use")} hint={t("Asked only while somebody looks at the dashboard.")}>{(id) => <Switch id={id} checked={config.monitor} onCheckedChange={(monitor) => conf({ monitor })} />}</Row>
            </div>
          </details>

          <div aria-live="polite" className="space-y-3">
            {asked && <HostKey web={device} fingerprint={asked.fingerprint} algorithm={asked.algorithm} changed={asked.changed} old={saved?.fingerprint} busy={!!busy} onTrust={trust} />}
            {error && <Problem error={error} />}
            {error?.code === "otp_required" && (saved ? <CodeEntry id={saved.id} onDone={() => void go("connect")} /> : <Notice>{t("Press Save and Connect. Then you can enter the code.")}</Notice>)}
            {found && (
              <div className="space-y-3 rounded-lg border p-3">
                <p className="flex items-center gap-2 text-sm font-medium">
                  <Badge tone="good">{t("Connection works")}</Badge> {ms(found.latency_ms)}
                </p>
                <SystemFacts manager={manager} facts={found.facts} short />
                {found.limits.length > 0 && (
                  <Notice tone="warning">
                    {found.limits.map((l) => (
                      <p key={l} dir="auto">
                        {l}
                      </p>
                    ))}
                  </Notice>
                )}
              </div>
            )}
          </div>
        </form>
      </SheetContent>
    </Dialog>
  );
}
