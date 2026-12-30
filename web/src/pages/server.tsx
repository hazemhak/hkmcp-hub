import { History, LogIn, LogOut, Pencil, Power, RotateCw, Trash2 } from "lucide-react";
import { useEffect, useState } from "react";
import { Link, Navigate, useNavigate, useParams, useSearchParams } from "react-router";
import { toast } from "sonner";
import { CodeBlock, Empty, Loaded, Notice, PageHeader, StateBadge, Time, WithLinks, useConfirm } from "@/components/common";
import { useLogin } from "@/components/login-dialog";
import { ServerEditor } from "@/components/server-editor";
import { ToolSwitches } from "@/components/tool-switches";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardHeader } from "@/components/ui/card";
import { Switch, Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/controls";
import { api, type Server, useApi } from "@/lib/api";
import { ms } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { kindNames } from "@/lib/labels";
import { useSession } from "@/lib/session";
import { useServerActions } from "./servers";

function Facts({ items }: { items: [string, React.ReactNode][] }) {
  return (
    <dl className="grid grid-cols-1 gap-x-6 gap-y-3 p-4 text-sm sm:grid-cols-2">
      {items
        .filter(([, v]) => v != null && v !== "")
        .map(([k, v]) => (
          <div key={k} className="min-w-0">
            <dt className="text-[13px] text-muted-foreground">{k}</dt>
            <dd className="mt-0.5 break-words">{v}</dd>
          </div>
        ))}
    </dl>
  );
}

export function ServerPage() {
  const { t } = useI18n();
  const { id = "" } = useParams();
  const { can } = useSession();
  const go = useNavigate();
  const confirm = useConfirm();
  const [params, setParams] = useSearchParams();
  const q = useApi<Server>(`/servers/${id}`);
  const act = useServerActions();
  const [editing, setEditing] = useState(false);
  const signedIn = params.get("signed_in");
  useEffect(() => {
    if (!signedIn) return;
    toast.success(t("Signed in"));
    setParams({}, { replace: true });
  }, [signedIn, setParams, t]);

  const login = useLogin();
  return (
    <Loaded query={q}>
      {(s) => {
        if (s.kind === "native") return <Navigate to={s.id === "native-ssh" ? "/ssh" : s.id === "native-computer" ? "/computers" : "/windows"} replace />;
        const st = s.status;
        const remove = async () => {
          if (!(await confirm({ title: t("Remove {name}?", { name: s.name }), text: t("Its tools disappear from every endpoint, and its saved credentials are deleted."), action: t("Remove"), danger: true }))) return;
          if (await act.run(() => api("DELETE", `/servers/${id}`), t("{name} was removed", { name: s.name }))) void go("/servers");
        };
        const rollback = async () => {
          if (!(await confirm({ title: t("Go back to the earlier setup of {name}?", { name: s.name }), text: t("The current version and configuration are kept, so you can switch back again."), action: t("Go back") }))) return;
          await act.run(() => api("POST", `/servers/${id}/rollback`), t("The earlier setup is back"));
        };
        return (
          <>
            {login.dialog}
            <PageHeader
              title={
                <span className="flex flex-wrap items-center gap-3">
                  {s.name} <StateBadge state={st?.state ?? "disabled"} />
                </span>
              }
              hint={s.description}
            >
              {can("operator") && (
                <>
                  <Switch checked={s.enabled} disabled={act.busy} aria-label={t("{name}: on or off", { name: s.name })} onCheckedChange={(v) => act.enable(s, v)} className="me-1" />
                  <Button variant="outline" disabled={!s.enabled || act.busy} onClick={() => act.restart(s)}>
                    <Power /> {t("Restart")}
                  </Button>
                  <Button variant="outline" disabled={!s.enabled || act.busy} onClick={() => act.refresh(s)}>
                    <RotateCw /> {t("Read tools again")}
                  </Button>
                </>
              )}
              {can("admin") && (
                <>
                  <Button variant="outline" onClick={() => setEditing(true)}>
                    <Pencil /> {t("Change")}
                  </Button>
                  <Button variant="ghost" size="icon" aria-label={t("Remove")} onClick={remove}>
                    <Trash2 className="text-destructive" />
                  </Button>
                </>
              )}
            </PageHeader>
            {st?.error && (
              <Notice tone="bad" className="mb-4">
                <p><WithLinks text={st.error} /></p>
              </Notice>
            )}
            {can("admin") && s.config?.oauth && (
              <Notice tone={s.signed_in ? "info" : "warning"} className="mb-4">
                <div className="flex flex-wrap items-center justify-between gap-3">
                  <span>{s.signed_in ? t("The hub is signed in to this server.") : t("This server needs you to sign in before it can be used.")}</span>
                  <span className="flex gap-2">
                    <Button size="sm" variant={s.signed_in ? "outline" : "default"} onClick={() => login.again(id, false)} disabled={login.busy}>
                      <LogIn className="rtl:-scale-x-100" /> {s.signed_in ? t("Sign in again") : t("Sign in")}
                    </Button>
                    {s.signed_in && (
                      <Button size="sm" variant="outline" disabled={act.busy} onClick={() => act.run(() => api("DELETE", `/servers/${id}/oauth`), t("The sign-in was removed"))}>
                        <LogOut className="rtl:-scale-x-100" /> {t("Sign out")}
                      </Button>
                    )}
                  </span>
                </div>
              </Notice>
            )}
            <Tabs defaultValue="tools">
              <TabsList>
                <TabsTrigger value="tools">{t("Tools")} ({s.tools})</TabsTrigger>
                <TabsTrigger value="prompts">{t("Prompts")} ({s.prompt_list?.length ?? 0})</TabsTrigger>
                <TabsTrigger value="resources">{t("Resources")} ({(s.resource_list?.length ?? 0) + (s.template_list?.length ?? 0)})</TabsTrigger>
                <TabsTrigger value="details">{t("Details")}</TabsTrigger>
              </TabsList>
              <TabsContent value="tools" className="pt-4">
                <ToolSwitches
                  tools={(s.tool_list ?? []).map((x) => ({
                    server_id: s.id, server: s.name, slug: s.slug, server_enabled: s.enabled, name: x.tool.name, title: x.tool.title ?? null, description: x.tool.description ?? null,
                    input_schema: x.tool.inputSchema, annotations: x.tool.annotations, enabled: x.enabled, read_only: x.read_only,
                  }))}
                  empty={s.enabled ? t("No tools known yet. Press “Read tools again” to ask the server.") : t("Turn the server on to read its tools.")}
                />
              </TabsContent>
              <TabsContent value="prompts" className="pt-4">
                <Card>
                  {s.prompt_list?.length ? (
                    <ul className="divide-y">
                      {s.prompt_list.map((p) => (
                        <li key={p.name} className="px-4 py-3 text-sm">
                          <p className="ltr font-mono text-[13px] font-medium rtl:text-right">{p.name}</p>
                          <p className="text-muted-foreground">{p.description}</p>
                        </li>
                      ))}
                    </ul>
                  ) : (
                    <Empty icon={History} title={t("This server has no prompts")} />
                  )}
                </Card>
              </TabsContent>
              <TabsContent value="resources" className="pt-4">
                <Card>
                  {s.resource_list?.length || s.template_list?.length ? (
                    <ul className="divide-y">
                      {[...(s.resource_list ?? []).map((r) => ({ ...r, at: r.uri })), ...(s.template_list ?? []).map((r) => ({ ...r, at: r.uriTemplate }))].map((r) => (
                        <li key={r.at} className="px-4 py-3 text-sm">
                          <p className="font-medium">{r.name}</p>
                          <p className="ltr font-mono text-[13px] break-all text-muted-foreground rtl:text-right">{r.at}</p>
                          <p className="text-muted-foreground">{r.description}</p>
                        </li>
                      ))}
                    </ul>
                  ) : (
                    <Empty icon={History} title={t("This server has no resources")} />
                  )}
                </Card>
              </TabsContent>
              <TabsContent value="details" className="space-y-5 pt-4">
                <Card>
                  <CardHeader title={t("Connection")} />
                  <Facts
                    items={[
                      [t("Type"), t(kindNames[s.kind]!)],
                      [t("Short name"), <span className="ltr font-mono text-[13px]">{s.slug}</span>],
                      [t("Reports itself as"), st?.server_name && `${st.server_name} ${st.server_version ?? ""}`],
                      [t("MCP version"), st?.protocol],
                      [t("Open connections"), String(s.connections)],
                      [t("Ping"), ms(st?.ping_ms)],
                      [t("Restarts after failures"), String(st?.restarts ?? 0)],
                      [t("Process ID"), st?.pid && String(st.pid)],
                      [t("In this state since"), st && <Time at={st.since} />],
                    ]}
                  />
                  {(s.command_line || s.config?.url) && (
                    <div className="px-4 pb-4">
                      <CodeBlock code={s.command_line ?? (Object.values(s.config?.services ?? {}).join("\n") || s.config!.url)} />
                    </div>
                  )}
                </Card>
                <Card>
                  <CardHeader title={t("Origin")}>
                    {can("admin") && s.can_rollback && (
                      <Button size="sm" variant="outline" onClick={rollback} disabled={act.busy}>
                        <History /> {t("Go back to the earlier setup")}
                      </Button>
                    )}
                  </CardHeader>
                  <Facts
                    items={[
                      [
                        t("Source"),
                        s.registry_name ? (
                          <Link className="text-primary underline-offset-4 hover:underline" to={s.registry_id === "library" ? "/library" : `/marketplace?registry=${encodeURIComponent(s.registry_id!)}&entry=${encodeURIComponent(s.registry_name)}`}>
                            <span className="ltr">{s.registry_name}</span>
                          </Link>
                        ) : (
                          t("Added by hand")
                        ),
                      ],
                      [t("Installed version"), s.installed_version && <Badge className="ltr">{s.installed_version}</Badge>],
                      [t("Approved by"), s.approved_by],
                      [t("Added"), <Time at={s.created_at} />],
                      [t("Changed"), <Time at={s.updated_at} />],
                    ]}
                  />
                </Card>
                {st?.instructions && (
                  <Card>
                    <CardHeader title={t("The server's instructions for assistants")} />
                    <p className="p-4 text-sm whitespace-pre-wrap">{st.instructions}</p>
                  </Card>
                )}
              </TabsContent>
            </Tabs>
            {editing && <ServerEditor server={s} onClose={() => setEditing(false)} />}
          </>
        );
      }}
    </Loaded>
  );
}
