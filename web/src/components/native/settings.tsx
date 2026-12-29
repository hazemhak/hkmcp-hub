import { KeyRound, Pencil, Plus, Terminal, Trash2, UsersRound } from "lucide-react";
import { type ReactNode, useEffect, useState } from "react";
import { CodeBlock, Empty, Field, Loaded, Notice, PasswordInput, Row, SearchInput, Time, useConfirm } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardHeader } from "@/components/ui/card";
import { Checkbox, Select, Switch } from "@/components/ui/controls";
import { Dialog, DialogContent, SheetContent } from "@/components/ui/dialog";
import { Input, Textarea } from "@/components/ui/input";
import { api, type Settings, useAction, useApi } from "@/lib/api";
import { mark, useI18n } from "@/lib/i18n";
import { categoryNames, type Credential, type Group, type Manager, noRule, type Preset, type Rule, type Target, useCatalog } from "@/lib/native";
import { cn } from "@/lib/utils";
import { DataTable } from "./data-table";
import { RuleEditor } from "./rule-editor";
import { ProfileBadge } from "./shared";

type State = { settings: Settings; defaults: Settings };

/** Changes to the managers' settings, kept here until they are saved. */
function useNative() {
  const { t } = useI18n();
  const q = useApi<State>("/settings");
  const { run, busy } = useAction();
  const [draft, setDraft] = useState<Record<string, any>>({});
  const v = { ...q.data?.settings.native, ...draft };
  const dirty = Object.entries(draft).some(([k, x]) => JSON.stringify(x) !== JSON.stringify(q.data?.settings.native[k]));
  useEffect(() => {
    if (!dirty) return;
    const stop = (e: BeforeUnloadEvent) => e.preventDefault();
    addEventListener("beforeunload", stop);
    return () => removeEventListener("beforeunload", stop);
  }, [dirty]);
  const save = async () => {
    const ok = await run(async () => {
      // The rest comes fresh from the hub, so an old page cannot undo somebody else's change.
      const now = await api<State>("GET", "/settings");
      await api("PUT", "/settings", { settings: { ...now.settings, native: { ...now.settings.native, ...draft } } });
      return true;
    }, t("Saved and in use"));
    if (ok) setDraft({});
  };
  return { q, v, set: (p: object) => setDraft({ ...draft, ...p }), dirty, busy, save, undo: () => setDraft({}), defaults: q.data?.defaults.native ?? {} };
}
function SaveBar({ s, keys }: { s: ReturnType<typeof useNative>; keys: string[] }) {
  const { t } = useI18n();
  return (
    <div className={cn("sticky bottom-0 z-20 flex flex-wrap items-center gap-2 rounded-xl border bg-card p-3", s.dirty && "shadow-lg")}>
      <Button onClick={s.save} disabled={!s.dirty} busy={s.busy}>
        {t("Save and apply")}
      </Button>
      <Button variant="outline" onClick={s.undo} disabled={!s.dirty || s.busy}>
        {t("Undo changes")}
      </Button>
      <Button variant="ghost" className="ms-auto" disabled={s.busy} onClick={() => s.set(Object.fromEntries(keys.map((k) => [k, s.defaults[k]])))}>
        {t("Fill in defaults")}
      </Button>
    </div>
  );
}

const limits: { key: string; label: string; min: number; max: number; hint?: string }[] = [
  { key: "connect_timeout_secs", label: mark("Connection timeout (seconds)"), min: 1, max: 300 },
  { key: "command_timeout_secs", label: mark("Command timeout (seconds)"), min: 1, max: 3600 },
  { key: "keepalive_secs", label: mark("Keep-alive (seconds)"), min: 0, max: 3600, hint: mark("0 turns it off.") },
  { key: "idle_minutes", label: mark("Disconnect when idle (minutes)"), min: 0, max: 10080, hint: mark("0 keeps the connection open.") },
  { key: "shell_idle_minutes", label: mark("Close unused PowerShell sessions after (minutes)"), min: 0, max: 1440, hint: mark("0 keeps them as long as the connection.") },
  { key: "refresh_secs", label: mark("Refresh the dashboard every (seconds)"), min: 5, max: 3600 },
  { key: "max_parallel", label: mark("Operations at the same time on one machine"), min: 1, max: 64 },
  { key: "max_output_kb", label: mark("Largest command output (KB)"), min: 16, max: 16384 },
  { key: "max_transfer_mb", label: mark("Largest file transfer (MB)"), min: 1, max: 102400 },
  { key: "approval_minutes", label: mark("A request for approval expires after (minutes)"), min: 1, max: 1440 },
  { key: "approval_wait_secs", label: mark("An app waits for your decision for (seconds)"), min: 0, max: 300, hint: mark("After that it is told to ask again once you have decided.") },
  { key: "activity_days", label: mark("Keep the history for (days)"), min: 1, max: 3650 },
];

function Limits() {
  const { t } = useI18n();
  const s = useNative();
  return (
    <Loaded query={s.q}>
      {() => (
        <div className="max-w-3xl space-y-4">
          <Card className="space-y-4 p-4">
            <Notice>{t("These values count for both managers. A server or computer can have its own.")}</Notice>
            <div className="grid gap-4 sm:grid-cols-2">
              {limits.map((l) => (
                <Field key={l.key} label={t(l.label)} hint={l.hint && t(l.hint)}>
                  {(id) => <Input id={id} type="number" min={l.min} max={l.max} value={Number.isNaN(s.v[l.key]) ? "" : s.v[l.key]} onChange={(e) => s.set({ [l.key]: e.target.valueAsNumber })} />}
                </Field>
              ))}
            </div>
          </Card>
          <SaveBar s={s} keys={limits.map((l) => l.key)} />
        </div>
      )}
    </Loaded>
  );
}

const modes: [string, string, string][] = [
  ["compact", mark("Compact Mode"), mark("A few grouped tools with an action to choose. Best for most AI apps, because a long list of tools costs them attention.")],
  ["full", mark("Full Mode"), mark("One tool for every operation.")],
  ["both", mark("Both"), mark("Grouped and single tools together. Only for special cases.")],
];

function ToolSettings({ manager }: { manager: Manager }) {
  const { t } = useI18n();
  const s = useNative();
  const catalog = useCatalog().data;
  const off: string[] = s.v[`${manager}_categories_off`] ?? [];
  const ops = catalog?.ops.filter((o) => o.manager === manager) ?? [];
  return (
    <Loaded query={s.q}>
      {() => (
        <div className="max-w-3xl space-y-4">
          <Card className="p-4">
            <h2 className="text-sm font-semibold">{t("Which tools AI apps see")}</h2>
            <p className="mt-0.5 mb-3 text-[13px] text-muted-foreground">{t("Permissions and approvals are the same in every mode. An app can have its own mode under Apps and keys.")}</p>
            <div role="radiogroup" aria-label={t("Which tools AI apps see")} className="space-y-2">
              {modes.map(([value, label, hint]) => {
                const on = s.v[`${manager}_mode`] === value;
                return (
                  <button key={value} type="button" role="radio" aria-checked={on} onClick={() => s.set({ [`${manager}_mode`]: value })} className={cn("block w-full rounded-lg border p-3 text-start text-sm outline-none hover:bg-muted/50 focus-visible:ring-2 focus-visible:ring-ring", on && "border-primary bg-accent")}>
                    <span className="flex items-center gap-2 font-medium">
                      {t(label)}
                      {value === "compact" && catalog && <Badge>{t("{n} tools", { n: catalog.grouped[manager].length })}</Badge>}
                      {value === "full" && catalog && <Badge>{t("{n} tools", { n: ops.length })}</Badge>}
                    </span>
                    <span className="text-[13px] text-muted-foreground">{t(hint)}</span>
                  </button>
                );
              })}
            </div>
          </Card>
          <Card className="p-4">
            <h2 className="text-sm font-semibold">{t("Kinds of operations")}</h2>
            <p className="mt-0.5 text-[13px] text-muted-foreground">{t("What is off here is off for everyone, whatever the permissions say, and its tools disappear.")}</p>
            <div className="divide-y">
              {catalog?.categories
                .filter((c) => ops.some((o) => o.category === c))
                .map((c) => (
                  <Row key={c} label={t(categoryNames[c]!)} hint={t("{n} operations", { n: ops.filter((o) => o.category === c).length })}>
                    {(id) => <Switch id={id} checked={!off.includes(c)} onCheckedChange={(on) => s.set({ [`${manager}_categories_off`]: on ? off.filter((x) => x !== c) : [...off, c] })} />}
                  </Row>
                ))}
            </div>
          </Card>
          <SaveBar s={s} keys={[`${manager}_mode`, `${manager}_categories_off`]} />
        </div>
      )}
    </Loaded>
  );
}

type Client = { id: string; name: string; kind: "key" | "app" | "playground" | "gone"; user: string; limited: boolean; mode: string; rule: Rule; targets: string[] | null };

function ClientDialog({ manager, client: c, onClose }: { manager: Manager; client: Client; onClose: () => void }) {
  const { t } = useI18n();
  const { run, busy } = useAction();
  const targets = useApi<Target[]>("/native/targets").data ?? [];
  const [mode, setMode] = useState(c.mode);
  const [rule, setRule] = useState<Rule>({ ...noRule, ...c.rule });
  const [only, setOnly] = useState<string[] | null>(c.targets);
  const save = async (b: object) => {
    if (await run(() => api("PUT", "/native/clients", { id: c.id, ...b }), t("Saved and in use"))) onClose();
  };
  const gone = (only ?? []).filter((x) => !targets.some((y) => y.id === x));
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <SheetContent
        title={t("Limits of {name}", { name: c.name })}
        description={t("A limit only takes away. What a server allows stays the most this app can get. It counts for both managers.")}
        footer={
          <>
            {c.limited && (
              <Button variant="ghost" className="me-auto" disabled={busy} onClick={() => save({})}>
                {t("Remove all limits")}
              </Button>
            )}
            <Button variant="outline" onClick={onClose}>
              {t("Cancel")}
            </Button>
            <Button busy={busy} onClick={() => save({ mode: mode || null, rule, targets: only && only.filter((x) => !gone.includes(x)) })}>
              {t("Save")}
            </Button>
          </>
        }
      >
        <div className="space-y-5">
          {c.kind === "app" && <Notice>{t("Apps are recognised by the name they give themselves. For a limit that nobody can get around, give the app its own API key and limit that.")}</Notice>}
          <Field label={t("Tools it sees")}>
            {(id) => <Select id={id} value={mode} onChange={setMode} options={[{ value: "", label: t("As set for the manager") }, ...modes.map(([value, label]) => ({ value, label: t(label) }))]} />}
          </Field>
          <Row label={t("Only chosen servers and computers")}>{(id) => <Switch id={id} checked={only !== null} onCheckedChange={(on) => setOnly(on ? [] : null)} />}</Row>
          {only !== null && (
            <ul className="max-h-60 divide-y overflow-y-auto rounded-lg border">
              {targets.map((x) => (
                <li key={x.id}>
                  <label className="flex cursor-pointer items-center gap-3 px-3 py-2 text-sm">
                    <Checkbox checked={only.includes(x.id)} onCheckedChange={(v) => setOnly(v ? [...only, x.id] : only.filter((y) => y !== x.id))} />
                    <span className="flex-1" dir="auto">
                      {x.name}
                    </span>
                    <span className="text-xs text-muted-foreground">{x.manager === "ssh" ? "SSH" : "Windows"}</span>
                  </label>
                </li>
              ))}
              {!targets.length && <li className="p-3 text-sm text-muted-foreground">{t("Nothing to show")}</li>}
            </ul>
          )}
          <div>
            <h3 className="mb-2 text-sm font-semibold">{t("Permissions")}</h3>
            <RuleEditor manager={rule.profile === "custom" ? undefined : manager} kind="client" value={rule} onChange={setRule} />
          </div>
        </div>
      </SheetContent>
    </Dialog>
  );
}

function Clients({ manager }: { manager: Manager }) {
  const { t } = useI18n();
  const q = useApi<Client[]>("/native/clients");
  const [open, setOpen] = useState<Client | null>(null);
  const kinds = { key: t("API key"), app: t("App"), playground: t("Playground"), gone: t("No longer there") };
  return (
    <Card>
      <CardHeader title={t("Apps and keys")} hint={t("Choose what each app may do with your servers and computers. Without a limit, the permissions of each server decide.")} className="pb-3" />
      <Loaded query={q}>
        {(all) => (
          <DataTable
            rows={all}
            id={(c) => c.id}
            first={["name", 1]}
            onPick={setOpen}
            columns={[
              { key: "name", label: t("Name"), sort: (c) => c.name, cell: (c) => <span className="font-medium" dir="auto">{c.name}</span> },
              { key: "kind", label: t("Kind"), sort: (c) => c.kind, cell: (c) => kinds[c.kind] },
              { key: "user", label: t("User"), sort: (c) => c.user, cell: (c) => c.user || "–" },
              { key: "mode", label: t("Tools"), sort: (c) => c.mode, cell: (c) => (c.mode ? t(modes.find((m) => m[0] === c.mode)![1]) : t("As set for the manager")) },
              { key: "rule", label: t("Permissions"), cell: (c) => (c.rule.profile ? <ProfileBadge profile={c.rule.profile} /> : c.rule.deny.length || c.targets ? <Badge tone="accent">{t("Limited")}</Badge> : t("No extra limit")) },
              {
                key: "do",
                label: t("Change"),
                quiet: true,
                cell: (c) => (
                  <Button size="sm" variant="ghost" onClick={() => setOpen(c)}>
                    <Pencil /> {t("Change")}
                  </Button>
                ),
              },
            ]}
          />
        )}
      </Loaded>
      {open && <ClientDialog manager={manager} client={open} onClose={() => setOpen(null)} />}
    </Card>
  );
}

function CredentialDialog({ credential, onClose }: { credential?: Credential; onClose: () => void }) {
  const { t } = useI18n();
  const { run, busy } = useAction();
  const [f, setF] = useState({ name: credential?.name ?? "", kind: credential?.kind ?? "password", password: "", key: "", passphrase: "" });
  const set = (p: Partial<typeof f>) => setF({ ...f, ...p });
  const filled = f.kind === "password" ? f.password : f.key;
  const save = async () => {
    const secret = filled ? (f.kind === "password" ? { password: f.password } : { key: f.key, passphrase: f.passphrase }) : null;
    const r = await run(() => (credential ? api("PUT", `/native/credentials/${credential.id}`, { name: f.name, secret }) : api("POST", "/native/credentials", { name: f.name, secret })), t("Credential saved"));
    if (r) onClose();
  };
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent
        title={credential ? t("Change {name}", { name: credential.name }) : t("Store a credential")}
        description={t("It is stored encrypted. Nobody can read it again, not even here.")}
        footer={
          <Button busy={busy} disabled={!f.name.trim() || (!credential && !filled)} onClick={save}>
            {t("Save")}
          </Button>
        }
      >
        <form className="space-y-4" autoComplete="off" onSubmit={(e) => e.preventDefault()}>
          <Field label={t("Name")} required>
            {(id) => <Input id={id} value={f.name} maxLength={80} onChange={(e) => set({ name: e.target.value })} />}
          </Field>
          {!credential && (
            <Field label={t("Kind")}>
              {(id) => (
                <Select
                  id={id}
                  value={f.kind}
                  onChange={(v) => set({ kind: v as Credential["kind"] })}
                  options={[
                    { value: "password", label: t("Password") },
                    { value: "key", label: t("SSH private key") },
                  ]}
                />
              )}
            </Field>
          )}
          {credential && credential.used_by.length > 0 && <Notice>{t("A new secret is used at once by: {names}", { names: credential.used_by.map((u) => u.name).join(", ") })}</Notice>}
          {f.kind === "password" ? (
            <Field label={credential ? t("New password") : t("Password")} hint={credential && t("Leave empty to keep the current one.")}>
              {(id) => <PasswordInput id={id} autoComplete="new-password" value={f.password} onChange={(e) => set({ password: e.target.value })} />}
            </Field>
          ) : (
            <>
              <Field label={credential ? t("New private key") : t("SSH private key")} hint={credential && t("Leave empty to keep the current one.")}>
                {(id) => <Textarea id={id} rows={5} className="ltr font-mono text-xs" spellCheck={false} placeholder="-----BEGIN OPENSSH PRIVATE KEY-----" value={f.key} onChange={(e) => set({ key: e.target.value })} />}
              </Field>
              <Field label={t("Passphrase of the key")}>{(id) => <PasswordInput id={id} autoComplete="new-password" value={f.passphrase} onChange={(e) => set({ passphrase: e.target.value })} />}</Field>
            </>
          )}
        </form>
      </DialogContent>
    </Dialog>
  );
}

function useRemove() {
  const { t } = useI18n();
  const confirm = useConfirm();
  const { run } = useAction();
  return async (path: string, name: string, text: string) => {
    if (await confirm({ title: t("Remove {name}?", { name }), text, action: t("Remove"), danger: true })) await run(() => api("DELETE", path), t("{name} was removed", { name }));
  };
}
function RowButtons({ name, onEdit, onRemove, locked }: { name: string; onEdit: () => void; onRemove: () => void; locked?: boolean }) {
  const { t } = useI18n();
  return (
    <div className="flex justify-end gap-1">
      <Button size="icon-sm" variant="ghost" aria-label={t("Change {name}", { name })} onClick={onEdit}>
        <Pencil />
      </Button>
      <Button size="icon-sm" variant="ghost" disabled={locked} aria-label={t("Remove {name}", { name })} onClick={onRemove}>
        <Trash2 />
      </Button>
    </div>
  );
}

function Credentials() {
  const { t } = useI18n();
  const q = useApi<Credential[]>("/native/credentials");
  const [open, setOpen] = useState<Credential | "new" | null>(null);
  const remove = useRemove();
  return (
    <Card>
      <CardHeader title={t("Credentials")} hint={t("Passwords and keys for both managers. They never reach AI apps, logs or exported settings.")} className="pb-3">
        <Button size="sm" onClick={() => setOpen("new")}>
          <Plus /> {t("Store a credential")}
        </Button>
      </CardHeader>
      <Loaded query={q}>
        {(all) =>
          all.length ? (
            <DataTable
              rows={all}
              id={(c) => c.id}
              first={["name", 1]}
              columns={[
                {
                  key: "name",
                  label: t("Name"),
                  sort: (c) => c.name,
                  cell: (c) => (
                    <div className="min-w-32">
                      <span className="font-medium" dir="auto">
                        {c.name}
                      </span>
                      {c.fingerprint && <span className="ltr block font-mono text-xs break-all text-muted-foreground">{c.fingerprint}</span>}
                    </div>
                  ),
                },
                { key: "kind", label: t("Kind"), sort: (c) => c.kind, cell: (c) => (c.kind === "key" ? t("SSH private key") : t("Password")) },
                { key: "by", label: t("Used by"), cell: (c) => <span dir="auto">{c.used_by.map((u) => u.name).join(", ") || t("Nothing")}</span> },
                { key: "shared", label: t("Offered for others"), className: "max-md:hidden", sort: (c) => Number(c.shared), cell: (c) => (c.shared ? t("Yes") : t("No")) },
                { key: "at", label: t("Changed"), className: "max-md:hidden", sort: (c) => c.updated_at, cell: (c) => <Time at={c.updated_at} /> },
                { key: "do", label: t("Actions"), quiet: true, cell: (c) => <RowButtons name={c.name} locked={c.used_by.length > 0} onEdit={() => setOpen(c)} onRemove={() => void remove(`/native/credentials/${c.id}`, c.name, t("The stored secret is deleted for good."))} /> },
              ]}
            />
          ) : (
            <Empty icon={KeyRound} title={t("Nothing is stored yet")}>
              <p>{t("You can also enter a password or key while adding a server.")}</p>
            </Empty>
          )
        }
      </Loaded>
      {open && <CredentialDialog credential={open === "new" ? undefined : open} onClose={() => setOpen(null)} />}
    </Card>
  );
}

function GroupDialog({ manager, group, onClose }: { manager: Manager; group?: Group; onClose: () => void }) {
  const { t } = useI18n();
  const { run, busy } = useAction();
  const [name, setName] = useState(group?.name ?? "");
  const [rule, setRule] = useState<Rule>({ ...noRule, ...group?.rule });
  const save = async () => {
    const b = { manager, name, rule };
    if (await run(() => (group ? api("PUT", `/native/groups/${group.id}`, b) : api("POST", "/native/groups", b)), t("Group saved"))) onClose();
  };
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <SheetContent
        title={group ? t("Change {name}", { name: group.name }) : t("New group")}
        description={t("Members without a permission profile of their own use the group's.")}
        footer={
          <Button busy={busy} disabled={!name.trim()} onClick={save}>
            {t("Save")}
          </Button>
        }
      >
        <div className="space-y-5">
          <Field label={t("Name")} required>
            {(id) => <Input id={id} value={name} maxLength={80} onChange={(e) => setName(e.target.value)} />}
          </Field>
          <RuleEditor manager={manager} kind="group" value={rule} onChange={setRule} />
        </div>
      </SheetContent>
    </Dialog>
  );
}

function Groups({ manager }: { manager: Manager }) {
  const { t } = useI18n();
  const q = useApi<Group[]>(`/native/groups?manager=${manager}`);
  const [open, setOpen] = useState<Group | "new" | null>(null);
  const remove = useRemove();
  return (
    <Card>
      <CardHeader title={t("Groups")} hint={t("Put machines together and give them the same permissions.")} className="pb-3">
        <Button size="sm" onClick={() => setOpen("new")}>
          <Plus /> {t("New group")}
        </Button>
      </CardHeader>
      <Loaded query={q}>
        {(all) =>
          all.length ? (
            <DataTable
              rows={all}
              id={(g) => g.id}
              first={["name", 1]}
              columns={[
                { key: "name", label: t("Name"), sort: (g) => g.name, cell: (g) => <span className="font-medium" dir="auto">{g.name}</span> },
                { key: "n", label: t("Members"), sort: (g) => g.servers, cell: (g) => g.servers },
                { key: "rule", label: t("Permissions"), cell: (g) => <ProfileBadge profile={g.rule.profile ?? "monitoring"} /> },
                { key: "do", label: t("Actions"), quiet: true, cell: (g) => <RowButtons name={g.name} onEdit={() => setOpen(g)} onRemove={() => void remove(`/native/groups/${g.id}`, g.name, t("Its members stay and fall back to the Monitoring profile, unless they have their own."))} /> },
              ]}
            />
          ) : (
            <Empty icon={UsersRound} title={t("No groups yet")} />
          )
        }
      </Loaded>
      {open && <GroupDialog manager={manager} group={open === "new" ? undefined : open} onClose={() => setOpen(null)} />}
    </Card>
  );
}

function PresetDialog({ manager, preset, onClose }: { manager: Manager; preset?: Preset; onClose: () => void }) {
  const { t } = useI18n();
  const { run, busy } = useAction();
  const [f, setF] = useState({ name: preset?.name ?? "", description: preset?.description ?? "", command: preset?.command ?? "", approval: preset?.approval ?? false });
  const set = (p: Partial<typeof f>) => setF({ ...f, ...p });
  const save = async () => {
    const b = { manager, ...f };
    if (await run(() => (preset ? api("PUT", `/native/presets/${preset.id}`, b) : api("POST", "/native/presets", b)), t("Command saved"))) onClose();
  };
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent
        className="max-w-2xl"
        title={preset ? t("Change {name}", { name: preset.name }) : t("New prepared command")}
        description={t("Apps with the Operator profile can run it, although they cannot run commands of their own.")}
        footer={
          <Button busy={busy} disabled={!f.name.trim() || !f.command.trim()} onClick={save}>
            {t("Save")}
          </Button>
        }
      >
        <div className="space-y-4">
          <Field label={t("Name")} required>
            {(id) => <Input id={id} value={f.name} maxLength={80} onChange={(e) => set({ name: e.target.value })} />}
          </Field>
          <Field label={t("Description")} hint={t("Tells the AI app when to use it.")}>
            {(id) => <Input id={id} value={f.description} maxLength={500} onChange={(e) => set({ description: e.target.value })} />}
          </Field>
          <Field label={manager === "ssh" ? t("Command") : t("PowerShell code")} hint={t("A word in braces, such as {example}, is a value the app fills in. It is passed as data and can never become part of the command.", { example: "{service}" })} required>
            {(id) => <Textarea id={id} rows={6} value={f.command} spellCheck={false} className="ltr font-mono text-[13px]" placeholder={manager === "ssh" ? "journalctl -u {service} -n 50 --no-pager" : "Get-Service -Name {service} | Format-List"} onChange={(e) => set({ command: e.target.value })} />}
          </Field>
          <Row label={t("Ask me every time")} hint={t("The app then waits for an approval.")}>
            {(id) => <Switch id={id} checked={f.approval} onCheckedChange={(approval) => set({ approval })} />}
          </Row>
        </div>
      </DialogContent>
    </Dialog>
  );
}

function Presets({ manager }: { manager: Manager }) {
  const { t } = useI18n();
  const q = useApi<Preset[]>(`/native/presets?manager=${manager}`);
  const [open, setOpen] = useState<Preset | "new" | null>(null);
  const [text, setText] = useState("");
  const remove = useRemove();
  const find = text.trim().toLowerCase();
  return (
    <Card>
      <CardHeader title={t("Prepared commands")} hint={t("Commands you wrote yourself, which apps may run by name.")} className="pb-3">
        {(q.data?.length ?? 0) > 5 && <SearchInput value={text} onChange={setText} placeholder={t("Search")} />}
        <Button size="sm" onClick={() => setOpen("new")}>
          <Plus /> {t("New prepared command")}
        </Button>
      </CardHeader>
      <Loaded query={q}>
        {(all) =>
          all.length ? (
            <ul className="divide-y border-t">
              {all
                .filter((p) => !find || `${p.name} ${p.description} ${p.command}`.toLowerCase().includes(find))
                .map((p) => (
                  <li key={p.id} className="space-y-2 px-4 py-3">
                    <div className="flex items-start gap-3">
                      <div className="min-w-0 flex-1">
                        <p className="flex flex-wrap items-center gap-2 text-sm font-medium" dir="auto">
                          {p.name} {p.approval && <Badge tone="warning">{t("Asks first")}</Badge>}
                        </p>
                        <p className="text-[13px] text-muted-foreground" dir="auto">
                          {p.description}
                        </p>
                      </div>
                      <RowButtons name={p.name} onEdit={() => setOpen(p)} onRemove={() => void remove(`/native/presets/${p.id}`, p.name, t("Apps can no longer run it."))} />
                    </div>
                    <CodeBlock code={p.command} />
                  </li>
                ))}
            </ul>
          ) : (
            <Empty icon={Terminal} title={t("No prepared commands yet")} />
          )
        }
      </Loaded>
      {open && <PresetDialog manager={manager} preset={open === "new" ? undefined : open} onClose={() => setOpen(null)} />}
    </Card>
  );
}

export function NativeSettings({ manager, section, onSection }: { manager: Manager; section: string; onSection: (s: string) => void }) {
  const { t } = useI18n();
  const all: [string, string, ReactNode][] = [
    ["limits", t("Connections and limits"), <Limits />],
    ["tools", t("Tools for AI apps"), <ToolSettings manager={manager} />],
    ["clients", t("Apps and keys"), <Clients manager={manager} />],
    ["credentials", t("Credentials"), <Credentials />],
    ["groups", t("Groups"), <Groups manager={manager} />],
    ["presets", t("Prepared commands"), <Presets manager={manager} />],
  ];
  const now = all.find((x) => x[0] === section) ?? all[0]!;
  return (
    <div className="space-y-4">
      <div className="flex flex-wrap gap-1.5">
        {all.map(([key, label]) => (
          <Button key={key} size="sm" variant={now[0] === key ? "secondary" : "ghost"} aria-pressed={now[0] === key} onClick={() => onSection(key)}>
            {label}
          </Button>
        ))}
      </div>
      {now[2]}
    </div>
  );
}
