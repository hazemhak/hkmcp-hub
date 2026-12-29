import { useQuery } from "@tanstack/react-query";
import { Cable, Square, Terminal, Unplug } from "lucide-react";
import { useState } from "react";
import { CodeBlock, Empty, Time, useConfirm } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardHeader } from "@/components/ui/card";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import { api, type ApiError, useApi } from "@/lib/api";
import { duration, ms } from "@/lib/format";
import { mark, useI18n } from "@/lib/i18n";
import { type Job, type Link, type Manager, useRun } from "@/lib/native";
import { DataTable } from "./data-table";
import { FromServer, LinkBadge, TargetLink } from "./shared";

const jobStates: Record<string, { label: string; tone: "good" | "bad" | "neutral" | "accent" }> = {
  running: { label: mark("Running"), tone: "accent" },
  done: { label: mark("Done"), tone: "good" },
  failed: { label: mark("Failed"), tone: "bad" },
  cancelled: { label: mark("Cancelled"), tone: "neutral" },
  timed_out: { label: mark("Took too long"), tone: "bad" },
};
function JobState({ state }: { state: string }) {
  const { t } = useI18n();
  const s = jobStates[state];
  return <Badge tone={s?.tone}>{s ? t(s.label) : state}</Badge>;
}

/** The output of a background job, followed while it runs. */
export function JobDialog({ manager, id, onClose }: { manager: Manager; id: string; onClose: () => void }) {
  const { t } = useI18n();
  const { run, busy } = useRun(useConfirm());
  const q = useQuery<{ state: string; exit_code: number | null; error: string | null; output: string; skipped: number; more: boolean; cursor: number }, ApiError>({
    queryKey: ["op", `${manager}_job_output`, id],
    queryFn: async ({ signal }) => {
      // The hub keeps the end of long output, so reading from the start again stays small.
      let cursor = 0;
      let output = "";
      let last: any;
      let skipped = 0;
      do {
        last = await api("POST", "/native/run", { op: `${manager}_job_output`, params: { job_id: id, cursor } }, signal);
        output += last.output;
        skipped = Math.max(skipped, last.skipped);
        cursor = last.cursor;
      } while (last.more);
      return { ...last, output, skipped };
    },
    refetchInterval: (q) => (q.state.data && q.state.data.state !== "running" ? false : 1500),
    retry: false,
  });
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent
        className="max-w-3xl"
        title={t("Background job")}
        description={t("It goes on when you close this window.")}
        footer={
          q.data?.state === "running" && (
            <Button variant="outline" busy={!!busy} onClick={() => run(`${manager}_job_cancel`, null, { job_id: id }, { title: t("Stop this job?"), action: t("Stop") }, t("The job is being stopped"))}>
              <Square /> {t("Stop the job")}
            </Button>
          )
        }
      >
        <FromServer query={q}>
          {(d) => (
            <div className="space-y-3">
              <p className="flex items-center gap-2 text-sm">
                <JobState state={d.state} /> {d.exit_code !== null && t("Exit code {n}", { n: d.exit_code })}
              </p>
              {d.error && <p className="text-sm text-destructive">{d.error}</p>}
              {d.skipped > 0 && <p className="text-[13px] text-muted-foreground">{t("The start of the output was dropped because it is long.")}</p>}
              {d.output ? <CodeBlock code={d.output} /> : <p className="text-sm text-muted-foreground">{t("No output yet")}</p>}
            </div>
          )}
        </FromServer>
      </DialogContent>
    </Dialog>
  );
}

export function Jobs({ manager, jobs, hideEmpty }: { manager: Manager; jobs: Job[]; hideEmpty?: boolean }) {
  const { t } = useI18n();
  const [open, setOpen] = useState("");
  if (hideEmpty && !jobs.length) return null;
  return (
    <Card>
      <CardHeader title={t("Background jobs")} hint={t("Long commands and installations. The list starts empty after the hub restarts.")} className="pb-3" />
      <DataTable
        rows={jobs}
        id={(j) => j.job_id}
        first={["at", -1]}
        onPick={(j) => setOpen(j.job_id)}
        empty={t("No jobs")}
        columns={[
          { key: "at", label: t("Started"), sort: (j) => j.started_at, cell: (j) => <Time at={j.started_at} /> },
          { key: "target", label: manager === "ssh" ? t("Server") : t("Computer"), sort: (j) => j.target, cell: (j) => <TargetLink manager={manager} id={j.target_id} name={j.target} /> },
          { key: "label", label: t("Command"), className: "max-w-72", cell: (j) => <span className="ltr block truncate font-mono text-[13px]">{j.label}</span> },
          { key: "client", label: t("App"), sort: (j) => j.client, cell: (j) => <span dir="auto">{j.client}</span> },
          { key: "time", label: t("Duration"), sort: (j) => (j.ended_at ?? Date.now()) - j.started_at, cell: (j) => <span className="whitespace-nowrap">{duration((j.ended_at ?? Date.now()) - j.started_at)}</span> },
          { key: "state", label: t("Status"), sort: (j) => j.state, cell: (j) => <JobState state={j.state} /> },
          {
            key: "open",
            label: t("Output"),
            quiet: true,
            cell: (j) => (
              <Button size="sm" variant="ghost" onClick={() => setOpen(j.job_id)}>
                <Terminal /> {t("Output")}
              </Button>
            ),
          },
        ]}
      />
      {open && <JobDialog manager={manager} id={open} onClose={() => setOpen("")} />}
    </Card>
  );
}

export function Connections({ manager, every }: { manager: Manager; every: number }) {
  const { t } = useI18n();
  const { run, busy } = useRun(useConfirm());
  const q = useApi<{ connections: (Link & { host: string; port: number; username: string; local: boolean })[]; jobs: Job[] }>(`/native/connections?manager=${manager}`, { every });
  return (
    <FromServer query={q}>
      {(d) => (
        <div className="space-y-4">
          <Card>
            <CardHeader title={t("Open connections")} hint={t("One connection carries everything for a machine. Unused ones close by themselves.")} className="pb-3" />
            {d.connections.length ? (
              <DataTable
                rows={d.connections}
                id={(c) => c.id}
                first={["name", 1]}
                columns={[
                  { key: "name", label: manager === "ssh" ? t("Server") : t("Computer"), sort: (c) => c.name, cell: (c) => <TargetLink manager={manager} id={c.id} name={c.name} /> },
                  { key: "to", label: t("Address"), cell: (c) => (c.local ? t("This computer") : <span className="ltr font-mono text-[13px]">{`${c.username}@${c.host}:${c.port}`}</span>) },
                  { key: "state", label: t("Status"), sort: (c) => c.state, cell: (c) => <LinkBadge link={c} /> },
                  { key: "since", label: t("Since"), sort: (c) => c.since, cell: (c) => <Time at={c.since} /> },
                  { key: "latency", label: t("Latency"), sort: (c) => c.latency_ms, cell: (c) => ms(c.latency_ms) },
                  { key: "ops", label: t("Running now"), sort: (c) => c.active_operations + c.jobs, cell: (c) => <span className="tabular-nums">{c.active_operations + c.jobs}</span> },
                  { key: "again", label: t("Reconnections"), sort: (c) => c.reconnects, cell: (c) => <span className="tabular-nums">{c.reconnects}</span> },
                  {
                    key: "end",
                    label: t("Disconnect"),
                    quiet: true,
                    cell: (c) =>
                      c.state === "connected" && (
                        <Button size="sm" variant="ghost" disabled={!!busy} onClick={() => run(`${manager}_disconnect`, c.id, {}, { title: t("Disconnect"), action: t("Disconnect") }, t("{name} is disconnected", { name: c.name }))}>
                          <Unplug /> {t("Disconnect")}
                        </Button>
                      ),
                  },
                ]}
              />
            ) : (
              <Empty icon={Cable} title={t("Nothing is connected")}>
                <p>{t("The hub connects by itself when an app or a page here needs a machine.")}</p>
              </Empty>
            )}
          </Card>
          <Jobs manager={manager} jobs={d.jobs} />
        </div>
      )}
    </FromServer>
  );
}
