import { ArrowUp, File as FileIcon, Folder, RefreshCw, Upload, X } from "lucide-react";
import { useDeferredValue, useRef, useState } from "react";
import { toast } from "sonner";
import { SearchInput, Time, useConfirm } from "@/components/common";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { ApiError, errorText } from "@/lib/api";
import { bytes, number } from "@/lib/format";
import { mark, useI18n } from "@/lib/i18n";
import { type Target, useOp } from "@/lib/native";
import { useSession } from "@/lib/session";
import { downloadFile, upload, useTransfers } from "@/lib/transfers";
import { type Act, ActButtons, at, RowMenu, useActs } from "./ops";
import { DataTable } from "./data-table";
import { FromServer, Meter } from "./shared";

type Any = any;
const PAGE = 500;
/** The folders of a NAS, of its Drive, or of a datastore. Paths of a datastore look like `[name] folder/file`. */
export function Browser({
  target, root, op, list, folder, modified, acts = [], top, noUpload, noDownload, pathOf = (x) => x.path,
}: {
  target: Target;
  root: string;
  op: string;
  list: string;
  folder: (x: Any) => boolean;
  modified: string;
  acts?: Act[];
  /** Buttons for the folder that is open. */
  top?: (path: string) => Act[];
  noUpload?: boolean;
  noDownload?: boolean;
  pathOf?: (x: Any) => string;
}) {
  const { t } = useI18n();
  const { can } = useSession();
  const confirm = useConfirm();
  const [path, setPath] = useState(root);
  const [text, setText] = useState("");
  const [limit, setLimit] = useState(PAGE);
  const find = useDeferredValue(text.trim());
  const files = useRef<HTMLInputElement>(null);
  const q = useOp(op, target.id, { path, limit }, { keep: true });
  const use = useActs(target.id);
  const ds = root.startsWith("[");
  const join = (name: string) => (ds ? (path.endsWith("]") ? `${path} ${name}` : `${path}/${name}`) : path.endsWith("/") ? path + name : `${path}/${name}`);
  const up = () => {
    const cut = path.lastIndexOf("/");
    return ds ? (cut > 0 ? path.slice(0, cut) : path.slice(0, path.indexOf("]") + 1)) : cut > 0 ? path.slice(0, cut) : "/";
  };
  const go = (p: string) => (setPath(p), setText(""), setLimit(PAGE));
  const send = async (all: FileList | null) => {
    for (const f of all ?? []) {
      const to = join(f.name);
      try {
        try {
          await upload(target, f, to);
        } catch (e) {
          if (!(e instanceof ApiError && e.code === "exists")) throw e;
          if (!(await confirm({ title: t("Replace {name}?", { name: f.name }), text: t("There is a file of this name already."), action: t("Replace"), danger: true }))) continue;
          await upload(target, f, to, { overwrite: true });
        }
        toast.success(t("{name} is uploaded", { name: f.name }));
      } catch (e) {
        toast.error(errorText(e), { duration: 10_000 });
      }
    }
    if (files.current) files.current.value = "";
    void q.refetch();
  };
  const atTop = path === root;
  const load: Act = { label: mark("Download"), when: (r) => !folder(r), run: (r) => void downloadFile(target, pathOf(r), r.name, r.size ?? 0) };
  const mine = [...(noDownload ? [] : [load]), ...acts];
  return (
    <Card>
      <div className="flex flex-wrap items-center gap-2 p-4">
        <Button size="icon-sm" variant="outline" disabled={atTop} aria-label={t("Folder above")} onClick={() => go(up())}>
          <ArrowUp />
        </Button>
        <code className="ltr min-w-0 flex-1 truncate font-mono text-[13px]" title={path}>{path}</code>
        <SearchInput value={text} onChange={setText} placeholder={t("Search in this folder")} className="sm:w-52" />
        {can("operator") && !noUpload && (ds || path !== "/") && (
          <>
            <input ref={files} type="file" multiple className="sr-only" tabIndex={-1} aria-label={t("Files to upload")} onChange={(e) => void send(e.target.files)} />
            <Button size="sm" onClick={() => files.current?.click()}>
              <Upload /> {t("Upload")}
            </Button>
          </>
        )}
        {top && <ActButtons acts={top(path)} use={use} />}
        <Button size="icon-sm" variant="ghost" aria-label={t("Refresh")} busy={q.isFetching} onClick={() => void q.refetch()}>
          {!q.isFetching && <RefreshCw />}
        </Button>
      </div>
      <Running target={target} />
      <FromServer query={q}>
        {(d: Any) => {
          const all: Any[] = d[list] ?? [];
          return (
            <>
              <DataTable
                rows={all.filter((x) => !find || String(x.name).toLowerCase().includes(find.toLowerCase())).map((x) => ({ ...x, _dir: folder(x) }))}
                id={(x) => pathOf(x) ?? x.name}
                empty={find ? t("Nothing matches your search") : t("This folder is empty")}
                onPick={(x) => x._dir && go(pathOf(x))}
                columns={[
                  {
                    key: "name", label: t("Name"), sort: (x) => (x._dir ? "0" : "1") + x.name,
                    cell: (x) => x._dir ? (
                      <button type="button" className="flex min-w-40 items-center gap-2 rounded text-start font-medium outline-none hover:underline focus-visible:ring-2 focus-visible:ring-ring" onClick={() => go(pathOf(x))}>
                        <Folder className="size-4 shrink-0 text-[var(--series-1)]" /> <bdi className="break-all">{x.name}</bdi>
                      </button>
                    ) : (
                      <span className="flex min-w-40 items-center gap-2"><FileIcon className="size-4 shrink-0 text-muted-foreground" /> <bdi className="break-all">{x.name}</bdi></span>
                    ),
                  },
                  { key: "size", label: t("Size"), sort: (x) => x.size, cell: (x) => <span className="whitespace-nowrap tabular-nums">{x._dir || x.size == null ? "–" : bytes(x.size)}</span> },
                  { key: "at", label: t("Changed"), sort: (x) => at(x, modified), cell: (x) => (at(x, modified) ? <Time at={at(x, modified)} /> : "–") },
                  { key: "do", label: t("Actions"), quiet: true, cell: (x) => <RowMenu acts={mine} row={x} use={use} name={x.name} /> },
                ]}
              />
              {(d.next_offset != null || Number(d.total) > all.length) && limit < 1000 && (
                <div className="flex items-center justify-center gap-3 border-t p-3 text-sm text-muted-foreground">
                  {t("{shown} of {total} shown", { shown: number(all.length), total: number(d.total ?? all.length) })}
                  <Button size="sm" variant="outline" onClick={() => setLimit(1000)}>{t("Show more")}</Button>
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
function Running({ target }: { target: Target }) {
  const { t } = useI18n();
  const mine = useTransfers().filter((x) => x.machine === target.name && x.state === "running");
  return mine.map((x) => (
    <div key={x.id} className="flex items-center gap-3 border-t px-4 py-2 text-sm">
      <bdi className="min-w-0 flex-1 truncate">{x.name}</bdi>
      <Meter label={x.name} value={x.size ? (x.done / x.size) * 100 : null} />
      <Button size="icon-sm" variant="ghost" aria-label={t("Cancel")} onClick={x.stop}><X /></Button>
    </div>
  ));
}
