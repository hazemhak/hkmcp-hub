import { keepPreviousData, useInfiniteQuery } from "@tanstack/react-query";
import {
  ArrowUp, Copy, CornerDownRight, Download, Ellipsis, File as FileIcon, FilePlus2, FileText, Folder, FolderPlus, HardDrive, Info, Link2, Pencil, RefreshCw, Search, SquarePen, Trash2, Upload, X,
} from "lucide-react";
import { useRef, useState } from "react";
import { toast } from "sonner";
import { Field, Notice, Row, Time, useConfirm } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardHeader } from "@/components/ui/card";
import { Switch, Tip } from "@/components/ui/controls";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Menu, MenuContent, MenuItem, MenuSeparator, MenuTrigger } from "@/components/ui/menu";
import { ApiError, api, errorText } from "@/lib/api";
import { bytes, dateTime, number } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { idName, type Target, useCatalog, useOp, useRun } from "@/lib/native";
import { useSession } from "@/lib/session";
import { downloadFile, forgetTransfers, upload, useTransfers } from "@/lib/transfers";
import { cn } from "@/lib/utils";
import { CodeEditor } from "./code-editor";
import { type Column, DataTable } from "./data-table";
import { Facts, FromServer, Meter } from "./shared";

type Item = { name: string; path?: string; kind: string; size: number | null; modified: number | null; created?: number | null; mode?: string; octal?: string; uid?: number; gid?: number; hidden?: boolean; system?: boolean; read_only?: boolean; owner?: string; group?: string; link_target?: string | null; leads_to?: "file" | "folder" };
type Listing = { path: string; entries: Item[]; total: number; next_offset: number | null };
const isDir = (x: Item) => x.kind === "folder";

const sepOf = (x: Target) => (x.manager === "windows" ? "\\" : "/");
const join = (dir: string, name: string, sep: string) => (dir.endsWith(sep) ? dir + name : dir + sep + name);
function parent(path: string, sep: string): string | null {
  const p = path.length > 1 && path.endsWith(sep) ? path.slice(0, -1) : path;
  const at = p.lastIndexOf(sep);
  if (at < 0 || p === sep) return null;
  if (sep === "\\" && at <= 2) return p.length > 3 ? p.slice(0, 3) : null;
  return at === 0 ? sep : p.slice(0, at);
}
function crumbs(path: string, sep: string): [string, string][] {
  const out: [string, string][] = [];
  if (sep === "/") out.push(["/", "/"]);
  let at = "";
  path.split(sep).filter(Boolean).forEach((part, i) => {
    at = sep === "/" ? `${at}/${part}` : i === 0 ? `${part}\\` : join(at, part, sep);
    out.push([part, at]);
  });
  return out;
}

/** The editor reads at most this much of a file. */
const EDIT_MAX = 2 * 1024 * 1024;

function Editor({ target, path, isNew, onClose }: { target: Target; path: string; isNew?: boolean; onClose: () => void }) {
  const { t } = useI18n();
  const { can } = useSession();
  const confirm = useConfirm();
  const { run, busy } = useRun(confirm);
  const m = target.manager;
  const q = useOp<{ content: string; size: number; encoding: string; next_offset: number | null }>(`${m}_read_file`, isNew ? null : target.id, { path, limit: EDIT_MAX });
  const [draft, setDraft] = useState<string | null>(isNew ? "" : null);
  const [backup, setBackup] = useState(true);
  const saved = q.data?.content ?? "";
  const windowsLines = saved.includes("\r\n");
  const shown = draft ?? saved.replaceAll("\r\n", "\n");
  const dirty = isNew ? true : draft !== null && draft !== saved.replaceAll("\r\n", "\n");
  const locked = !!q.data && (q.data.next_offset !== null || q.data.encoding !== "utf-8" || saved.includes("\ufffd"));
  const name = path.slice(path.lastIndexOf(sepOf(target)) + 1);
  const close = async () => {
    if (dirty && draft && !(await confirm({ title: t("Close without saving?"), text: t("Your changes to {name} are lost.", { name }), action: t("Close without saving"), danger: true }))) return;
    onClose();
  };
  const save = async () => {
    const content = windowsLines ? shown.replaceAll("\n", "\r\n") : shown;
    const r = await run(
      `${m}_write_file`,
      target.id,
      { path, content, ...(isNew ? {} : { overwrite: true, backup }) },
      { title: t("Replace {name}?", { name }), text: backup ? t("The old version is kept next to it as a backup.") : t("The old version is lost."), action: t("Save") },
      t("{name} is saved", { name }),
    );
    if (r) onClose();
  };
  return (
    <Dialog open onOpenChange={(o) => !o && void close()}>
      <DialogContent
        className="h-[min(90dvh,60rem)] max-h-none max-w-5xl"
        title={<span className="ltr">{name}</span>}
        description={<span className="ltr break-all">{path}</span>}
        onInteractOutside={(e) => e.preventDefault()}
        footer={
          <>
            {!isNew && !locked && can("operator") && (
              <label className="me-auto flex items-center gap-2 text-sm">
                <Switch checked={backup} onCheckedChange={setBackup} /> {t("Keep a backup of the old version")}
              </label>
            )}
            <Button variant="outline" onClick={() => void close()}>
              {t("Close")}
            </Button>
            {!locked && can("operator") && (
              <Button busy={!!busy} disabled={!dirty} onClick={save}>
                {t("Save")}
              </Button>
            )}
          </>
        }
      >
        {isNew ? (
          <CodeEditor className="h-full min-h-72" name={name} label={t("Contents of {name}", { name })} value={shown} onChange={setDraft} />
        ) : (
          <FromServer query={q}>
            {() => (
              <div className="flex h-full min-h-72 flex-col gap-3">
                {locked && <Notice tone="warning">{q.data!.next_offset !== null ? t("This file is too large to edit here. Its first part is shown.") : t("This file is not plain UTF-8 text, so it can only be looked at.")}</Notice>}
                <CodeEditor className="min-h-0 flex-1" name={name} label={t("Contents of {name}", { name })} value={shown} readOnly={locked || !can("operator")} onChange={setDraft} />
              </div>
            )}
          </FromServer>
        )}
      </DialogContent>
    </Dialog>
  );
}

function Properties({ target, path, onClose }: { target: Target; path: string; onClose: () => void }) {
  const { t } = useI18n();
  const q = useOp<Item>(`${target.manager}_file_info`, target.id, { path });
  const yes = (v: unknown) => (v ? t("Yes") : t("No"));
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="max-w-2xl" title={t("Properties")} description={<span className="ltr break-all">{path}</span>}>
        <FromServer query={q}>
          {(f) => (
            <Facts
              items={[
                [t("Name"), f.name],
                [t("Kind"), isDir(f) ? t("Folder") : f.kind === "link" ? t("Link") : f.kind === "file" ? t("File") : f.kind],
                [t("Size"), f.size === null || f.size === undefined ? null : `${bytes(f.size)} (${number(f.size)} B)`],
                [t("Changed"), f.modified && dateTime(f.modified)],
                [t("Created"), f.created && dateTime(f.created)],
                [t("Permissions"), f.mode && <span className="ltr font-mono text-[13px]">{`${f.mode} (${f.octal})`}</span>],
                [t("Owner"), f.owner ? [f.owner, f.group].filter(Boolean).join(":") : (f.uid !== undefined && f.uid !== null ? <span className="ltr">{`uid ${f.uid}, gid ${f.gid}`}</span> : null)],
                [t("Points to"), f.link_target && <span className="ltr">{f.link_target}</span>],
                [t("Hidden"), f.hidden === undefined ? null : yes(f.hidden)],
                [t("Read-only"), f.read_only === undefined ? null : yes(f.read_only)],
                [t("System file"), f.system === undefined ? null : yes(f.system)],
              ]}
            />
          )}
        </FromServer>
      </DialogContent>
    </Dialog>
  );
}

type AskName = { title: string; label: string; value: string; action: string; hint?: string; replace?: boolean; go: (v: string, replace: boolean) => Promise<unknown> };
function NameDialog({ ask, onClose }: { ask: AskName; onClose: () => void }) {
  const { t } = useI18n();
  const [v, setV] = useState(ask.value);
  const [replace, setReplace] = useState(false);
  const [busy, setBusy] = useState(false);
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent
        title={ask.title}
        footer={
          <Button type="submit" form="native-name" busy={busy} disabled={!v.trim() || (v === ask.value && !replace)}>
            {ask.action}
          </Button>
        }
      >
        <form
          id="native-name"
          className="space-y-2"
          onSubmit={async (e) => {
            e.preventDefault();
            setBusy(true);
            const ok = await ask.go(v, replace);
            setBusy(false);
            if (ok) onClose();
          }}
        >
          <Field label={ask.label} hint={ask.hint}>
            {(id) => <Input id={id} autoFocus value={v} className="ltr" spellCheck={false} onChange={(e) => setV(e.target.value)} />}
          </Field>
          {ask.replace && <Row label={t("Replace a file that is already there")}>{(id) => <Switch id={id} checked={replace} onCheckedChange={setReplace} />}</Row>}
        </form>
      </DialogContent>
    </Dialog>
  );
}

export function Transfers() {
  const { t } = useI18n();
  const all = useTransfers();
  if (!all.length) return null;
  return (
    <Card>
      <CardHeader title={t("Transfers")} className="pb-3">
        {all.some((x) => x.state !== "running") && (
          <Button size="sm" variant="ghost" onClick={forgetTransfers}>
            {t("Clear finished")}
          </Button>
        )}
      </CardHeader>
      <ul className="divide-y border-t">
        {all.map((x) => (
          <li key={x.id} className="flex flex-wrap items-center gap-x-4 gap-y-1 px-4 py-2.5 text-sm">
            {x.kind === "upload" ? <Upload className="size-4 text-muted-foreground" /> : <Download className="size-4 text-muted-foreground" />}
            <span className="min-w-0 flex-1 basis-40 truncate" dir="auto">
              {x.name} <span className="text-muted-foreground">· {x.machine}</span>
            </span>
            {x.state === "running" ? (
              <>
                <div className="w-40">
                  <Meter wide label={t("Progress of {name}", { name: x.name })} value={x.size ? Math.min(100, (x.done / x.size) * 100) : 0} />
                </div>
                <span className="text-xs text-muted-foreground tabular-nums">
                  {bytes(x.done)} / {bytes(x.size)}
                </span>
                <Button size="icon-sm" variant="ghost" aria-label={t("Cancel {name}", { name: x.name })} onClick={x.stop}>
                  <X />
                </Button>
              </>
            ) : (
              <>
                {x.error && <span className="basis-full text-[13px] text-destructive sm:basis-auto">{x.error}</span>}
                <Badge tone={x.state === "done" ? "good" : x.state === "failed" ? "bad" : "neutral"}>{x.state === "done" ? t("Done") : x.state === "failed" ? t("Failed") : t("Cancelled")}</Badge>
              </>
            )}
          </li>
        ))}
      </ul>
    </Card>
  );
}

function Drives({ target, onOpen }: { target: Target; onOpen: (p: string) => void }) {
  const { t } = useI18n();
  const q = useOp<{ drives: { name: string; kind: string; ready: boolean; label?: string; format?: string; total?: number; free?: number; available?: number }[]; allowed: string[] }>("windows_list_drives", target.id);
  return (
    <FromServer query={q}>
      {(d) => (
        <div className="grid gap-3 p-4 sm:grid-cols-2 lg:grid-cols-3">
          {d.drives.map((x) => {
            const free = x.available ?? x.free;
            return (
              <button key={x.name} type="button" disabled={!x.ready} onClick={() => onOpen(x.name)} className="rounded-lg border p-3 text-start outline-none hover:bg-muted/50 focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-50">
                <span className="flex items-center gap-2 font-medium">
                  <HardDrive className="size-4 text-muted-foreground" /> <span className="ltr">{x.name}</span> {x.label}
                </span>
                {x.total && free !== undefined ? (
                  <span className="mt-2 block space-y-1">
                    <Meter wide label={x.name} value={((x.total - free) / x.total) * 100} />
                    <span className="block text-xs text-muted-foreground">{t("{free} free of {total}", { free: bytes(free), total: bytes(x.total) })}</span>
                  </span>
                ) : (
                  <span className="mt-1 block text-xs text-muted-foreground">{x.ready ? x.kind : t("Not ready")}</span>
                )}
              </button>
            );
          })}
        </div>
      )}
    </FromServer>
  );
}

export function FileManager({ target }: { target: Target }) {
  const { t } = useI18n();
  const { can } = useSession();
  const win = target.manager === "windows";
  const m = target.manager;
  const sep = sepOf(target);
  const catalog = useCatalog().data;
  const confirm = useConfirm();
  const { run } = useRun(confirm);
  const [path, setPath] = useState<string | null>(target.config.default_dir || target.config.allowed_paths[0] || (win ? null : "~"));
  const [typed, setTyped] = useState<string | null>(null);
  const [hidden, setHidden] = useState(false);
  const [find, setFind] = useState("");
  const [searching, setSearching] = useState("");
  const [edit, setEdit] = useState<{ path: string; isNew?: boolean } | null>(null);
  const [info, setInfo] = useState("");
  const [ask, setAsk] = useState<AskName | null>(null);
  const [over, setOver] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const write = can("operator");

  const q = useInfiniteQuery<Listing, ApiError>({
    queryKey: ["op", "files", target.id, path, hidden],
    queryFn: ({ pageParam, signal }) => api("POST", "/native/run", { op: `${m}_list_directory`, params: { [idName[m]]: target.id, path, hidden, offset: pageParam, limit: 500 } }, signal),
    initialPageParam: 0,
    getNextPageParam: (d) => d.next_offset ?? undefined,
    enabled: path !== null,
    retry: false,
    refetchOnWindowFocus: false,
    placeholderData: keepPreviousData,
  });
  const found = useOp<{ entries: Item[]; more: boolean }>(`${m}_search_files`, searching && path !== null ? target.id : null, { path: q.data?.pages[0]?.path ?? path, name: searching });
  const here = q.data?.pages[0]?.path ?? path ?? "";
  const items = q.data?.pages.flatMap((p) => p.entries) ?? [];
  const open = (p: string | null) => {
    setPath(p);
    setSearching("");
    setFind("");
    setTyped(null);
  };
  const full = (x: Item) => x.path ?? join(here, x.name, sep);

  const send = async (files: File[]) => {
    const max = (catalog?.max_transfer_mb ?? 1024) * 1024 * 1024;
    for (const f of files) {
      if (f.size > max) {
        toast.error(t("{name} is larger than the limit of {size}", { name: f.name, size: bytes(max) }));
        continue;
      }
      const to = join(here, f.name, sep);
      const there = items.some((x) => (win ? x.name.toLowerCase() === f.name.toLowerCase() : x.name === f.name));
      const replace = () => confirm({ title: t("Replace {name}?", { name: f.name }), text: t("A file with this name is already there. It is kept as a backup next to the new one."), action: t("Replace"), danger: true });
      try {
        if (there) {
          if (await replace()) await upload(target, f, to, { overwrite: true, backup: true });
        } else await upload(target, f, to);
      } catch (e) {
        if (e instanceof ApiError && e.code === "exists" && (await replace())) await upload(target, f, to, { overwrite: true, backup: true }).catch((x) => toast.error(errorText(x)));
        else toast.error(errorText(e));
      }
    }
  };
  const get = (x: Item) => downloadFile(target, full(x), x.name, x.size ?? 0).catch((e) => toast.error(errorText(e)));
  const remove = async (x: Item) => {
    const r = await run(`${m}_${win ? "delete_file" : "delete"}`, target.id, { path: full(x), ...(isDir(x) && { recursive: true }) }, { title: t("Delete {name}?", { name: x.name }), text: isDir(x) ? t("The folder and everything in it are deleted for good.") : t("The file is deleted for good."), action: t("Delete") }, t("{name} is deleted", { name: x.name }));
    if (r) void q.refetch();
  };
  const change = (action: string, params: Record<string, unknown>, done: string, name = "") => run(win ? "windows_file_action" : `ssh_${action}`, target.id, win ? { action, ...params } : params, { title: t("Replace {name}?", { name }), text: t("The file that is there now is lost."), action: t("Replace") }, done);
  const rename = (x: Item) => setAsk({ title: t("Rename {name}", { name: x.name }), label: t("New name"), value: x.name, action: t("Rename"), go: (name) => change("rename", { path: full(x), name }, t("Renamed")) });
  const relocate = (x: Item, copy: boolean) =>
    setAsk({
      title: copy ? t("Copy {name}", { name: x.name }) : t("Move {name}", { name: x.name }),
      label: t("New full path"),
      value: full(x),
      action: copy ? t("Copy") : t("Move"),
      replace: copy && !isDir(x),
      go: (to, overwrite) => change(copy ? "copy" : "move", { path: full(x), to, ...(overwrite && { overwrite }) }, copy ? t("Copied") : t("Moved"), x.name),
    });

  const columns = (withFolder: boolean): Column<Item>[] => [
    {
      key: "name",
      label: t("Name"),
      sort: (x) => (isDir(x) ? "0" : "1") + x.name,
      cell: (x) => {
        const Icon = isDir(x) ? Folder : x.kind === "link" ? Link2 : /\.(txt|md|log|conf|cfg|ini|json|ya?ml|toml|sh|ps1|py|js|ts|xml|html?|css|env|service|sql|csv|bat|cmd)$/i.test(x.name) ? FileText : FileIcon;
        return (
          <button type="button" onClick={() => (isDir(x) || (x.kind === "link" && x.leads_to !== "file") ? open(full(x)) : setEdit({ path: full(x) }))} className="flex max-w-96 min-w-40 items-center gap-2.5 text-start outline-none hover:underline focus-visible:underline">
            <Icon className={cn("size-4 shrink-0", isDir(x) ? "text-primary" : "text-muted-foreground")} />
            <span className={cn("min-w-0", x.hidden && "text-muted-foreground")}>
              <span className="block truncate" dir="auto">
                {x.name}
              </span>
              {withFolder && <span className="ltr block truncate text-xs text-muted-foreground">{full(x)}</span>}
            </span>
          </button>
        );
      },
    },
    { key: "size", label: t("Size"), sort: (x) => (isDir(x) ? -1 : x.size), cell: (x) => <span className="whitespace-nowrap tabular-nums">{isDir(x) || x.size == null ? "–" : bytes(x.size)}</span> },
    { key: "modified", label: t("Changed"), className: "max-sm:hidden", sort: (x) => x.modified, cell: (x) => (x.modified ? <Time at={x.modified} /> : "–") },
    win
      ? { key: "flags", label: t("Attributes"), className: "max-md:hidden", cell: (x) => <span className="text-xs text-muted-foreground">{[x.hidden && t("Hidden"), x.read_only && t("Read-only"), x.system && t("System")].filter(Boolean).join(" · ")}</span> }
      : { key: "mode", label: t("Permissions"), className: "max-md:hidden", sort: (x) => x.octal, cell: (x) => <span className="ltr font-mono text-xs text-muted-foreground">{x.mode ?? "–"}</span> },
    {
      key: "do",
      label: t("Actions"),
      quiet: true,
      className: "w-12",
      cell: (x) => (
        <Menu>
          <MenuTrigger asChild>
            <Button variant="ghost" size="icon-sm" aria-label={t("Actions for {name}", { name: x.name })}>
              <Ellipsis />
            </Button>
          </MenuTrigger>
          <MenuContent>
            {!isDir(x) && (
              <>
                <MenuItem onSelect={() => setEdit({ path: full(x) })}>
                  <SquarePen /> {write ? t("Edit as text") : t("Show as text")}
                </MenuItem>
                <MenuItem onSelect={() => void get(x)}>
                  <Download /> {t("Download")}
                </MenuItem>
              </>
            )}
            <MenuItem onSelect={() => setInfo(full(x))}>
              <Info /> {t("Properties")}
            </MenuItem>
            {write && (
              <>
                <MenuSeparator />
                <MenuItem onSelect={() => rename(x)}>
                  <Pencil /> {t("Rename")}
                </MenuItem>
                <MenuItem onSelect={() => relocate(x, false)}>
                  <CornerDownRight /> {t("Move")}
                </MenuItem>
                <MenuItem onSelect={() => relocate(x, true)}>
                  <Copy /> {t("Copy")}
                </MenuItem>
                <MenuItem className="text-destructive" onSelect={() => void remove(x)}>
                  <Trash2 /> {t("Delete")}
                </MenuItem>
              </>
            )}
          </MenuContent>
        </Menu>
      ),
    },
  ];
  const up = path === null ? null : parent(here, sep);
  return (
    <div className="space-y-4">
      <Transfers />
      <Card
        className={cn(over && "ring-2 ring-ring")}
        onDragOver={(e) => {
          if (!write || path === null || !e.dataTransfer.types.includes("Files")) return;
          e.preventDefault();
          setOver(true);
        }}
        onDragLeave={() => setOver(false)}
        onDrop={(e) => {
          if (!over) return;
          e.preventDefault();
          setOver(false);
          void send([...e.dataTransfer.files]);
        }}
      >
        <div className="flex flex-wrap items-center gap-2 border-b p-3">
          <Tip text={t("Up one folder")}>
            <Button variant="outline" size="icon-sm" disabled={path === null || (!up && !win)} aria-label={t("Up one folder")} onClick={() => open(up)}>
              <ArrowUp />
            </Button>
          </Tip>
          {typed === null ? (
            <nav aria-label={t("Folder")} dir="ltr" className="flex min-w-0 flex-1 basis-60 items-center gap-0.5 overflow-x-auto text-sm">
              {win && (
                <button type="button" onClick={() => open(null)} className="rounded px-1.5 py-1 whitespace-nowrap outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring">
                  {t("Drives")}
                </button>
              )}
              {path !== null &&
                crumbs(here, sep).map(([label, to], i, all) => (
                  <span key={to} className="flex items-center gap-0.5">
                    {(i > 0 || win) && <span className="text-muted-foreground">{i === 1 && !win ? "" : "›"}</span>}
                    <button type="button" aria-current={i === all.length - 1 ? "page" : undefined} onClick={() => open(to)} className={cn("rounded px-1.5 py-1 whitespace-nowrap outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring", i === all.length - 1 && "font-medium")}>
                      {label}
                    </button>
                  </span>
                ))}
              <Button variant="ghost" size="icon-sm" className="ms-1" aria-label={t("Type a path")} onClick={() => setTyped(here)}>
                <Pencil className="size-3.5!" />
              </Button>
            </nav>
          ) : (
            <form
              className="flex min-w-0 flex-1 basis-60 gap-2"
              onSubmit={(e) => {
                e.preventDefault();
                if (typed.trim()) open(typed.trim());
              }}
            >
              <Input autoFocus value={typed} aria-label={t("Folder")} spellCheck={false} className="ltr h-8 font-mono text-[13px]" onChange={(e) => setTyped(e.target.value)} />
              <Button size="sm" type="submit">
                {t("Open")}
              </Button>
              <Button size="sm" variant="ghost" onClick={() => setTyped(null)}>
                {t("Cancel")}
              </Button>
            </form>
          )}
          <Button variant="ghost" size="icon-sm" busy={q.isFetching} disabled={path === null} aria-label={t("Refresh")} onClick={() => void q.refetch()}>
            {!q.isFetching && <RefreshCw />}
          </Button>
        </div>
        {target.config.allowed_paths.length > 0 && (
          <div className="flex flex-wrap items-center gap-2 border-b px-3 py-2 text-[13px]">
            <span className="text-muted-foreground">{t("Allowed folders")}</span>
            {target.config.allowed_paths.map((p) => (
              <button key={p} type="button" onClick={() => open(p)} className="ltr rounded-md bg-muted px-2 py-0.5 font-mono text-xs outline-none hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring">
                {p}
              </button>
            ))}
          </div>
        )}
        {path === null ? (
          <Drives target={target} onOpen={open} />
        ) : (
          <>
            <div className="flex flex-wrap items-center gap-2 p-3">
              <form
                className="relative w-full sm:w-64"
                onSubmit={(e) => {
                  e.preventDefault();
                  setSearching(find.trim());
                }}
              >
                <Search className="pointer-events-none absolute start-2.5 top-1/2 size-4 -translate-y-1/2 text-muted-foreground" />
                <Input type="search" value={find} placeholder={t("Search here and below, then Enter")} aria-label={t("Search files")} className="h-8 ps-8" onChange={(e) => (setFind(e.target.value), !e.target.value && setSearching(""))} />
              </form>
              <label className="flex items-center gap-2 text-[13px]">
                <Switch checked={hidden} onCheckedChange={setHidden} /> {t("Hidden files")}
              </label>
              {write && (
                <div className="ms-auto flex flex-wrap gap-2">
                  <Button size="sm" variant="outline" disabled={!q.data} onClick={() => setAsk({ title: t("New file"), label: t("Name"), value: "", action: t("Next"), go: async (n) => (setEdit({ path: join(here, n.trim(), sep), isNew: true }), true) })}>
                    <FilePlus2 /> {t("New file")}
                  </Button>
                  <Button size="sm" variant="outline" disabled={!q.data} onClick={() => setAsk({ title: t("New folder"), label: t("Name"), value: "", action: t("Create"), go: (n) => change("create_directory", { path: join(here, n.trim(), sep) }, t("Folder created")) })}>
                    <FolderPlus /> {t("New folder")}
                  </Button>
                  <Button size="sm" disabled={!q.data} onClick={() => input.current?.click()}>
                    <Upload /> {t("Upload")}
                  </Button>
                  <input
                    ref={input}
                    type="file"
                    multiple
                    className="hidden"
                    aria-label={t("Files to upload")}
                    onChange={(e) => {
                      const files = [...(e.target.files ?? [])];
                      e.target.value = "";
                      void send(files);
                    }}
                  />
                </div>
              )}
            </div>
            {searching ? (
              <>
                <p className="flex items-center gap-3 px-4 pb-2 text-sm">
                  {t('Results for "{text}"', { text: searching })}
                  <Button size="sm" variant="ghost" onClick={() => (setSearching(""), setFind(""))}>
                    {t("Back to the folder")}
                  </Button>
                </p>
                <FromServer query={found}>
                  {(d) => (
                    <>
                      <DataTable rows={d.entries} id={full} columns={columns(true)} empty={t("Nothing was found")} />
                      {d.more && <p className="border-t p-3 text-center text-[13px] text-muted-foreground">{t("There are more results. Search for a longer name.")}</p>}
                    </>
                  )}
                </FromServer>
              </>
            ) : (
              <FromServer query={{ data: q.isPlaceholderData || q.error ? undefined : q.data, error: q.error, refetch: q.refetch, isFetching: q.isFetching }}>
                {() => (
                  <>
                    <DataTable key={here} rows={items} id={(x) => x.name} first={["name", 1]} columns={columns(false)} empty={t("This folder is empty")} />
                    {q.hasNextPage && (
                      <div className="flex items-center justify-center gap-3 border-t p-3 text-sm text-muted-foreground">
                        {t("{shown} of {total} loaded", { shown: number(items.length), total: number(q.data!.pages[0]!.total) })}
                        <Button size="sm" variant="outline" busy={q.isFetchingNextPage} onClick={() => void q.fetchNextPage()}>
                          {t("Load more")}
                        </Button>
                      </div>
                    )}
                  </>
                )}
              </FromServer>
            )}
          </>
        )}
      </Card>
      {edit && <Editor key={edit.path} target={target} path={edit.path} isNew={edit.isNew} onClose={() => (setEdit(null), void q.refetch())} />}
      {info && <Properties target={target} path={info} onClose={() => setInfo("")} />}
      {ask && <NameDialog ask={ask} onClose={() => setAsk(null)} />}
    </div>
  );
}
