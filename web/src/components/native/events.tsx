import { useState } from "react";
import { CodeBlock, Field, SearchInput } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Select } from "@/components/ui/controls";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { dateTime } from "@/lib/format";
import { mark, useI18n } from "@/lib/i18n";
import { type Target, useOp } from "@/lib/native";
import { DataTable } from "./data-table";
import { Refresh } from "./manage";
import { Facts, FromServer } from "./shared";

type Event = { time: number; log: string; level: string; id: number; source: string; record: number; message: string };
const levels: Record<string, { label: string; tone: "bad" | "warning" | "neutral" }> = {
  critical: { label: mark("Critical"), tone: "bad" },
  error: { label: mark("Error"), tone: "bad" },
  warning: { label: mark("Warning"), tone: "warning" },
  information: { label: mark("Information"), tone: "neutral" },
};
function LevelBadge({ level }: { level: string }) {
  const { t } = useI18n();
  const l = levels[level];
  return <Badge tone={l?.tone}>{l ? t(l.label) : level}</Badge>;
}
const iso = (v: string) => (v ? new Date(v).toISOString() : undefined);

export function EventViewer({ target }: { target: Target }) {
  const { t } = useI18n();
  const [log, setLog] = useState("System");
  const [level, setLevel] = useState("");
  const [f, setF] = useState({ id: "", source: "", after: "", before: "" });
  const [used, setUsed] = useState(f);
  const [limit, setLimit] = useState("50");
  const [until, setUntil] = useState<string[]>([]);
  const [open, setOpen] = useState<Event | null>(null);
  const params = {
    log,
    limit: Number(limit),
    ...(level && { levels: level === "bad" ? ["critical", "error"] : [level] }),
    ...(used.id && { event_id: Number(used.id) }),
    ...(used.source.trim() && { source: used.source.trim() }),
    ...(used.after && { after: iso(used.after) }),
    ...((until.at(-1) || used.before) && { before: until.at(-1) ?? iso(used.before) }),
  };
  const q = useOp<{ events: Event[]; more: boolean }>("windows_event_logs", target.id, params, { keep: true });
  const first = () => setUntil([]);
  return (
    <Card>
      <form
        className="grid grid-cols-2 items-end gap-3 p-4 md:grid-cols-4 xl:grid-cols-7"
        onSubmit={(e) => {
          e.preventDefault();
          setUsed(f);
          first();
        }}
      >
        <Field label={t("Log")}>{(id) => <Select id={id} value={log} onChange={(v) => (setLog(v), first())} options={["System", "Application", ...target.config.event_logs].map((l) => ({ value: l, label: l }))} />}</Field>
        <Field label={t("Level")}>
          {(id) => <Select id={id} value={level} onChange={(v) => (setLevel(v), first())} options={[{ value: "", label: t("All") }, { value: "bad", label: t("Critical and errors") }, ...Object.entries(levels).map(([value, l]) => ({ value, label: t(l.label) }))]} />}
        </Field>
        <Field label={t("Event ID")}>{(id) => <Input id={id} type="number" min={0} max={65535} value={f.id} onChange={(e) => setF({ ...f, id: e.target.value })} />}</Field>
        <Field label={t("Source")}>{(id) => <Input id={id} value={f.source} className="ltr" onChange={(e) => setF({ ...f, source: e.target.value })} />}</Field>
        <Field label={t("After")}>{(id) => <Input id={id} type="datetime-local" value={f.after} onChange={(e) => setF({ ...f, after: e.target.value })} />}</Field>
        <Field label={t("Before")}>{(id) => <Input id={id} type="datetime-local" value={f.before} onChange={(e) => setF({ ...f, before: e.target.value })} />}</Field>
        <div className="flex gap-2">
          <Button type="submit" className="flex-1">
            {t("Filter")}
          </Button>
        </div>
      </form>
      <div className="flex items-center gap-2 px-4 pb-3">
        <Select aria-label={t("Events on a page")} className="h-8 w-32" value={limit} onChange={(v) => (setLimit(v), first())} options={["25", "50", "100", "200"].map((n) => ({ value: n, label: t("{n} on a page", { n }) }))} />
        <div className="ms-auto">
          <Refresh busy={q.isFetching} onClick={() => void q.refetch()} />
        </div>
      </div>
      <FromServer query={q}>
        {(d) => (
          <>
            <DataTable
              rows={d.events}
              id={(e) => `${e.log}${e.record}`}
              onPick={setOpen}
              empty={t("No events match")}
              columns={[
                { key: "level", label: t("Level"), sort: (e) => Object.keys(levels).indexOf(e.level), cell: (e) => <LevelBadge level={e.level} /> },
                {
                  key: "time",
                  label: t("Time"),
                  sort: (e) => e.time,
                  cell: (e) => (
                    <button type="button" onClick={() => setOpen(e)} className="rounded whitespace-nowrap outline-none focus-visible:ring-2 focus-visible:ring-ring">
                      {dateTime(e.time)}
                    </button>
                  ),
                },
                { key: "source", label: t("Source"), className: "max-md:hidden", sort: (e) => e.source, cell: (e) => <span className="ltr">{e.source}</span> },
                { key: "id", label: t("Event ID"), sort: (e) => e.id, cell: (e) => <span className="tabular-nums">{e.id}</span> },
                {
                  key: "message",
                  label: t("Message"),
                  cell: (e) => (
                    <span className="line-clamp-2 max-w-xl min-w-52 text-[13px]" dir="auto">
                      {e.message || "–"}
                    </span>
                  ),
                },
              ]}
            />
            {(until.length > 0 || d.more) && (
              <div className="flex justify-center gap-2 border-t p-3">
                <Button size="sm" variant="outline" disabled={!until.length} onClick={() => setUntil(until.slice(0, -1))}>
                  {t("Newer")}
                </Button>
                <Button size="sm" variant="outline" disabled={!d.more} onClick={() => setUntil([...until, new Date(Math.min(...d.events.map((e) => e.time))).toISOString()])}>
                  {t("Older")}
                </Button>
              </div>
            )}
          </>
        )}
      </FromServer>
      {open && (
        <Dialog open onOpenChange={(o) => !o && setOpen(null)}>
          <DialogContent className="max-w-2xl" title={t("Event {id}", { id: open.id })} description={dateTime(open.time)}>
            <div className="space-y-4">
              <Facts
                items={[
                  [t("Level"), <LevelBadge level={open.level} />],
                  [t("Log"), open.log],
                  [t("Source"), open.source],
                  [t("Record"), String(open.record)],
                ]}
              />
              <CodeBlock code={open.message || "–"} />
            </div>
          </DialogContent>
        </Dialog>
      )}
    </Card>
  );
}

/** The system log of a Linux server. */
export function Logs({ target }: { target: Target }) {
  const { t } = useI18n();
  const [level, setLevel] = useState("");
  const [unit, setUnit] = useState("");
  const [since, setSince] = useState("60");
  const [text, setText] = useState("");
  const [asked, setAsked] = useState({ unit: "", text: "" });
  const q = useOp<{ lines: string[] }>("ssh_get_logs", target.id, { limit: 500, ...(level && { level }), ...(since && { since_minutes: Number(since) }), ...(asked.unit.trim() && { unit: asked.unit.trim() }), ...(asked.text.trim() && { filter: asked.text.trim() }) }, { keep: true });
  return (
    <Card>
      <form
        className="flex flex-wrap items-center gap-2 p-4"
        onSubmit={(e) => {
          e.preventDefault();
          setAsked({ unit, text });
        }}
      >
        <SearchInput value={text} onChange={setText} placeholder={t("Only lines with this text")} />
        <Input value={unit} aria-label={t("Service")} placeholder={t("Service")} className="ltr w-36" onChange={(e) => setUnit(e.target.value)} />
        <Select aria-label={t("Level")} className="w-44" value={level} onChange={setLevel} options={[{ value: "", label: t("Every level") }, { value: "error", label: t("Errors") }, { value: "warning", label: t("Warnings and worse") }, { value: "info", label: t("Information and worse") }]} />
        <Select
          aria-label={t("Period")}
          className="w-36"
          value={since}
          onChange={setSince}
          options={[
            { value: "15", label: t("15 minutes") },
            { value: "60", label: t("1 hour") },
            { value: "1440", label: t("1 day") },
            { value: "10080", label: t("7 days") },
            { value: "", label: t("Any time") },
          ]}
        />
        <Button type="submit">{t("Filter")}</Button>
        <div className="ms-auto">
          <Refresh busy={q.isFetching} onClick={() => void q.refetch()} />
        </div>
      </form>
      <FromServer query={q}>
        {(d) => (d.lines.length ? <pre className="ltr max-h-[36rem] overflow-auto border-t p-4 font-mono text-[12.5px] leading-relaxed whitespace-pre-wrap">{d.lines.join("\n")}</pre> : <p className="border-t p-8 text-center text-sm text-muted-foreground">{t("No lines match")}</p>)}
      </FromServer>
    </Card>
  );
}
