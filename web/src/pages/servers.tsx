import { Download, Ellipsis, FileUp, Plus, Power, RotateCw, ServerCog } from "lucide-react";
import { useEffect, useState } from "react";
import { Link, useNavigate, useSearchParams } from "react-router";
import { toast } from "sonner";
import { Empty, Field, Loaded, Notice, PageHeader, SearchInput, StateBadge } from "@/components/common";
import { ServerEditor } from "@/components/server-editor";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Select, Switch } from "@/components/ui/controls";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import { Textarea } from "@/components/ui/input";
import { Menu, MenuContent, MenuItem, MenuTrigger } from "@/components/ui/menu";
import { Table, Td, Th } from "@/components/ui/table";
import { api, type Server, useAction, useApi } from "@/lib/api";
import { ms, number } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { kindNames } from "@/lib/labels";
import { useSession } from "@/lib/session";
import { download } from "@/lib/utils";

function Import({ onClose }: { onClose: () => void }) {
  const { t } = useI18n();
  const { run, busy } = useAction();
  const [text, setText] = useState("");
  const [plan, setPlan] = useState<any[] | null>(null);
  const send = async (dry_run: boolean) => {
    const r = await run(() => api("POST", "/servers/import", { json: text, dry_run }));
    if (!r) return;
    if (dry_run) setPlan(r.servers);
    else {
      toast.success(t("{n} servers added", { n: r.servers.filter((s: any) => s.ok).length }));
      onClose();
    }
  };
  const good = plan?.filter((s) => s.ok).length ?? 0;
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent
        className="max-w-2xl"
        title={t("Import MCP JSON")}
        description={t("Works with files from Claude, Cursor, VS Code and other MCP clients.")}
        footer={
          plan ? (
            <>
              <Button variant="outline" onClick={() => setPlan(null)}>
                {t("Back")}
              </Button>
              <Button busy={busy} disabled={!good} onClick={() => send(false)}>
                {t("Approve and add {n} servers", { n: good })}
              </Button>
            </>
          ) : (
            <Button busy={busy} disabled={!text.trim()} onClick={() => send(true)}>
              {t("Review")}
            </Button>
          )
        }
      >
        {plan ? (
          <div className="space-y-3">
            <Notice tone="warning">{t("These programs will run on the server. Add only what you know.")}</Notice>
            <ul className="space-y-2">
              {plan.map((s) => (
                <li key={s.name} className="rounded-lg border p-3 text-sm">
                  <p className="flex items-center gap-2 font-medium">
                    {s.name} <Badge tone={s.ok ? "good" : "bad"}>{s.ok ? t(kindNames[s.kind]!) : t("Cannot be added")}</Badge>
                  </p>
                  <p className={s.ok ? "ltr mt-1 font-mono text-[13px] break-all text-muted-foreground" : "mt-1 text-destructive"}>{s.ok ? s.command : s.error}</p>
                </li>
              ))}
            </ul>
          </div>
        ) : (
          <div className="space-y-4">
            <input
              type="file"
              accept=".json,application/json"
              aria-label={t("Choose a file")}
              className="block w-full text-sm file:me-3 file:h-9 file:cursor-pointer file:rounded-lg file:border-0 file:bg-muted file:px-3 file:font-medium"
              onChange={async (e) => setText((await e.target.files?.[0]?.text()) ?? "")}
            />
            <Field label={t("Or paste the text")}>
              {(id) => <Textarea id={id} rows={10} value={text} onChange={(e) => setText(e.target.value)} placeholder={'{"mcpServers": {"memory": {"command": "npx", "args": ["-y", "…"]}}}'} className="ltr font-mono text-[13px]" />}
            </Field>
          </div>
        )}
      </DialogContent>
    </Dialog>
  );
}

export function useServerActions() {
  const { t } = useI18n();
  const { run, busy } = useAction();
  return {
    busy,
    run,
    enable: (s: Server, enabled: boolean) => run(() => api("POST", `/servers/${s.id}/enabled`, { enabled }), enabled ? t("{name} is on", { name: s.name }) : t("{name} is off", { name: s.name })),
    restart: (s: Server) => run(() => api("POST", `/servers/${s.id}/restart`), t("{name} was restarted", { name: s.name })),
    refresh: (s: Server) =>
      run(async () => {
        const r = await api("POST", `/servers/${s.id}/refresh`);
        toast.success(t("{name} offers {n} tools", { name: s.name, n: r.tools }));
      }),
  };
}

export function Servers() {
  const { t } = useI18n();
  const { can } = useSession();
  const [params, setParams] = useSearchParams();
  const go = useNavigate();
  const q = useApi<Server[]>("/servers");
  const [text, setText] = useState("");
  const [state, setState] = useState("");
  const [importing, setImporting] = useState(false);
  const act = useServerActions();
  const failed = params.get("oauth_error");
  useEffect(() => {
    if (failed) toast.error(t("The sign-in did not work: {why}", { why: failed }), { duration: 15000 });
  }, [failed, t]);

  const exportJson = async () => {
    const r = await act.run(() => api("GET", "/servers/export"));
    if (!r) return;
    download("mcp-servers.json", JSON.stringify(r.file, null, 2));
    if (r.skipped.length) toast.warning(t("REST servers only work inside the hub and were left out: {names}", { names: r.skipped.join(", ") }));
  };

  return (
    <>
      <PageHeader title={t("MCP Servers")} hint={t("Everything the hub connects to. Clients reach all of them through one address.")}>
        {can("admin") && (
          <>
            <Button variant="outline" onClick={() => setImporting(true)}>
              <FileUp /> {t("Import")}
            </Button>
            <Button variant="outline" onClick={exportJson}>
              <Download /> {t("Export")}
            </Button>
            <Button onClick={() => setParams({ new: "1" })}>
              <Plus /> {t("Add a server")}
            </Button>
          </>
        )}
      </PageHeader>
      <Loaded query={q}>
        {(every) => {
          // The SSH and Windows managers have pages of their own.
          const all = every.filter((s) => s.kind !== "native");
          const list = all.filter((s) => `${s.name} ${s.slug} ${s.description}`.toLowerCase().includes(text.toLowerCase()) && (!state || (s.status?.state ?? "disabled") === state));
          return (
            <>
              {all.length > 0 && (
                <div className="mb-3 flex flex-wrap gap-2">
                  <SearchInput value={text} onChange={setText} placeholder={t("Find a server")} />
                  <Select
                    className="w-44"
                    aria-label={t("State")}
                    value={state}
                    onChange={setState}
                    options={[
                      { value: "", label: t("Any state") },
                      { value: "online", label: t("Online") },
                      { value: "sleeping", label: t("Sleeping") },
                      { value: "error", label: t("Error") },
                      { value: "auth_required", label: t("Sign-in needed") },
                      { value: "disabled", label: t("Off") },
                    ]}
                  />
                </div>
              )}
              <Card>
                {list.length === 0 ? (
                  <Empty icon={ServerCog} title={all.length ? t("No server matches") : t("No servers yet")}>
                    {!all.length && can("admin") && (
                      <Button asChild variant="outline">
                        <Link to="/marketplace">{t("Open the marketplace")}</Link>
                      </Button>
                    )}
                  </Empty>
                ) : (
                  <Table>
                    <thead>
                      <tr>
                        <Th>{t("Server")}</Th>
                        <Th>{t("State")}</Th>
                        <Th className="max-md:hidden">{t("Type")}</Th>
                        <Th className="max-md:hidden">{t("Tools")}</Th>
                        <Th className="max-lg:hidden">{t("Ping")}</Th>
                        <Th>
                          <span className="sr-only">{t("Actions")}</span>
                        </Th>
                      </tr>
                    </thead>
                    <tbody>
                      {list.map((s) => (
                        <tr key={s.id} className="hover:bg-muted/40">
                          <Td className="max-w-80">
                            <Link to={`/servers/${s.id}`} className="font-medium underline-offset-4 hover:underline">
                              {s.name}
                            </Link>
                            <p className={s.status?.error ? "line-clamp-2 text-[13px] text-destructive" : "truncate text-[13px] text-muted-foreground"}>{s.status?.error ?? s.description}</p>
                          </Td>
                          <Td>
                            <StateBadge state={s.status?.state ?? "disabled"} />
                          </Td>
                          <Td className="whitespace-nowrap text-muted-foreground max-md:hidden">{t(kindNames[s.kind]!)}</Td>
                          <Td className="tabular-nums max-md:hidden">
                            {number(s.tools_enabled)}
                            {s.tools !== s.tools_enabled && <span className="text-muted-foreground"> / {number(s.tools)}</span>}
                          </Td>
                          <Td className="tabular-nums max-lg:hidden">{ms(s.status?.ping_ms)}</Td>
                          <Td className="text-end">
                            {can("operator") && (
                              <div className="flex items-center justify-end gap-2">
                                <Switch checked={s.enabled} disabled={act.busy} aria-label={t("{name}: on or off", { name: s.name })} onCheckedChange={(v) => act.enable(s, v)} />
                                <Menu>
                                  <MenuTrigger asChild>
                                    <Button variant="ghost" size="icon-sm" aria-label={t("More actions for {name}", { name: s.name })}>
                                      <Ellipsis />
                                    </Button>
                                  </MenuTrigger>
                                  <MenuContent>
                                    <MenuItem disabled={!s.enabled} onSelect={() => act.restart(s)}>
                                      <Power /> {t("Restart")}
                                    </MenuItem>
                                    <MenuItem disabled={!s.enabled} onSelect={() => act.refresh(s)}>
                                      <RotateCw /> {t("Read tools again")}
                                    </MenuItem>
                                  </MenuContent>
                                </Menu>
                              </div>
                            )}
                          </Td>
                        </tr>
                      ))}
                    </tbody>
                  </Table>
                )}
              </Card>
            </>
          );
        }}
      </Loaded>
      {params.get("new") && can("admin") && <ServerEditor onClose={() => setParams({})} onSaved={(id) => go(`/servers/${id}`)} />}
      {importing && <Import onClose={() => setImporting(false)} />}
    </>
  );
}
