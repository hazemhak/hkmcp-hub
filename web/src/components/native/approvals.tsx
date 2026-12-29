import { Check, Clock, ShieldCheck, X } from "lucide-react";
import { useState } from "react";
import { CodeBlock, Empty, Loaded, Time } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardHeader } from "@/components/ui/card";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import { api, useAction, useApi } from "@/lib/api";
import { dateTime, useNow } from "@/lib/format";
import { mark, useI18n } from "@/lib/i18n";
import type { Approval, Manager } from "@/lib/native";
import { useSession } from "@/lib/session";
import { DataTable } from "./data-table";
import { Facts, FromServer, RiskBadge } from "./shared";

const states: Record<string, { label: string; tone: "good" | "neutral" | "warning" | "bad" }> = {
  pending: { label: mark("Waiting"), tone: "warning" },
  approved: { label: mark("Approved"), tone: "good" },
  used: { label: mark("Approved and done"), tone: "good" },
  rejected: { label: mark("Rejected"), tone: "bad" },
  expired: { label: mark("Expired"), tone: "neutral" },
};
export function ApprovalState({ state }: { state: string }) {
  const { t } = useI18n();
  const s = states[state];
  return <Badge tone={s?.tone}>{s ? t(s.label) : state}</Badge>;
}

function Left({ until }: { until: number }) {
  const { t } = useI18n();
  const s = Math.max(0, Math.round((until - useNow()) / 1000));
  return (
    <span className="inline-flex items-center gap-1 text-[13px] text-muted-foreground tabular-nums">
      <Clock className="size-3.5" /> {s >= 60 ? t("{n} min left", { n: Math.floor(s / 60) }) : t("{n} s left", { n: s })}
    </span>
  );
}

function useDecide() {
  const { t } = useI18n();
  const { run, busy } = useAction();
  return { busy, decide: (a: Approval, approve: boolean) => run(() => api("POST", `/native/approvals/${a.id}/decide`, { approve }), approve ? t("Approved once") : t("Rejected")) };
}

function Decide({ a, onDone }: { a: Approval; onDone?: () => void }) {
  const { t } = useI18n();
  const { can } = useSession();
  const { decide, busy } = useDecide();
  if (a.state !== "pending") return null;
  if (!can("admin")) return <span className="text-[13px] text-muted-foreground">{t("An administrator decides")}</span>;
  return (
    <>
      <Button size="sm" variant="outline" disabled={busy} onClick={async () => void ((await decide(a, false)) && onDone?.())}>
        <X /> {t("Reject")}
      </Button>
      <Button size="sm" disabled={busy} onClick={async () => void ((await decide(a, true)) && onDone?.())}>
        <Check /> {t("Approve once")}
      </Button>
    </>
  );
}

/** Parameters as they will run. Long texts keep their line breaks. */
function Params({ value }: { value: Record<string, unknown> | null }) {
  const { t } = useI18n();
  const all = Object.entries(value ?? {});
  if (!all.length) return <p className="text-sm text-muted-foreground">{t("No parameters")}</p>;
  return (
    <div className="space-y-3">
      {all.map(([k, v]) => (
        <div key={k}>
          <p className="ltr mb-1 font-mono text-xs text-muted-foreground rtl:text-right">{k}</p>
          <CodeBlock code={typeof v === "string" ? v : JSON.stringify(v, null, 2)} />
        </div>
      ))}
    </div>
  );
}

export function ApprovalDialog({ id, onClose }: { id: string; onClose: () => void }) {
  const { t } = useI18n();
  const q = useApi<Approval>(`/native/approvals/${id}`);
  const a = q.data;
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="max-w-2xl" title={t("Request for approval")} description={a?.help && <span dir="auto">{a.help}</span>} footer={a?.state === "pending" && <Decide a={a} onDone={onClose} />}>
        <Loaded query={q}>
          {(a) => (
            <div className="space-y-5">
              <Facts
                items={[
                  [t("Server or computer"), a.target],
                  [t("Asked by"), `${a.client} (${a.user})`],
                  [t("Operation"), <span className="ltr font-mono text-[13px]">{a.op}</span>],
                  [t("Risk"), <RiskBadge risk={a.risk} />],
                  [t("Asked at"), dateTime(a.created_at)],
                  [t("Valid until"), dateTime(a.expires_at)],
                  [t("Status"), <ApprovalState state={a.state} />],
                  [t("Decided by"), a.decided_by && `${a.decided_by}, ${dateTime(a.decided_at!)}`],
                ]}
              />
              <div>
                <h3 className="mb-2 text-sm font-semibold">{t("Exactly this will run")}</h3>
                <Params value={a.params} />
              </div>
              <p className="text-[13px] text-muted-foreground">{t("An approval counts once, for this operation with these parameters on this machine. Any change needs a new one.")}</p>
            </div>
          )}
        </Loaded>
      </DialogContent>
    </Dialog>
  );
}

export function PendingApprovals({ manager }: { manager: Manager }) {
  const { t } = useI18n();
  const { can } = useSession();
  const q = useApi<Approval[]>(can("operator") ? `/native/approvals?manager=${manager}&pending=true` : null, { every: 15_000 });
  const [open, setOpen] = useState("");
  if (!can("operator")) return null;
  return (
    <Card>
      <CardHeader title={t("Pending approvals")} hint={t("AI apps wait here for your decision. They can never approve their own requests.")} />
      <FromServer query={q} rows={2}>
        {(all) =>
          all.length ? (
            <ul className="mt-3 divide-y border-t">
              {all.map((a) => (
                <li key={a.id} className="flex flex-wrap items-center gap-x-4 gap-y-2 px-4 py-3">
                  <div className="min-w-0 flex-1 basis-56">
                    <p className="flex flex-wrap items-center gap-2 text-sm font-medium">
                      <span className="ltr font-mono text-[13px] break-all">{a.op}</span> <RiskBadge risk={a.risk} />
                    </p>
                    <p className="text-[13px] text-muted-foreground">
                      {t("{client} on {target}", { client: a.client, target: a.target })} · <Left until={a.expires_at} />
                    </p>
                  </div>
                  <div className="flex flex-wrap items-center gap-2">
                    <Button size="sm" variant="ghost" onClick={() => setOpen(a.id)}>
                      {t("View details")}
                    </Button>
                    <Decide a={a} />
                  </div>
                </li>
              ))}
            </ul>
          ) : (
            <p className="flex items-center gap-2 px-4 pt-3 pb-4 text-sm text-muted-foreground">
              <ShieldCheck className="size-4" /> {t("Nothing waits for you.")}
            </p>
          )
        }
      </FromServer>
      {open && <ApprovalDialog id={open} onClose={() => setOpen("")} />}
    </Card>
  );
}

export function ApprovalHistory({ manager }: { manager: Manager }) {
  const { t } = useI18n();
  const q = useApi<Approval[]>(`/native/approvals?manager=${manager}`);
  const [open, setOpen] = useState("");
  return (
    <Card>
      <CardHeader title={t("Approval history")} hint={t("The last 200 requests")} className="pb-3" />
      <FromServer query={q}>
        {(all) =>
          all.length ? (
            <DataTable
              rows={all}
              id={(a) => a.id}
              onPick={(a) => setOpen(a.id)}
              first={["at", -1]}
              columns={[
                { key: "at", label: t("Time"), sort: (a) => a.created_at, cell: (a) => <Time at={a.created_at} /> },
                { key: "target", label: t("Server or computer"), sort: (a) => a.target, cell: (a) => <span dir="auto">{a.target}</span> },
                { key: "op", label: t("Operation"), sort: (a) => a.op, cell: (a) => <span className="ltr font-mono text-[13px]">{a.op}</span> },
                { key: "client", label: t("App"), sort: (a) => a.client, cell: (a) => <span dir="auto">{a.client}</span> },
                { key: "risk", label: t("Risk"), sort: (a) => ["low", "medium", "high"].indexOf(a.risk), cell: (a) => <RiskBadge risk={a.risk} /> },
                { key: "state", label: t("Status"), sort: (a) => a.state, cell: (a) => <ApprovalState state={a.state} /> },
                { key: "by", label: t("Decided by"), sort: (a) => a.decided_by, cell: (a) => a.decided_by ?? "–" },
                {
                  key: "open",
                  label: t("View details"),
                  quiet: true,
                  cell: (a) => (
                    <Button size="sm" variant="ghost" onClick={() => setOpen(a.id)}>
                      {t("View details")}
                    </Button>
                  ),
                },
              ]}
            />
          ) : (
            <Empty icon={ShieldCheck} title={t("No requests yet")} />
          )
        }
      </FromServer>
      {open && <ApprovalDialog id={open} onClose={() => setOpen("")} />}
    </Card>
  );
}
