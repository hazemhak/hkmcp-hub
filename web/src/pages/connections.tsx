import { Cable, Unplug } from "lucide-react";
import { Link } from "react-router";
import { Empty, Loaded, PageHeader, Time, useConfirm } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardHeader } from "@/components/ui/card";
import { Table, Td, Th } from "@/components/ui/table";
import { api, useAction, useApi } from "@/lib/api";
import { number } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useSession } from "@/lib/session";

export function Connections() {
  const { t } = useI18n();
  const { can } = useSession();
  const confirm = useConfirm();
  const q = useApi<any>("/connections", { every: 5000 });
  const grants = useApi<any[]>("/grants");
  const { run, busy } = useAction();
  const limit = async (g: any) => {
    const wider = g.read_only;
    if (wider && !(await confirm({ title: t("Allow all tools for {name}?", { name: g.client }), text: t("It can then also use tools that change or delete things."), action: t("Allow all tools") }))) return;
    await run(() => api("PATCH", `/grants/${g.id}`, { read_only: !wider }), t("Changed. If the app still shows the old tools, open a new chat or connect it again."));
  };
  return (
    <>
      <PageHeader title={t("Connections")} hint={t("MCP clients that are using the hub now, and apps that signed in.")} />
      <div className="space-y-5">
        <Card>
          <CardHeader title={t("Open client sessions")} hint={t("Clients that send single requests without a session do not appear here.")} />
          <Loaded query={q}>
            {(d) =>
              d.sessions.length ? (
                <div className="pt-2">
                  <Table>
                    <thead>
                      <tr>
                        <Th>{t("Client")}</Th>
                        <Th>{t("User")}</Th>
                        <Th>{t("Endpoint")}</Th>
                        <Th className="max-md:hidden">{t("Address")}</Th>
                        <Th className="max-md:hidden">{t("Requests")}</Th>
                        <Th>{t("Last used")}</Th>
                        {can("operator") && (
                          <Th>
                            <span className="sr-only">{t("Actions")}</span>
                          </Th>
                        )}
                      </tr>
                    </thead>
                    <tbody>
                      {d.sessions.map((s: any) => (
                        <tr key={s.id}>
                          <Td>
                            <p className="font-medium">{s.client || t("Unknown client")}</p>
                            <p className="ltr text-[13px] text-muted-foreground rtl:text-right">
                              {s.client_version} · MCP {s.protocol}
                            </p>
                          </Td>
                          <Td>
                            {s.user}
                            <p className="text-[13px] text-muted-foreground">{s.credential}</p>
                          </Td>
                          <Td className="ltr font-mono text-[13px]">/{s.group}</Td>
                          <Td className="ltr max-md:hidden">{s.ip}</Td>
                          <Td className="tabular-nums max-md:hidden">{number(s.requests)}</Td>
                          <Td>
                            <Time at={s.last_seen} />
                          </Td>
                          {can("operator") && (
                            <Td className="text-end">
                              <Button size="sm" variant="outline" disabled={busy} onClick={() => run(() => api("DELETE", `/connections/${s.id}`), t("Connection closed"))}>
                                <Unplug /> {t("Close")}
                              </Button>
                            </Td>
                          )}
                        </tr>
                      ))}
                    </tbody>
                  </Table>
                </div>
              ) : (
                <Empty icon={Cable} title={t("No client is connected now")}>
                  <Button asChild variant="outline">
                    <Link to="/endpoints">{t("Connect a client")}</Link>
                  </Button>
                </Empty>
              )
            }
          </Loaded>
        </Card>
        <Card>
          <CardHeader title={t("Connected apps")} hint={t("Apps such as Claude or ChatGPT that signed in through this hub.")} />
          <Loaded query={grants}>
            {(list) =>
              list.length ? (
                <ul className="divide-y pt-2">
                  {list.map((g) => (
                    <li key={g.id} className="flex flex-wrap items-center gap-4 px-4 py-3 text-sm">
                      <div className="min-w-0 flex-1">
                        <p className="flex items-center gap-2 font-medium">
                          {g.client} {g.read_only && <Badge>{t("Read-only")}</Badge>}
                        </p>
                        <p className="text-[13px] text-muted-foreground">
                          {g.username} · <span className="ltr font-mono">/{g.group}</span> · {t("{n} tools", { n: g.tools ?? 0 })} · {t("last used")} <Time at={g.last_used_at} />
                        </p>
                        {g.tools === 0 && (
                          <p className="mt-1 text-[13px] text-warning">
                            {g.read_only ? t("It sees no tools, because none is confirmed as read-only.") : t("It sees no tools, because its endpoint has none for this user.")}
                          </p>
                        )}
                      </div>
                      {g.mine && (
                        <Button size="sm" variant={g.read_only && g.tools === 0 ? "default" : "outline"} disabled={busy} onClick={() => limit(g)}>
                          {g.read_only ? t("Allow all tools") : t("Limit to read-only")}
                        </Button>
                      )}
                      <Button
                        size="sm"
                        variant="outline"
                        disabled={busy}
                        onClick={async () => {
                          if (await confirm({ title: t("Disconnect {name}?", { name: g.client }), text: t("It stops working at once. It has to ask again to reconnect."), action: t("Disconnect"), danger: true }))
                            await run(() => api("DELETE", `/grants/${g.id}`), t("Disconnected"));
                        }}
                      >
                        {t("Disconnect")}
                      </Button>
                    </li>
                  ))}
                </ul>
              ) : (
                <p className="p-4 text-sm text-muted-foreground">{t("No app has signed in yet")}</p>
              )
            }
          </Loaded>
        </Card>
        {can("operator") && q.data && (
          <div className="grid grid-cols-1 gap-5 md:grid-cols-2">
            <Card>
              <CardHeader title={t("Connections to servers")} />
              <ul className="space-y-1.5 p-4 text-sm">
                {q.data.upstream.map((u: any) => (
                  <li key={u.server_id} className="flex justify-between gap-3">
                    <Link to={`/servers/${u.server_id}`} className="truncate underline-offset-4 hover:underline">
                      {u.server}
                    </Link>
                    <span className="tabular-nums">{u.connections}</span>
                  </li>
                ))}
                {!q.data.upstream.length && <li className="text-muted-foreground">{t("None open now")}</li>}
              </ul>
            </Card>
            <Card>
              <CardHeader title={t("The hub listens on")} />
              <ul className="space-y-1.5 p-4 text-sm">
                {q.data.listeners.map((l: any) => (
                  <li key={l.address} className="flex justify-between gap-3">
                    <span className="ltr font-mono text-[13px]">
                      {l.tls ? "https" : "http"}://{l.address}
                    </span>
                    <span className="text-muted-foreground">{t("{n} open", { n: l.connections })}</span>
                  </li>
                ))}
              </ul>
            </Card>
          </div>
        )}
      </div>
    </>
  );
}
