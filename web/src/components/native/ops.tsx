import type { LucideIcon } from "lucide-react";
import { Ellipsis, RefreshCw } from "lucide-react";
import { type ReactNode, useDeferredValue, useState } from "react";
import { toast } from "sonner";
import { CodeBlock, CopyButton, Field, ListEditor, Loading, Notice, PasswordInput, Row, SearchInput, Time, useConfirm } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardHeader } from "@/components/ui/card";
import { Select, Switch } from "@/components/ui/controls";
import { Dialog, DialogContent, SheetContent } from "@/components/ui/dialog";
import { Input, Textarea } from "@/components/ui/input";
import { Menu, MenuContent, MenuItem, MenuTrigger } from "@/components/ui/menu";
import { api, useApi } from "@/lib/api";
import { bytes, duration, number } from "@/lib/format";
import { mark, useI18n } from "@/lib/i18n";
import { useCatalog, useOp, useRun } from "@/lib/native";
import { useSession } from "@/lib/session";
import { cn } from "@/lib/utils";
import { DataTable } from "./data-table";
import { Facts, FromServer, Meter } from "./shared";

// The pages of ESXi and Synology are mostly lists of what a device answers, with things to do for every line. They are
// described as data here, and drawn by one set of parts.

type Any = any;
export type Kind = "text" | "ltr" | "code" | "number" | "bytes" | "speed" | "gb" | "mb" | "percent" | "celsius" | "time" | "seconds" | "yes" | "state" | "link";
/** One thing to show. `at` is the way to it, such as `license.name`. */
export type Col = { at: string; label: string; as?: Kind; wide?: boolean };
export type Values = Record<string, Any>;
export type Choices = { value: string; label: string }[];
/** Choices that come from the device, or from the hub when they have a `path`. */
export type Source = { op?: string; path?: string; list?: string; rows?: (answer: Any) => Any[]; value: string; label?: (x: Any) => string; params?: Values };
export type Ask = {
  key: string;
  label: string;
  hint?: string;
  kind?: "text" | "number" | "switch" | "pick" | "area" | "list" | "password";
  options?: [string, string][];
  from?: Source;
  /** Value at the start. */
  start?: (row: Any) => unknown;
  need?: boolean;
  min?: number;
  max?: number;
  placeholder?: string;
  /** Names and paths of machines, which read left to right in every language. */
  ltr?: boolean;
  when?: (v: Values) => boolean;
  /** Text for the choice of nothing. */
  none?: string;
};
export type Look = { op: string; params?: (row: Any) => Values; title?: (row: Any) => string; facts?: Col[]; tables?: { at: string; label: string; cols: Col[] }[]; text?: string; lines?: { at: string; text: string; time?: string }; note?: string; more?: (answer: Any, row: Any) => ReactNode };
export type Act = {
  label: string;
  icon?: LucideIcon;
  op?: string | ((v: Values, row: Any) => string);
  params?: (row: Any) => Values;
  /** Last change to what is sent. */
  shape?: (v: Values, entered: Values) => Values;
  asks?: Ask[];
  when?: (row: Any) => boolean;
  /** What happens, for the question before it. */
  text?: string;
  danger?: boolean;
  admin?: boolean;
  /** Reading needs no rights to change something. */
  read?: boolean;
  done?: string;
  look?: Look;
  /** Shown after it worked. */
  after?: (answer: Any) => ReactNode;
  /** Something of its own instead of an operation. */
  run?: (row: Any) => void;
};

export const at = (x: Any, path: string) => path.split(".").reduce((v, k) => v?.[k], x);

const stateNames: Record<string, string> = {
  on: mark("On"), off: mark("Off"), suspended: mark("Suspended"), running: mark("Running"), stop: mark("Stopped"), stopped: mark("Stopped"), exited: mark("Stopped"), normal: mark("Normal"), connected: mark("Connected"), disconnected: mark("Disconnected"), success: mark("Done"),
  done: mark("Done"), error: mark("Error"), failed: mark("Failed"), queued: mark("Waiting"), green: mark("Healthy"), yellow: mark("Needs attention"), red: mark("Critical"), critical: mark("Critical"), warning: mark("Warning"), cancelled: mark("Cancelled"), ok: mark("Healthy"), online: mark("Online"), offline: mark("Offline"),
  degrade: mark("Degraded"), degraded: mark("Degraded"), crashed: mark("Crashed"), finished: mark("Finished"), paused: mark("Paused"), downloading: mark("Downloading"), waiting: mark("Waiting"), seeding: mark("Seeding"), backupable: mark("Ready"), interrupted: mark("Interrupted"), unreachable: mark("Not reachable"), info: mark("Information"), err: mark("Error"), warn: mark("Warning"),
};
const good = /^(on|running|normal|connected|success|done|green|ok|online|finished|backupable|seeding)$/;
const bad = /^(error|failed|red|critical|crashed|offline|err|unreachable|degraded?)$/;
const warn = /^(yellow|warning|warn|suspended|interrupted|paused|restarting|dead)$/;
export function State({ value }: { value: unknown }) {
  const { t } = useI18n();
  if (value === null || value === undefined || value === "") return <>–</>;
  const s = String(value).toLowerCase();
  return <Badge tone={good.test(s) ? "good" : bad.test(s) ? "bad" : warn.test(s) ? "warning" : "neutral"}>{stateNames[s] ? t(stateNames[s]) : String(value)}</Badge>;
}

export function Shown({ value: v, as, label }: { value: Any; as?: Kind; label: string }): ReactNode {
  const { t } = useI18n();
  if (v === null || v === undefined || v === "" || (Array.isArray(v) && !v.length)) return "–";
  switch (as) {
    case "bytes":
      return <span className="whitespace-nowrap tabular-nums">{bytes(Number(v))}</span>;
    case "speed":
      return <span className="whitespace-nowrap tabular-nums">{t("{size} per second", { size: bytes(Number(v)) })}</span>;
    case "gb":
      return <span className="whitespace-nowrap tabular-nums">{number(Number(v), 1)} GB</span>;
    case "mb":
      return <span className="whitespace-nowrap tabular-nums">{bytes(Number(v) * 1024 * 1024)}</span>;
    case "number":
      return <span className="tabular-nums">{number(Number(v), 1)}</span>;
    case "percent":
      return <Meter label={label} value={Number(v)} />;
    case "celsius":
      return <span className={cn("whitespace-nowrap tabular-nums", Number(v) >= 60 && "font-medium text-destructive")}>{number(Number(v))} °C</span>;
    case "seconds":
      return <span className="whitespace-nowrap">{duration(Number(v) * 1000)}</span>;
    case "time": {
      // Some devices answer in words of their own. Those stay as they are.
      const ms = typeof v === "number" ? v : Date.parse(v);
      return Number.isFinite(ms) && (typeof v === "number" || /^\d{4}-\d\d-\d\dT/.test(v)) ? <Time at={ms} /> : String(v);
    }
    case "yes":
      return v ? t("Yes") : t("No");
    case "state":
      return <State value={v} />;
    case "link":
      return (
        <span className="flex items-center gap-1">
          <span className="ltr font-mono text-[13px] break-all">{String(v)}</span>
          <CopyButton text={String(v)} />
        </span>
      );
    default: {
      const plain = Array.isArray(v) ? v.map((x) => (x && typeof x === "object" ? Object.values(x).filter((y) => y !== null).join(" ") : String(x))).join(", ") : typeof v === "object" ? JSON.stringify(v) : String(v);
      return as === "ltr" || as === "code" ? <span className={cn("ltr", plain.length < 28 ? "whitespace-nowrap" : "inline-block min-w-40 break-all", as === "code" && "font-mono text-[13px]")}>{plain}</span> : <bdi>{plain}</bdi>;
    }
  }
}
const plain = (v: Any) => (typeof v === "number" || typeof v === "string" ? v : typeof v === "boolean" ? Number(v) : v == null ? null : JSON.stringify(v));
export const columns = (cols: Col[], t: (s: string) => string) =>
  cols.map((c, i) => ({
    key: c.at,
    label: t(c.label),
    sort: (r: Any) => plain(at(r, c.at)),
    cell: (r: Any) => <div className={cn(i === 0 && "min-w-32 font-medium", c.wide && "min-w-56")}>{Shown({ value: at(r, c.at), as: c.as, label: t(c.label) })}</div>,
  }));

function useChoices(target: string | null, from?: Source): Choices | undefined {
  const device = useOp(from?.op ?? "none", from?.op ? target : null, from?.params);
  const hub = useApi<Any>(from?.path ?? null);
  const all = from?.op ? device.data : hub.data;
  const list = from && all && (from.rows ? from.rows(all) : from.list ? at(all, from.list) : all);
  return Array.isArray(list) ? list.map((x) => ({ value: String(from!.value ? at(x, from!.value) : x), label: from!.label ? from!.label(x) : String(from!.value ? at(x, from!.value) : x) })) : undefined;
}

export function AskField({ ask: a, value, onChange, target }: { ask: Ask; value: Any; onChange: (v: Any) => void; target: string | null }) {
  const { t } = useI18n();
  const found = useChoices(target, a.from);
  const hint = a.hint && t(a.hint);
  if (a.kind === "switch")
    return (
      <Row label={t(a.label)} hint={hint}>
        {(id) => <Switch id={id} checked={!!value} onCheckedChange={onChange} />}
      </Row>
    );
  const dir = a.ltr ? "ltr" : undefined;
  return (
    <Field label={t(a.label)} hint={hint} required={a.need}>
      {(id) =>
        a.kind === "pick" || a.from ? (
          <Select id={id} value={value ?? ""} onChange={onChange} placeholder={a.from && !found ? t("Loading") : t("Choose")} options={[...(a.need ? [] : [{ value: "", label: a.none ? t(a.none) : t("Automatic") }]), ...(a.options ?? []).map(([value, label]) => ({ value, label: t(label) })), ...(found ?? [])]} />
        ) : a.kind === "area" ? (
          <Textarea id={id} rows={a.max ?? 6} className="ltr font-mono text-[13px]" spellCheck={false} placeholder={a.placeholder} value={value ?? ""} onChange={(e) => onChange(e.target.value)} />
        ) : a.kind === "list" ? (
          <ListEditor id={id} value={value ?? []} placeholder={a.placeholder} onChange={onChange} />
        ) : a.kind === "password" ? (
          <PasswordInput id={id} autoComplete="new-password" value={value ?? ""} onChange={(e) => onChange(e.target.value)} />
        ) : (
          <Input id={id} type={a.kind === "number" ? "number" : "text"} min={a.min} max={a.max} placeholder={a.placeholder} className={dir} spellCheck={false} value={value ?? ""} onChange={(e) => onChange(e.target.value)} />
        )
      }
    </Field>
  );
}
export const startOf = (asks: Ask[], row: Any): Values => Object.fromEntries(asks.map((a) => [a.key, a.start?.(row) ?? (a.kind === "switch" ? false : a.kind === "list" ? [] : "")]));
export const shownAsks = (asks: Ask[], v: Values) => asks.filter((a) => !a.when || a.when(v));
export const filled = (asks: Ask[], v: Values) => shownAsks(asks, v).every((a) => !a.need || (Array.isArray(v[a.key]) ? v[a.key].some((x: string) => x.trim()) : String(v[a.key] ?? "").trim() !== ""));
/** What was entered, in the form that the hub takes. Empty fields are left out. Names that start with _ stay here. */
export function collect(asks: Ask[], v: Values): Values {
  const out: Values = {};
  for (const a of shownAsks(asks, v)) {
    let x = v[a.key];
    if (a.key.startsWith("_")) continue;
    if (a.kind === "number") x = String(x).trim() === "" ? undefined : Number(x);
    else if (a.kind === "list") x = (x as string[]).map((y) => y.trim()).filter(Boolean);
    else if (typeof x === "string" && a.kind !== "area" && a.kind !== "password") x = x.trim();
    if (x === undefined || x === "" || (Array.isArray(x) && !x.length) || (a.kind === "switch" && !x && !a.start)) continue;
    out[a.key] = x;
  }
  return out;
}

export function LookView({ look: l, row, target }: { look: Look; row: Any; target: string | null }) {
  const { t } = useI18n();
  const q = useOp(l.op, target, l.params?.(row) ?? {});
  return (
    <FromServer query={q}>
      {(d) => (
        <div className="space-y-5">
          {l.note && <Notice>{t(l.note)}</Notice>}
          {d._image && <img alt={t("Picture from the device")} className="max-h-[60vh] w-full rounded-lg border object-contain" src={`data:${d._image.mime};base64,${d._image.data}`} />}
          {l.facts && <Facts items={l.facts.filter((c) => at(d, c.at) != null && at(d, c.at) !== "").map((c) => [t(c.label), Shown({ value: at(d, c.at), as: c.as, label: t(c.label) })])} />}
          {l.tables?.map((x) => {
            const rows = at(d, x.at);
            return Array.isArray(rows) && rows.length > 0 ? (
              <section key={x.at}>
                <h3 className="mb-1 text-sm font-semibold">{t(x.label)}</h3>
                <div className="rounded-lg border">
                  <DataTable rows={rows.map((r, i) => ({ ...(r && typeof r === "object" ? r : { value: r }), _i: i }))} id={(r) => r._i} columns={columns(x.cols, t)} />
                </div>
              </section>
            ) : null;
          })}
          {l.text && <CodeBlock code={at(d, l.text) ?? ""} />}
          {l.lines && <Lines all={at(d, l.lines.at) ?? []} look={l.lines} />}
          {l.more?.(d, row)}
        </div>
      )}
    </FromServer>
  );
}
function Lines({ all, look }: { all: Any[]; look: NonNullable<Look["lines"]> }) {
  const { t } = useI18n();
  if (!all.length) return <p className="text-sm text-muted-foreground">{t("Nothing to show")}</p>;
  return <CodeBlock code={all.map((x) => (typeof x === "string" ? x : [look.time && x[look.time], x[look.text]].filter(Boolean).join("  "))).join("\n")} />;
}

function ActDialog({ act, row, target, name, onClose, go }: { act: Act; row: Any; target: string | null; name: string; onClose: () => void; go: (v: Values) => Promise<Any> }) {
  const { t } = useI18n();
  const asks = act.asks ?? [];
  const [v, setV] = useState<Values>(() => startOf(asks, row));
  const [busy, setBusy] = useState(false);
  const Panel = asks.length > 6 ? SheetContent : DialogContent;
  return (
    <Dialog open onOpenChange={(o) => !o && !busy && onClose()}>
      <Panel
        title={name ? `${t(act.label)}: ${name}` : t(act.label)}
        description={act.text && t(act.text)}
        onInteractOutside={(e) => e.preventDefault()}
        footer={
          <>
            <Button variant="outline" disabled={busy} onClick={onClose}>
              {t("Cancel")}
            </Button>
            <Button
              variant={act.danger ? "destructive" : "default"}
              busy={busy}
              disabled={!filled(asks, v)}
              onClick={async () => {
                setBusy(true);
                const r = await go(v);
                setBusy(false);
                if (r !== undefined) onClose();
              }}
            >
              {t(act.label)}
            </Button>
          </>
        }
      >
        <form className="space-y-4" autoComplete="off" onSubmit={(e) => e.preventDefault()}>
          {shownAsks(asks, v).map((a) => (
            <AskField key={a.key} ask={a} target={target} value={v[a.key]} onChange={(x) => setV({ ...v, [a.key]: x })} />
          ))}
        </form>
      </Panel>
    </Dialog>
  );
}

/** Runs what an `Act` describes: a question, a form or a window with an answer. */
export function useActs(target: string | null, nameOf: (row: Any) => string = (r) => r?.name ?? "") {
  const { t } = useI18n();
  const { can } = useSession();
  const catalog = useCatalog().data;
  const { run, busy } = useRun(useConfirm());
  const [open, setOpen] = useState<{ act: Act; row: Any } | null>(null);
  const [answer, setAnswer] = useState<{ act: Act; value: Any } | null>(null);
  const may = (a: Act, row: Any) => can(a.read ? "viewer" : a.admin ? "admin" : "operator") && (!a.when || a.when(row));
  const go = async (a: Act, row: Any, v: Values) => {
    const op = typeof a.op === "function" ? a.op(v, row) : a.op!;
    const sent = { ...a.params?.(row), ...collect(a.asks ?? [], v) };
    const name = nameOf(row);
    const r = await run<Any>(op, catalog?.ops.find((o) => o.name === op)?.target ? target : "", a.shape ? a.shape(sent, v) : sent, { title: name ? `${t(a.label)}: ${name}` : t(a.label), text: a.text ? t(a.text) : t("Do you want to go on?"), action: t(a.label) });
    if (r === undefined) return r;
    if (r?.job_id) toast.success(t("It runs in the background now. Background work shows how far it is."));
    else toast.success(a.done ? t(a.done) : t("Done"));
    if (a.after) setAnswer({ act: a, value: r });
    return r ?? null;
  };
  const start = (act: Act, row: Any) => {
    if (act.run) act.run(row);
    else if (act.look || act.asks?.length) setOpen({ act, row });
    else void go(act, row, {});
  };
  const dialogs = (
    <>
      {open &&
        (open.act.look ? (
          <Dialog open onOpenChange={(o) => !o && setOpen(null)}>
            <DialogContent className="max-w-3xl" title={open.act.look.title?.(open.row) ?? (nameOf(open.row) || t(open.act.label))}>
              <LookView look={open.act.look} row={open.row} target={target} />
            </DialogContent>
          </Dialog>
        ) : (
          <ActDialog act={open.act} row={open.row} target={target} name={nameOf(open.row)} onClose={() => setOpen(null)} go={(v) => go(open.act, open.row, v)} />
        ))}
      {answer && (
        <Dialog open onOpenChange={(o) => !o && setAnswer(null)}>
          <DialogContent title={t(answer.act.label)} footer={<Button onClick={() => setAnswer(null)}>{t("Done")}</Button>}>
            {answer.act.after!(answer.value)}
          </DialogContent>
        </Dialog>
      )}
    </>
  );
  return { may, start, dialogs, busy };
}

export function RowMenu({ acts, row, use, name, button }: { acts: Act[]; row: Any; use: ReturnType<typeof useActs>; name: string; /** In place of the three dots. */ button?: ReactNode }) {
  const { t } = useI18n();
  const mine = acts.filter((a) => use.may(a, row));
  if (!mine.length) return null;
  return (
    <Menu>
      <MenuTrigger asChild>
        {button ?? (
          <Button variant="ghost" size="icon-sm" aria-label={t("Actions for {name}", { name })}>
            <Ellipsis />
          </Button>
        )}
      </MenuTrigger>
      <MenuContent>
        {mine.map((a) => (
          <MenuItem key={a.label} danger={a.danger} onSelect={() => use.start(a, row)}>
            {a.icon && <a.icon />} {t(a.label)}
          </MenuItem>
        ))}
      </MenuContent>
    </Menu>
  );
}
export function ActButtons({ acts, use, row = {} }: { acts: Act[]; use: ReturnType<typeof useActs>; row?: Any }) {
  const { t } = useI18n();
  return acts
    .filter((a) => use.may(a, row))
    .map((a, i) => (
      <Button key={a.label} size="sm" variant={a.danger ? "destructive" : i ? "outline" : "default"} disabled={!!use.busy} onClick={() => use.start(a, row)}>
        {a.icon && <a.icon />} {t(a.label)}
      </Button>
    ));
}

/** A list from a device, with a search, a menu on every line and buttons above it. */
export function OpTable({
  op, target, params, list, cols, id = "id", name = "name", title, hint, acts = [], top = [], search, every, empty, first, look, rows: change, children,
}: {
  op: string;
  target: string | null;
  params?: Values;
  list: string;
  cols: Col[];
  id?: string;
  name?: string;
  title?: string;
  hint?: string;
  acts?: Act[];
  top?: Act[];
  search?: boolean;
  every?: number;
  empty?: string;
  first?: [string, 1 | -1];
  /** What a click on a line opens. */
  look?: Act;
  rows?: (rows: Any[]) => Any[];
  children?: (answer: Any) => ReactNode;
}) {
  const { t } = useI18n();
  const about = useCatalog().data?.ops.find((o) => o.name === op)?.params ?? [];
  const [text, setText] = useState("");
  const find = useDeferredValue(text.trim());
  const [limit, setLimit] = useState(200);
  const q = useOp(op, target, { ...(about.includes("limit") && { limit }), ...(find && about.includes("filter") && { filter: find }), ...params }, { every, keep: true });
  const nameOf = (r: Any) => String(at(r, name) ?? "");
  const use = useActs(target, nameOf);
  const here = about.includes("filter") ? "" : find.toLowerCase();
  const all = look ? [look, ...acts] : acts;
  return (
    <Card>
      {(title || search || top.length > 0) && (
        <CardHeader title={title ? t(title) : undefined} hint={hint && t(hint)} className="pb-3">
          {search && <SearchInput value={text} onChange={setText} placeholder={t("Search")} className="sm:w-56" />}
          <ActButtons acts={top} use={use} />
          <Button size="icon-sm" variant="ghost" aria-label={t("Refresh")} busy={q.isFetching && !every} onClick={() => void q.refetch()}>
            {!(q.isFetching && !every) && <RefreshCw />}
          </Button>
        </CardHeader>
      )}
      <FromServer query={q}>
        {(d) => {
          const found: Any[] = at(d, list) ?? [];
          const rows = (change ? change(found) : found).filter((r) => !here || JSON.stringify(Object.values(r)).toLowerCase().includes(here));
          const total = Number(d.total ?? found.length);
          return (
            <>
              {children?.(d)}
              <DataTable
                rows={rows}
                id={(r) => String(at(r, id) ?? `${rows.indexOf(r)}`)}
                first={first}
                onPick={look ? (r) => use.start(look, r) : undefined}
                empty={find ? t("Nothing matches your search") : empty ? t(empty) : undefined}
                columns={[...columns(cols, t), ...(all.length ? [{ key: "_do", label: t("Actions"), quiet: true, cell: (r: Any) => <RowMenu acts={all} row={r} use={use} name={nameOf(r)} /> }] : [])]}
              />
              {total > found.length && about.includes("limit") && limit < 1000 && (
                <div className="flex items-center justify-center gap-3 border-t p-3 text-sm text-muted-foreground">
                  {t("{shown} of {total} shown", { shown: number(found.length), total: number(total) })}
                  <Button size="sm" variant="outline" busy={q.isFetching} onClick={() => setLimit(1000)}>
                    {t("Show more")}
                  </Button>
                </div>
              )}
            </>
          );
        }}
      </FromServer>
      {use.dialogs}
    </Card>
  );
}

/** Facts from one answer, in a card. */
export function OpFacts({ op, target, params, title, cols, every, children }: { op: string; target: string | null; params?: Values; title: string; cols: Col[]; every?: number; children?: (d: Any) => ReactNode }) {
  const { t } = useI18n();
  const q = useOp(op, target, params, { every });
  return (
    <Card>
      <CardHeader title={t(title)} className="pb-4" />
      <FromServer query={q}>
        {(d) => (
          <div className="space-y-4 px-4 pb-4">
            <Facts items={cols.filter((c) => at(d, c.at) != null && at(d, c.at) !== "").map((c) => [t(c.label), Shown({ value: at(d, c.at), as: c.as, label: t(c.label) })])} />
            {children?.(d)}
          </div>
        )}
      </FromServer>
    </Card>
  );
}

/** A row of smaller choices inside a tab. */
export function Parts({ parts }: { parts: [string, ReactNode][] }) {
  const { t } = useI18n();
  const [now, setNow] = useState(0);
  return (
    <div className="space-y-4">
      {parts.length > 1 && (
        <div className="flex flex-wrap gap-1.5">
          {parts.map(([label], i) => (
            <Button key={label} size="sm" variant={now === i ? "secondary" : "ghost"} aria-pressed={now === i} onClick={() => setNow(i)}>
              {t(label)}
            </Button>
          ))}
        </div>
      )}
      <div key={now} className="space-y-4">{(parts[now] ?? parts[0])?.[1]}</div>
    </div>
  );
}

type Task = { job_id: string; kind: string; title: string; state: string; step: string | null; percent: number | null; error: string | null; devices: string[]; client: string; started_at: number; ended_at: number | null; steps?: { at: number; text: string }[]; report?: Any };
/** Installations, transfers and backups, and how far they are. */
export function Work({ kind = "", target = "" }: { kind?: string; target?: string }) {
  const { t } = useI18n();
  const { can } = useSession();
  const { run } = useTaskCancel();
  const [open, setOpen] = useState("");
  const q = useApi<{ jobs: Task[] }>(`/native/tasks?kind=${kind}&target=${target}`, { every: 5000 });
  return (
    <Card>
      <CardHeader title={t("Background work")} hint={t("It goes on when you close this page, and is taken up again after a restart of the hub where that is possible.")} className="pb-3" />
      <FromServer query={q}>
        {(d) => (
          <DataTable
            rows={d.jobs}
            id={(x) => x.job_id}
            onPick={(x) => setOpen(x.job_id)}
            empty={t("Nothing was done yet")}
            columns={[
              { key: "title", label: t("Work"), sort: (x) => x.title, cell: (x) => <button type="button" className="min-w-40 rounded text-start font-medium outline-none hover:underline focus-visible:ring-2 focus-visible:ring-ring" onClick={() => setOpen(x.job_id)} dir="auto">{x.title}</button> },
              { key: "state", label: t("Status"), sort: (x) => x.state, cell: (x) => <State value={x.state} /> },
              { key: "step", label: t("Now"), cell: (x) => <div className="max-w-72 min-w-40"><p className="truncate" dir="auto" title={x.error ?? x.step ?? ""}>{x.error ?? x.step ?? "–"}</p>{x.state === "running" && x.percent != null && <Meter label={t("Progress")} value={x.percent} />}</div> },
              { key: "at", label: t("Started"), sort: (x) => x.started_at, cell: (x) => <Time at={x.started_at} /> },
              { key: "do", label: t("Actions"), quiet: true, cell: (x) => x.state === "running" && can("operator") && <Button size="sm" variant="ghost" onClick={() => void run(x)}>{t("Cancel")}</Button> },
            ]}
          />
        )}
      </FromServer>
      {open && <TaskDialog id={open} onClose={() => setOpen("")} />}
    </Card>
  );
}
function useTaskCancel() {
  const { t } = useI18n();
  const confirm = useConfirm();
  const run = async (x: Task) => {
    if (!(await confirm({ title: t("Cancel this work?"), text: x.title, action: t("Cancel it"), danger: true }))) return;
    try {
      await api("POST", `/native/tasks/${x.job_id}/cancel`);
      toast.success(t("It is being cancelled"));
    } catch (e) {
      toast.error(e instanceof Error ? e.message : String(e));
    }
  };
  return { run };
}
export function TaskDialog({ id, onClose }: { id: string; onClose: () => void }) {
  const { t } = useI18n();
  const q = useApi<Task>(`/native/tasks/${id}`, { every: 3000 });
  const x = q.data;
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="max-w-2xl" title={<span dir="auto">{x?.title ?? t("Background work")}</span>}>
        {!x ? (
          <Loading />
        ) : (
          <div className="space-y-4">
            <div className="flex flex-wrap items-center gap-3 text-sm">
              <State value={x.state} /> {x.state === "running" && <Meter label={t("Progress")} value={x.percent} wide />}
            </div>
            {x.error && <Notice tone="bad"><span dir="auto">{x.error}</span></Notice>}
            <ol className="space-y-1.5 text-sm">
              {x.steps?.map((s, i) => (
                <li key={i} className="flex gap-3">
                  <Time at={s.at} className="w-28 shrink-0 text-muted-foreground" /> <span dir="auto">{s.text}</span>
                </li>
              ))}
            </ol>
            {x.report && (
              <section>
                <h3 className="mb-1 text-sm font-semibold">{t("Report")}</h3>
                <CodeBlock code={JSON.stringify(x.report, null, 2)} />
              </section>
            )}
          </div>
        )}
      </DialogContent>
    </Dialog>
  );
}
