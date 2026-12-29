import { History } from "lucide-react";
import { useState } from "react";
import { Empty, SearchInput, Time } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Select } from "@/components/ui/controls";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import { Table, Td, Th } from "@/components/ui/table";
import { useApi } from "@/lib/api";
import { dateTime, ms } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import type { Entry, Manager } from "@/lib/native";
import { CodeBlock } from "@/components/common";
import { Facts, FromServer, TargetLink } from "./shared";

export function ResultBadge({ entry: e }: { entry: Entry }) {
  const { t } = useI18n();
  return <Badge tone={e.ok ? "good" : "bad"}>{e.ok ? t("Done") : e.exit_code ? t("Exit code {n}", { n: e.exit_code }) : t("Failed")}</Badge>;
}
/** The parameters on one line, without the server's id. A switch shows its name when it is on. */
function brief(params: string) {
  try {
    const shown = Object.entries(JSON.parse(params)).filter(([k, v]) => !/^(server|computer)_ids?$/.test(k) && v !== false);
    return shown
      .sort((a, b) => Number(a[1] === true) - Number(b[1] === true))
      .map(([k, v]) => (v === true ? k : typeof v === "string" ? v : JSON.stringify(v)))
      .join(" · ");
  } catch {
    return params;
  }
}

export function EntryRows({ entries, manager, noTarget }: { entries: Entry[]; manager: Manager; noTarget?: boolean }) {
  const { t } = useI18n();
  const [open, setOpen] = useState<Entry | null>(null);
  return (
    <>
      <Table>
        <thead>
          <tr>
            <Th>{t("Time")}</Th>
            {!noTarget && <Th>{manager === "ssh" ? t("Server") : t("Computer")}</Th>}
            <Th>{t("Operation")}</Th>
            <Th className="max-md:hidden">{t("App and user")}</Th>
            <Th className="max-md:hidden">{t("Duration")}</Th>
            <Th>{t("Result")}</Th>
          </tr>
        </thead>
        <tbody>
          {entries.map((e) => (
            <tr key={e.id} className="cursor-pointer hover:bg-muted/40" onClick={(x) => !(x.target as HTMLElement).closest("a") && setOpen(e)}>
              <Td>
                <button type="button" className="rounded text-start outline-none focus-visible:ring-2 focus-visible:ring-ring" onClick={() => setOpen(e)}>
                  <Time at={e.ts} />
                </button>
              </Td>
              {!noTarget && (
                <Td>
                  <TargetLink manager={manager} id={e.target_id} name={e.target} />
                </Td>
              )}
              <Td className="max-w-72 max-sm:max-w-40">
                <span className="ltr font-mono text-[13px] break-all">{e.op}</span>
                <span className="ltr block truncate text-xs text-muted-foreground">{brief(e.params)}</span>
              </Td>
              <Td className="whitespace-nowrap max-md:hidden">
                <span dir="auto">{e.client}</span> <span className="text-muted-foreground">({e.user})</span>
              </Td>
              <Td className="whitespace-nowrap tabular-nums max-md:hidden">{ms(e.duration_ms)}</Td>
              <Td>
                <ResultBadge entry={e} />
              </Td>
            </tr>
          ))}
        </tbody>
      </Table>
      {open && (
        <Dialog open onOpenChange={(o) => !o && setOpen(null)}>
          <DialogContent className="max-w-2xl" title={<span className="ltr font-mono">{open.op}</span>} description={dateTime(open.ts)}>
            <div className="space-y-4">
              <Facts
                items={[
                  [t("Server or computer"), open.target],
                  [t("App"), open.client],
                  [t("User"), open.user],
                  [t("Duration"), ms(open.duration_ms)],
                  [t("Exit code"), open.exit_code === null ? null : String(open.exit_code)],
                  [t("Approval"), open.approval || t("Not needed")],
                  [t("Result"), <ResultBadge entry={open} />],
                ]}
              />
              {open.error && <CodeBlock code={open.error} />}
              <div>
                <p className="mb-1 text-sm font-medium">{t("Parameters")}</p>
                <CodeBlock code={open.params} />
              </div>
              <p className="text-[13px] text-muted-foreground">{t("File contents and command output are never stored, and secrets are hidden.")}</p>
            </div>
          </DialogContent>
        </Dialog>
      )}
    </>
  );
}

export function Activity({ manager, target }: { manager: Manager; target?: string }) {
  const { t } = useI18n();
  const [text, setText] = useState("");
  const [result, setResult] = useState("");
  const [limit, setLimit] = useState(50);
  const q = useApi<{ entries: Entry[]; more: boolean }>(`/native/activity?manager=${manager}&target=${target ?? ""}&q=${encodeURIComponent(text)}&result=${result}&limit=${limit}`, { keep: true });
  return (
    <Card>
      <div className="flex flex-wrap items-center gap-2 p-4">
        <SearchInput value={text} onChange={setText} placeholder={t("Search the history")} />
        <Select
          aria-label={t("Result")}
          className="w-40"
          value={result}
          onChange={setResult}
          options={[
            { value: "", label: t("Any result") },
            { value: "ok", label: t("Done") },
            { value: "failed", label: t("Failed") },
          ]}
        />
      </div>
      <FromServer query={q}>
        {(d) =>
          d.entries.length ? (
            <>
              <EntryRows entries={d.entries} manager={manager} noTarget={!!target} />
              {d.more && limit < 200 && (
                <div className="flex justify-center border-t p-3">
                  <Button size="sm" variant="outline" busy={q.isFetching} onClick={() => setLimit(Math.min(200, limit + 50))}>
                    {t("Show more")}
                  </Button>
                </div>
              )}
              {d.more && limit >= 200 && <p className="border-t p-3 text-center text-[13px] text-muted-foreground">{t("The newest 200 are shown. Search to find older ones.")}</p>}
            </>
          ) : (
            <Empty icon={History} title={text || result ? t("Nothing matches your search") : t("Nothing was done yet")} />
          )
        }
      </FromServer>
    </Card>
  );
}
