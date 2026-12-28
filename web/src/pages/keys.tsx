import { KeyRound, Plus } from "lucide-react";
import { useState } from "react";
import { CodeBlock, Empty, Loaded, Notice, PageHeader, Time, useConfirm } from "@/components/common";
import { NewKey } from "@/components/new-key";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import { Table, Td, Th } from "@/components/ui/table";
import { api, type Group, useAction, useApi } from "@/lib/api";
import { date } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useSession } from "@/lib/session";

type Key = { id: string; name: string; prefix: string; username: string; read_only: boolean; groups: string[] | null; rate_limit_per_min: number; expires_at: number | null; revoked_at: number | null; last_used_at: number | null; created_at: number };

export function Keys() {
  const { t } = useI18n();
  const { can } = useSession();
  const confirm = useConfirm();
  const q = useApi<Key[]>("/keys");
  const groups = new Map((useApi<Group[]>("/groups").data ?? []).map((g) => [g.id, g.name]));
  const { run, busy } = useAction();
  const [creating, setCreating] = useState(false);
  const [token, setToken] = useState("");
  const revoke = async (k: Key) => {
    if (await confirm({ title: t("Revoke “{name}”?", { name: k.name }), text: t("Clients that use it stop working at once. This cannot be undone."), action: t("Revoke"), danger: true })) await run(() => api("DELETE", `/keys/${k.id}`), t("Key revoked"));
  };
  return (
    <>
      <PageHeader title={t("API Keys")} hint={t("Clients send a key as a bearer token. The hub stores only a fingerprint, so a lost key cannot be shown again.")}>
        {can("operator") && (
          <Button onClick={() => setCreating(true)}>
            <Plus /> {t("Create a key")}
          </Button>
        )}
      </PageHeader>
      <Loaded query={q}>
        {(list) => (
          <Card>
            {list.length === 0 ? (
              <Empty icon={KeyRound} title={t("No keys yet")} />
            ) : (
              <Table>
                <thead>
                  <tr>
                    <Th>{t("Key")}</Th>
                    <Th>{t("User")}</Th>
                    <Th className="max-md:hidden">{t("Endpoints")}</Th>
                    <Th className="max-lg:hidden">{t("Last used")}</Th>
                    <Th>{t("State")}</Th>
                    <Th>
                      <span className="sr-only">{t("Actions")}</span>
                    </Th>
                  </tr>
                </thead>
                <tbody>
                  {list.map((k) => {
                    const expired = k.expires_at != null && k.expires_at < q.dataUpdatedAt;
                    const dead = expired || !!k.revoked_at;
                    return (
                      <tr key={k.id} className={dead ? "text-muted-foreground" : undefined}>
                        <Td>
                          <p className="font-medium">{k.name}</p>
                          <p className="ltr font-mono text-[13px] text-muted-foreground rtl:text-right">{k.prefix}…</p>
                        </Td>
                        <Td>{k.username}</Td>
                        <Td className="max-w-64 max-md:hidden">
                          {k.groups?.length ? k.groups.map((g) => groups.get(g) ?? t("deleted endpoint")).join(", ") : t("All of the user's")}
                          {k.rate_limit_per_min > 0 && <p className="text-[13px] text-muted-foreground">{t("{n} requests per minute", { n: k.rate_limit_per_min })}</p>}
                        </Td>
                        <Td className="max-lg:hidden">
                          <Time at={k.last_used_at} />
                        </Td>
                        <Td>
                          <div className="flex flex-wrap gap-1.5">
                            <Badge tone={dead ? "neutral" : "good"}>{k.revoked_at ? t("Revoked") : expired ? t("Expired") : t("Active")}</Badge>
                            {k.read_only && <Badge>{t("Read-only")}</Badge>}
                          </div>
                          {!dead && <p className="mt-0.5 text-[13px] text-muted-foreground">{k.expires_at ? t("until {date}", { date: date(k.expires_at) }) : t("does not expire")}</p>}
                        </Td>
                        <Td className="text-end">
                          {!dead && (
                            <Button size="sm" variant="outline" disabled={busy} onClick={() => revoke(k)}>
                              {t("Revoke")}
                            </Button>
                          )}
                        </Td>
                      </tr>
                    );
                  })}
                </tbody>
              </Table>
            )}
          </Card>
        )}
      </Loaded>
      {creating && (
        <NewKey
          onClose={() => setCreating(false)}
          onCreated={(k) => {
            setCreating(false);
            setToken(k);
          }}
        />
      )}
      {token && (
        <Dialog open onOpenChange={(o) => !o && setToken("")}>
          <DialogContent title={t("Your new key")} footer={<Button onClick={() => setToken("")}>{t("I saved it")}</Button>}>
            <div className="space-y-4">
              <Notice tone="warning">{t("Copy it now. It is not shown again.")}</Notice>
              <CodeBlock code={token} />
            </div>
          </DialogContent>
        </Dialog>
      )}
    </>
  );
}
