import { Pause, Play, Power } from "lucide-react";
import { useState } from "react";
import { SearchInput, Time, useConfirm } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import { dateTime } from "@/lib/format";
import { mark, useI18n } from "@/lib/i18n";
import { type Target, useOp, useRun } from "@/lib/native";
import { useSession } from "@/lib/session";
import { DataTable } from "./data-table";
import { Refresh } from "./manage";
import { Facts, FromServer } from "./shared";

type Task = { path: string; name: string; state: string; enabled: boolean; last_run?: number | null; next_run?: number | null; last_result: number; missed: number };
type Details = Task & { description?: string | null; author?: string | null; account?: string | null; highest?: boolean; triggers: { kind?: string | null; start?: string | null; enabled: boolean; repeat?: string | null }[]; actions: { kind: string; path?: string; arguments?: string; directory?: string }[] };
const states: Record<string, { label: string; tone: "good" | "neutral" | "accent" }> = {
  running: { label: mark("Running"), tone: "accent" },
  ready: { label: mark("Ready"), tone: "good" },
  queued: { label: mark("Waiting"), tone: "neutral" },
  disabled: { label: mark("Disabled"), tone: "neutral" },
};
function TaskState({ state }: { state: string }) {
  const { t } = useI18n();
  const s = states[state];
  return <Badge tone={s?.tone}>{s ? t(s.label) : state}</Badge>;
}
/** 0 is success, 0x41303 means that it has never run, 0x41301 that it runs now. */
function LastResult({ task: x }: { task: Task }) {
  const { t } = useI18n();
  if (x.last_result === 0x41303) return <span className="text-muted-foreground">{t("Never ran")}</span>;
  if (x.last_result === 0x41301) return <Badge tone="accent">{t("Running")}</Badge>;
  return x.last_result === 0 ? <Badge tone="good">{t("Done")}</Badge> : <Badge tone="warning">0x{(x.last_result >>> 0).toString(16)}</Badge>;
}

export function ScheduledTasks({ target }: { target: Target }) {
  const { t } = useI18n();
  const { can } = useSession();
  const [text, setText] = useState("");
  const [open, setOpen] = useState("");
  const { run, busy } = useRun(useConfirm());
  const q = useOp<{ tasks: Task[] }>("windows_list_tasks", target.id, { limit: 1000 });
  const one = useOp<Details>("windows_task_info", open ? target.id : null, { task: open });
  const find = text.trim().toLowerCase();
  const act = (x: Task, action: "run" | "enable" | "disable") =>
    run(
      "windows_task_action",
      target.id,
      { task: x.path, action },
      { title: action === "run" ? t("Run {name} now?", { name: x.name }) : action === "enable" ? t("Turn {name} on?", { name: x.name }) : t("Turn {name} off?", { name: x.name }), text: <span className="ltr">{x.path}</span>, action: action === "run" ? t("Run") : action === "enable" ? t("Turn on") : t("Turn off") },
      t("Done"),
    );
  const when = (v?: number | null) => (v ? <Time at={v} /> : "–");
  return (
    <Card>
      <div className="flex flex-wrap items-center gap-2 p-4">
        <SearchInput value={text} onChange={setText} placeholder={t("Search tasks")} />
        <div className="ms-auto">
          <Refresh busy={q.isFetching} onClick={() => void q.refetch()} />
        </div>
      </div>
      <FromServer query={q}>
        {(d) => (
          <DataTable
            rows={d.tasks.filter((x) => !find || x.path.toLowerCase().includes(find))}
            id={(x) => x.path}
            first={["name", 1]}
            onPick={(x) => setOpen(x.path)}
            empty={t("Nothing matches your search")}
            columns={[
              {
                key: "name",
                label: t("Task"),
                sort: (x) => x.path,
                cell: (x) => (
                  <button type="button" onClick={() => setOpen(x.path)} className="block max-w-96 min-w-40 text-start outline-none hover:underline focus-visible:underline">
                    <span className="block truncate font-medium" dir="auto">
                      {x.name}
                    </span>
                    <span className="ltr block truncate text-xs text-muted-foreground">{x.path.slice(0, x.path.lastIndexOf("\\")) || "\\"}</span>
                  </button>
                ),
              },
              { key: "state", label: t("Status"), sort: (x) => x.state, cell: (x) => <TaskState state={x.state} /> },
              { key: "last", label: t("Last run"), sort: (x) => x.last_run, cell: (x) => when(x.last_run) },
              { key: "result", label: t("Last result"), sort: (x) => x.last_result, cell: (x) => <LastResult task={x} /> },
              { key: "next", label: t("Next run"), sort: (x) => x.next_run, cell: (x) => when(x.next_run) },
              {
                key: "do",
                label: t("Actions"),
                quiet: true,
                cell: (x) =>
                  can("operator") && (
                    <div className="flex justify-end gap-1">
                      {x.enabled && (
                        <Button size="sm" variant="ghost" disabled={!!busy || x.state === "running"} onClick={() => void act(x, "run")}>
                          <Play /> {t("Run")}
                        </Button>
                      )}
                      <Button size="sm" variant="ghost" disabled={!!busy} onClick={() => void act(x, x.enabled ? "disable" : "enable")}>
                        {x.enabled ? <Pause /> : <Power />} {x.enabled ? t("Turn off") : t("Turn on")}
                      </Button>
                    </div>
                  ),
              },
            ]}
          />
        )}
      </FromServer>
      {open && (
        <Dialog open onOpenChange={(o) => !o && setOpen("")}>
          <DialogContent className="max-w-2xl" title={open.slice(open.lastIndexOf("\\") + 1)} description={<span className="ltr">{open}</span>}>
            <FromServer query={one}>
              {(x) => (
                <div className="space-y-5">
                  <Facts
                    items={[
                      [t("Description"), x.description],
                      [t("Status"), <TaskState state={x.state} />],
                      [t("Last run"), x.last_run && dateTime(x.last_run)],
                      [t("Last result"), <LastResult task={x} />],
                      [t("Next run"), x.next_run && dateTime(x.next_run)],
                      [t("Missed runs"), String(x.missed)],
                      [t("Author"), x.author],
                      [t("Account"), x.account],
                      [t("Highest rights"), x.highest ? t("Yes") : t("No")],
                    ]}
                  />
                  <div>
                    <h3 className="mb-1.5 text-sm font-semibold">{t("Runs")}</h3>
                    <ul className="space-y-1.5 text-sm">
                      {x.actions.map((a, i) => (
                        <li key={i} className="ltr rounded-lg bg-muted px-3 py-2 font-mono text-[13px] break-all">
                          {a.kind === "program" ? [a.path, a.arguments].filter(Boolean).join(" ") : t("Not a program")}
                        </li>
                      ))}
                    </ul>
                  </div>
                  <div>
                    <h3 className="mb-1.5 text-sm font-semibold">{t("Triggers")}</h3>
                    {x.triggers.length ? (
                      <ul className="list-inside list-disc text-sm">
                        {x.triggers.map((g, i) => (
                          <li key={i} className={g.enabled ? undefined : "text-muted-foreground line-through"}>
                            {[g.kind, g.start?.replace("T", " "), g.repeat].filter(Boolean).join(" · ")}
                          </li>
                        ))}
                      </ul>
                    ) : (
                      <p className="text-sm text-muted-foreground">{t("None. It only runs when something starts it.")}</p>
                    )}
                  </div>
                </div>
              )}
            </FromServer>
          </DialogContent>
        </Dialog>
      )}
    </Card>
  );
}
