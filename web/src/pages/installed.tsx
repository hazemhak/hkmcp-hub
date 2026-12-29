import { Blocks } from "lucide-react";
import { Link } from "react-router";
import { Empty, Loaded, PageHeader, StateBadge, Time } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Table, Td, Th } from "@/components/ui/table";
import { type Server, useApi } from "@/lib/api";
import { useI18n } from "@/lib/i18n";

export function Installed() {
  const { t } = useI18n();
  const q = useApi<Server[]>("/servers");
  const updates = new Map((useApi<any[]>("/updates").data ?? []).map((u) => [u.server_id, u.latest]));
  return (
    <>
      <PageHeader title={t("Installed MCPs")} hint={t("Servers that came from the marketplace, with their pinned versions.")} />
      <Loaded query={q}>
        {(every) => {
          // The SSH and Windows managers have pages of their own.
          const all = every.filter((s) => s.kind !== "native");
          const list = all.filter((s) => s.registry_id && s.registry_id !== "library");
          return (
            <Card>
              {list.length === 0 ? (
                <Empty icon={Blocks} title={t("Nothing installed from the marketplace yet")}>
                  <Button asChild>
                    <Link to="/marketplace">{t("Open the marketplace")}</Link>
                  </Button>
                </Empty>
              ) : (
                <Table>
                  <thead>
                    <tr>
                      <Th>{t("Server")}</Th>
                      <Th>{t("State")}</Th>
                      <Th>{t("Installed version")}</Th>
                      <Th className="max-md:hidden">{t("Approved by")}</Th>
                      <Th className="max-md:hidden">{t("Installed")}</Th>
                    </tr>
                  </thead>
                  <tbody>
                    {list.map((s) => (
                      <tr key={s.id} className="hover:bg-muted/40">
                        <Td className="max-w-80">
                          <Link to={`/servers/${s.id}`} className="font-medium underline-offset-4 hover:underline">
                            {s.name}
                          </Link>
                          <p className="ltr truncate text-[13px] text-muted-foreground rtl:text-right">{s.registry_name}</p>
                        </Td>
                        <Td>
                          <StateBadge state={s.status?.state ?? "disabled"} />
                        </Td>
                        <Td>
                          <span className="ltr">{s.installed_version ?? "–"}</span>{" "}
                          {updates.has(s.id) && (
                            <Link to="/updates">
                              <Badge tone="warning">{t("{v} available", { v: updates.get(s.id) })}</Badge>
                            </Link>
                          )}
                        </Td>
                        <Td className="max-md:hidden">{s.approved_by}</Td>
                        <Td className="max-md:hidden">
                          <Time at={s.created_at} />
                        </Td>
                      </tr>
                    ))}
                  </tbody>
                </Table>
              )}
            </Card>
          );
        }}
      </Loaded>
    </>
  );
}
