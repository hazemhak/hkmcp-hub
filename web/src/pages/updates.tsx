import { CircleCheckBig, RotateCw } from "lucide-react";
import { useState } from "react";
import { Link } from "react-router";
import { toast } from "sonner";
import { Empty, Loaded, Notice, PageHeader } from "@/components/common";
import { Review } from "@/components/review";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import { api, type Preview, type Registries, useAction, useApi } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useSession } from "@/lib/session";

type Update = { server_id: string; server: string; registry: string; name: string; installed: string; latest: string };

export function Updates() {
  const { t } = useI18n();
  const { can } = useSession();
  const q = useApi<Update[]>("/updates");
  const sources = useApi<Registries>("/registries").data;
  const { run, busy } = useAction();
  const [review, setReview] = useState<{ update: Update; preview: Preview; current_command: string | null; latest: string } | null>(null);
  const [checking, setChecking] = useState<string | null>(null);
  const open = async (u: Update) => {
    setChecking(u.server_id);
    const r = await run(() => api("POST", `/updates/${u.server_id}/preview`));
    setChecking(null);
    if (r) setReview({ update: u, ...r });
  };
  const apply = async () => {
    const r = await run(() => api("POST", `/updates/${review!.update.server_id}/apply`, { approval: review!.preview.approval }));
    if (r) {
      toast.success(t("Updated to {v}. It offers {n} tools.", { v: r.version, n: r.tools }));
      setReview(null);
    }
  };
  const refresh = () =>
    run(async () => {
      for (const r of sources?.items.filter((x) => x.enabled && x.kind !== "pypi") ?? []) await api("POST", `/registries/${r.id}/sync`, {});
    }, t("Checking the catalogs"));
  return (
    <>
      <PageHeader title={t("Available Updates")} hint={t("Newer versions of what you installed. If a new version does not start, the hub goes back to the old one.")}>
        {can("operator") && (
          <Button variant="outline" onClick={refresh} disabled={busy}>
            <RotateCw /> {t("Check now")}
          </Button>
        )}
      </PageHeader>
      <Loaded query={q}>
        {(list) => (
          <Card>
            {list.length === 0 ? (
              <Empty icon={CircleCheckBig} title={t("Everything is up to date")} />
            ) : (
              <ul className="divide-y">
                {list.map((u) => (
                  <li key={u.server_id} className="flex flex-wrap items-center gap-4 p-4">
                    <div className="min-w-0 flex-1 text-sm">
                      <Link to={`/servers/${u.server_id}`} className="font-medium underline-offset-4 hover:underline">
                        {u.server}
                      </Link>
                      <p className="ltr truncate text-[13px] text-muted-foreground rtl:text-right">{u.name}</p>
                    </div>
                    <span className="ltr flex items-center gap-2 text-sm">
                      <Badge>{u.installed}</Badge> → <Badge tone="accent">{u.latest}</Badge>
                    </span>
                    {can("admin") && (
                      <Button size="sm" disabled={busy} busy={checking === u.server_id} onClick={() => open(u)}>
                        {t("Review update")}
                      </Button>
                    )}
                  </li>
                ))}
              </ul>
            )}
          </Card>
        )}
      </Loaded>
      {review && (
        <Dialog open onOpenChange={(o) => !o && !busy && setReview(null)}>
          <DialogContent
            className="max-w-2xl"
            title={t("Update {name} to {v}", { name: review.update.server, v: review.latest })}
            footer={
              <>
                <Button variant="outline" disabled={busy} onClick={() => setReview(null)}>
                  {t("Cancel")}
                </Button>
                <Button busy={busy} disabled={review.preview.problems.length > 0} onClick={apply}>
                  {t("Approve and update")}
                </Button>
              </>
            }
          >
            <div className="space-y-4">
              <Notice>{t("The version, settings and credentials you have now are kept, so you can go back.")}</Notice>
              <Review preview={review.preview} before={review.current_command} />
            </div>
          </DialogContent>
        </Dialog>
      )}
    </>
  );
}
