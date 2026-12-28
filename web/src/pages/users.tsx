import { Ellipsis, KeyRound, Plus, ShieldOff, Trash2, UserX } from "lucide-react";
import { type FormEvent, useState } from "react";
import { Field, Loaded, Notice, PageHeader, PasswordInput, SearchInput, Time, useConfirm } from "@/components/common";
import { roleNames } from "@/components/layout";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardHeader } from "@/components/ui/card";
import { Checkbox, Select } from "@/components/ui/controls";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Menu, MenuContent, MenuItem, MenuSeparator, MenuTrigger } from "@/components/ui/menu";
import { Table, Td, Th } from "@/components/ui/table";
import { api, type Group, type Role, type ToolRow, type UserRow, useAction, useApi } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useSession } from "@/lib/session";

function useRoles() {
  const { t } = useI18n();
  return (["viewer", "operator", "admin"] as Role[]).map((r) => ({ value: r, label: t(roleNames[r]) }));
}

function NewUser({ onClose }: { onClose: () => void }) {
  const { t } = useI18n();
  const roles = useRoles();
  const { run, busy } = useAction();
  const [f, setF] = useState({ username: "", password: "", role: "viewer" });
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (await run(() => api("POST", "/users", f), t("User created"))) onClose();
  };
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent title={t("Create a user")}>
        <form onSubmit={submit} className="space-y-4">
          <Field label={t("User name")}>{(id) => <Input id={id} required autoFocus autoComplete="off" value={f.username} className="ltr" onChange={(e) => setF({ ...f, username: e.target.value })} />}</Field>
          <Field label={t("First password")} hint={t("Ask them to change it under Your account.")}>
            {(id) => <PasswordInput id={id} required minLength={10} autoComplete="new-password" value={f.password} onChange={(e) => setF({ ...f, password: e.target.value })} />}
          </Field>
          <Field label={t("Role")}>{(id) => <Select id={id} value={f.role} onChange={(role) => setF({ ...f, role })} options={roles} />}</Field>
          <Button type="submit" className="w-full" busy={busy}>
            {t("Create user")}
          </Button>
        </form>
      </DialogContent>
    </Dialog>
  );
}

function SetPassword({ user, onClose }: { user: UserRow; onClose: () => void }) {
  const { t } = useI18n();
  const { run, busy } = useAction();
  const [password, setPassword] = useState("");
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (await run(() => api("PATCH", `/users/${user.id}`, { password }), t("Password changed"))) onClose();
  };
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent title={t("New password for {name}", { name: user.username })}>
        <form onSubmit={submit} className="space-y-4">
          <Field label={t("New password")} hint={t("Their open sessions are signed out.")}>
            {(id) => <PasswordInput id={id} required minLength={10} autoFocus autoComplete="new-password" value={password} onChange={(e) => setPassword(e.target.value)} />}
          </Field>
          <Button type="submit" className="w-full" busy={busy}>
            {t("Change password")}
          </Button>
        </form>
      </DialogContent>
    </Dialog>
  );
}

function Denies({ user, onClose }: { user: UserRow; onClose: () => void }) {
  const { t } = useI18n();
  const { run, busy } = useAction();
  const tools = useApi<ToolRow[]>("/tools");
  const [text, setText] = useState("");
  const [denied, setDenied] = useState(new Set(user.denies.map((d) => `${d.server_id}/${d.tool}`)));
  const save = async () => {
    const denies = [...denied].map((k) => ({ server_id: k.slice(0, k.indexOf("/")), tool: k.slice(k.indexOf("/") + 1) }));
    if (await run(() => api("PUT", `/users/${user.id}/denies`, { denies }), t("Saved"))) onClose();
  };
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent
        className="max-w-2xl"
        title={t("Tools {name} may not use", { name: user.username })}
        description={t("Blocked on every endpoint, whatever the endpoint allows.")}
        footer={
          <Button onClick={save} busy={busy}>
            {t("Save")}
          </Button>
        }
      >
        <SearchInput value={text} onChange={setText} placeholder={t("Find a tool")} className="mb-3 sm:w-full" />
        <Loaded query={tools}>
          {(list) => (
            <ul className="space-y-1.5">
              {list
                .filter((x) => `${x.name} ${x.server}`.toLowerCase().includes(text.toLowerCase()))
                .slice(0, 300)
                .map((x) => {
                  const k = `${x.server_id}/${x.name}`;
                  return (
                    <li key={k}>
                      <label className="flex cursor-pointer items-center gap-2.5 text-sm">
                        <Checkbox
                          checked={denied.has(k)}
                          onCheckedChange={(v) => {
                            const n = new Set(denied);
                            if (v) n.add(k);
                            else n.delete(k);
                            setDenied(n);
                          }}
                        />
                        <span className="ltr min-w-0 truncate font-mono text-[13px]">{x.name}</span>
                        <span className="ms-auto shrink-0 text-[13px] text-muted-foreground">{x.server}</span>
                      </label>
                    </li>
                  );
                })}
              {!list.length && <li className="text-sm text-muted-foreground">{t("No tools yet. Add a server first.")}</li>}
            </ul>
          )}
        </Loaded>
      </DialogContent>
    </Dialog>
  );
}

export function Users() {
  const { t } = useI18n();
  const { can, user: me } = useSession();
  const roles = useRoles();
  const confirm = useConfirm();
  const q = useApi<UserRow[]>("/users");
  const groups = new Map((useApi<Group[]>("/groups").data ?? []).map((g) => [g.id, g.name]));
  const { run, busy } = useAction();
  const [creating, setCreating] = useState(false);
  const [password, setPassword] = useState<UserRow | null>(null);
  const [denies, setDenies] = useState<UserRow | null>(null);
  const admin = can("admin");
  const patch = (u: UserRow, body: object) => run(() => api("PATCH", `/users/${u.id}`, body), t("Saved"));
  return (
    <>
      <PageHeader title={t("Users and Permissions")}>
        {admin && (
          <Button onClick={() => setCreating(true)}>
            <Plus /> {t("Create a user")}
          </Button>
        )}
      </PageHeader>
      <div className="space-y-5">
        <Loaded query={q}>
          {(list) => (
            <Card>
              <Table>
                <thead>
                  <tr>
                    <Th>{t("User")}</Th>
                    <Th>{t("Role")}</Th>
                    <Th className="max-md:hidden">{t("Endpoint access")}</Th>
                    <Th className="max-lg:hidden">{t("Last sign-in")}</Th>
                    {admin && (
                      <Th>
                        <span className="sr-only">{t("Actions")}</span>
                      </Th>
                    )}
                  </tr>
                </thead>
                <tbody>
                  {list.map((u) => (
                    <tr key={u.id}>
                      <Td>
                        <p className="flex flex-wrap items-center gap-2 font-medium">
                          {u.username} {u.id === me.id && <Badge tone="accent">{t("You")}</Badge>}
                          {u.disabled && <Badge tone="warning">{t("Disabled")}</Badge>}
                          {u.totp_enabled && <Badge tone="good">{t("Two-factor")}</Badge>}
                        </p>
                      </Td>
                      <Td>
                        {admin ? <Select className="w-40" aria-label={t("Role of {name}", { name: u.username })} value={u.role} disabled={busy} onChange={(role) => patch(u, { role })} options={roles} /> : t(roleNames[u.role])}
                      </Td>
                      <Td className="text-[13px] text-muted-foreground max-md:hidden">
                        {u.role === "admin" ? t("Everything") : u.groups.length ? u.groups.map((g) => `${groups.get(g.id) ?? "?"}${g.read_only ? ` (${t("Read-only")})` : ""}`).join(", ") : t("Open endpoints")}
                        {u.denies.length > 0 && <p>{t("{n} tools blocked", { n: u.denies.length })}</p>}
                      </Td>
                      <Td className="max-lg:hidden">
                        <Time at={u.last_login_at} />
                      </Td>
                      {admin && (
                        <Td className="text-end">
                          <Menu>
                            <MenuTrigger asChild>
                              <Button variant="ghost" size="icon-sm" aria-label={t("More actions for {name}", { name: u.username })}>
                                <Ellipsis />
                              </Button>
                            </MenuTrigger>
                            <MenuContent>
                              <MenuItem onSelect={() => setDenies(u)}>
                                <ShieldOff /> {t("Block tools")}
                              </MenuItem>
                              <MenuItem onSelect={() => setPassword(u)}>
                                <KeyRound /> {t("Set a new password")}
                              </MenuItem>
                              {u.totp_enabled && <MenuItem onSelect={() => patch(u, { reset_totp: true })}><ShieldOff /> {t("Reset two-factor sign-in")}</MenuItem>}
                              {u.id !== me.id && (
                                <>
                                  <MenuItem onSelect={() => patch(u, { disabled: !u.disabled })}>
                                    <UserX /> {u.disabled ? t("Let them in again") : t("Disable")}
                                  </MenuItem>
                                  <MenuSeparator />
                                  <MenuItem
                                    danger
                                    onSelect={async () => {
                                      if (await confirm({ title: t("Delete {name}?", { name: u.username }), text: t("Their API keys and connected apps are deleted too."), action: t("Delete"), danger: true })) await run(() => api("DELETE", `/users/${u.id}`), t("User deleted"));
                                    }}
                                  >
                                    <Trash2 /> {t("Delete")}
                                  </MenuItem>
                                </>
                              )}
                            </MenuContent>
                          </Menu>
                        </Td>
                      )}
                    </tr>
                  ))}
                </tbody>
              </Table>
            </Card>
          )}
        </Loaded>
        <Card>
          <CardHeader title={t("What each role can do")} />
          <dl className="grid grid-cols-1 gap-4 p-4 text-sm md:grid-cols-3">
            {[
              [t(roleNames.viewer), t("Sees servers, tools and their own requests. Uses endpoints. Cannot change anything.")],
              [t(roleNames.operator), t("Also turns servers and tools on and off, restarts servers, uses the playground, creates own keys, and sees logs.")],
              [t(roleNames.admin), t("Everything: installs servers, confirms read-only tools, manages users, settings, backups and updates.")],
            ].map(([k, v]) => (
              <div key={k}>
                <dt className="font-medium">{k}</dt>
                <dd className="mt-1 text-muted-foreground">{v}</dd>
              </div>
            ))}
          </dl>
          <Notice className="m-4 mt-0">{t("Which user may use which endpoint is set on the endpoint itself.")}</Notice>
        </Card>
      </div>
      {creating && <NewUser onClose={() => setCreating(false)} />}
      {password && <SetPassword user={password} onClose={() => setPassword(null)} />}
      {denies && <Denies user={denies} onClose={() => setDenies(null)} />}
    </>
  );
}
