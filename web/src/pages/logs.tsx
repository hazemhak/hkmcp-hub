import { ArrowDownToLine, Download, Pause, Play, ScrollText } from "lucide-react";
import { type ReactNode, useDeferredValue, useEffect, useRef, useState } from "react";
import { useInfiniteQuery } from "@tanstack/react-query";
import { useSearchParams } from "react-router";
import { Empty, Loaded, PageHeader, SearchInput } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Select, Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/controls";
import { Table, Td, Th } from "@/components/ui/table";
import { api } from "@/lib/api";
import { clock, dateTime, ms } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { actionText } from "@/lib/labels";
import { useSession } from "@/lib/session";
import { cn, download } from "@/lib/utils";

type Line = { id: number; ts: number; level: string; target: string; server?: string; message: string };
const order = ["ERROR", "WARN", "INFO", "DEBUG", "TRACE"];
const colors: Record<string, string> = { ERROR: "text-destructive", WARN: "text-warning", INFO: "text-muted-foreground", DEBUG: "text-muted-foreground/70" };

function Live() {
  const { t } = useI18n();
  const [lines, setLines] = useState<Line[]>([]);
  const [paused, setPaused] = useState(false);
  const [follow, setFollow] = useState(true);
  const [level, setLevel] = useState("INFO");
  const [text, setText] = useState("");
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (paused) return;
    let waiting: Line[] = [];
    const es = new EventSource("/api/v1/logs/stream");
    es.onmessage = (m) => waiting.push(JSON.parse(m.data));
    // Drawn a few times a second, so a burst of lines cannot freeze the page.
    const id = setInterval(() => {
      if (!waiting.length) return;
      const add = waiting;
      waiting = [];
      setLines((old) => {
        // A new stream starts with the lines the hub still remembers.
        const seen = new Set(old.map((l) => l.id));
        const restarted = add.some((l) => old.length > 0 && l.id < old[0]!.id);
        return restarted ? add : [...old, ...add.filter((l) => !seen.has(l.id))].slice(-2000);
      });
    }, 200);
    return () => {
      es.close();
      clearInterval(id);
    };
  }, [paused]);
  const needle = useDeferredValue(text.toLowerCase());
  const shown = lines.filter((l) => order.indexOf(l.level) <= order.indexOf(level) && (!needle || `${l.target} ${l.server ?? ""} ${l.message}`.toLowerCase().includes(needle)));
  useEffect(() => {
    if (follow && box.current) box.current.scrollTop = box.current.scrollHeight;
  });
  return (
    <>
      <div className="mb-3 flex flex-wrap items-center gap-2">
        <SearchInput value={text} onChange={setText} placeholder={t("Filter lines")} />
        <Select
          className="w-44"
          aria-label={t("Level")}
          value={level}
          onChange={setLevel}
          options={[
            { value: "ERROR", label: t("Errors") },
            { value: "WARN", label: t("Warnings and up") },
            { value: "INFO", label: t("Information and up") },
            { value: "DEBUG", label: t("Everything") },
          ]}
        />
        <Button variant="outline" onClick={() => setPaused(!paused)}>
          {paused ? <Play className="rtl:-scale-x-100" /> : <Pause />} {paused ? t("Continue") : t("Pause")}
        </Button>
        <Button variant="outline" aria-pressed={follow} className={cn(follow && "border-primary bg-accent text-accent-foreground")} onClick={() => setFollow(!follow)}>
          <ArrowDownToLine /> {t("Follow")}
        </Button>
        <Button
          variant="outline"
          onClick={() => download("hkmcp-hub.log", shown.map((l) => `${new Date(l.ts).toISOString()} ${l.level} ${l.target}${l.server ? ` [${l.server}]` : ""} ${l.message}`).join("\n"), "text/plain")}
        >
          <Download /> {t("Download")}
        </Button>
      </div>
      <Card>
        <div
          ref={box}
          dir="ltr"
          tabIndex={0}
          role="log"
          aria-label={t("Live Logs")}
          onScroll={(e) => {
            const b = e.currentTarget;
            const end = b.scrollHeight - b.scrollTop - b.clientHeight < 30;
            if (end !== follow) setFollow(end);
          }}
          className="h-[62vh] overflow-auto p-3 font-mono text-[12.5px] leading-relaxed outline-none focus-visible:ring-2 focus-visible:ring-ring"
        >
          {shown.map((l) => (
            <div key={l.id} className="flex gap-3">
              <span className="shrink-0 text-muted-foreground tabular-nums">{clock(l.ts, true)}</span>
              <span className={cn("w-11 shrink-0 font-medium", colors[l.level])}>{l.level}</span>
              <span className="min-w-0 break-words whitespace-pre-wrap">
                <span className="text-muted-foreground">{l.server ? `[${l.server}] ` : `${l.target.replace("hub::", "")} `}</span>
                {l.message}
              </span>
            </div>
          ))}
          {!shown.length && <p className="text-muted-foreground">{t("No lines yet")}</p>}
        </div>
      </Card>
      <p className="mt-2 text-[13px] text-muted-foreground">{t("Credentials are removed before a line is written. How much is logged is set in Settings, Logs.")}</p>
    </>
  );
}

function History({ path, head, row, filters }: { path: string; head: ReactNode; row: (r: any) => ReactNode; filters?: ReactNode }) {
  const { t } = useI18n();
  const [params, setParams] = useSearchParams();
  const [text, setText] = useState("");
  const q = useDeferredValue(text);
  const failed = params.get("failed") === "1";
  const list = useInfiniteQuery({
    queryKey: [path, q, failed],
    initialPageParam: "",
    queryFn: ({ pageParam, signal }) => api<any[]>("GET", `${path}?q=${encodeURIComponent(q)}&failed=${failed}${pageParam}`, undefined, signal),
    getNextPageParam: (last) => (last.length === 100 ? `&before=${last[99].id}` : undefined),
    placeholderData: (old) => old,
  });
  const rows = list.data?.pages.flat();
  return (
    <>
      <div className="mb-3 flex flex-wrap items-center gap-2">
        <SearchInput value={text} onChange={setText} placeholder={t("Search")} />
        <Select
          className="w-40"
          aria-label={t("Result")}
          value={failed ? "1" : ""}
          onChange={(v) => {
            const n = new URLSearchParams(params);
            if (v) n.set("failed", v);
            else n.delete("failed");
            setParams(n, { replace: true });
          }}
          options={[
            { value: "", label: t("All results") },
            { value: "1", label: t("Only failed") },
          ]}
        />
        {filters}
        <Button variant="outline" onClick={() => list.refetch()} busy={list.isRefetching}>
          {t("Refresh")}
        </Button>
      </div>
      <Card>
        <Loaded query={{ data: rows, error: list.error, refetch: list.refetch }}>
          {(rows) =>
            rows.length ? (
              <Table>
                <thead>
                  <tr>{head}</tr>
                </thead>
                <tbody>{rows.map(row)}</tbody>
              </Table>
            ) : (
              <Empty icon={ScrollText} title={t("Nothing here")} />
            )
          }
        </Loaded>
        {list.hasNextPage && (
          <div className="border-t p-3 text-center">
            <Button size="sm" variant="outline" busy={list.isFetchingNextPage} onClick={() => list.fetchNextPage()}>
              {t("Show older")}
            </Button>
          </div>
        )}
      </Card>
    </>
  );
}

function Outcome({ ok }: { ok: boolean }) {
  const { t } = useI18n();
  return <Badge tone={ok ? "good" : "bad"}>{ok ? t("Succeeded") : t("Failed")}</Badge>;
}

export function Logs() {
  const { t } = useI18n();
  const { can } = useSession();
  const [params, setParams] = useSearchParams();
  const tab = params.get("tab") ?? (can("operator") ? "live" : "requests");
  return (
    <>
      <PageHeader title={t("Live Logs")} />
      <Tabs value={tab} onValueChange={(v) => setParams({ tab: v })}>
        <TabsList className="mb-4">
          {can("operator") && <TabsTrigger value="live">{t("Live")}</TabsTrigger>}
          <TabsTrigger value="requests">{t("MCP requests")}</TabsTrigger>
          {can("admin") && <TabsTrigger value="audit">{t("Audit log")}</TabsTrigger>}
        </TabsList>
        {can("operator") && (
          <TabsContent value="live">
            <Live />
          </TabsContent>
        )}
        <TabsContent value="requests">
          <History
            path="/requests"
            head={
              <>
                <Th>{t("Time")}</Th>
                <Th>{t("Request")}</Th>
                <Th className="max-lg:hidden">{t("User")}</Th>
                <Th className="max-lg:hidden">{t("Endpoint")}</Th>
                <Th>{t("Duration")}</Th>
                <Th>{t("Result")}</Th>
              </>
            }
            row={(r) => (
              <tr key={r.id}>
                <Td className="whitespace-nowrap tabular-nums">{dateTime(r.ts)}</Td>
                <Td className="max-w-96">
                  <p className="ltr font-mono text-[13px] rtl:text-right">{r.tool ?? r.method}</p>
                  <p className="truncate text-[13px] text-muted-foreground">{r.server}</p>
                  {r.error && <p className="line-clamp-2 text-[13px] text-destructive">{r.error}</p>}
                </Td>
                <Td className="max-lg:hidden">
                  {r.username}
                  <p className="text-[13px] text-muted-foreground">{r.client ?? r.credential}</p>
                </Td>
                <Td className="ltr font-mono text-[13px] max-lg:hidden">/{r.group_slug}</Td>
                <Td className="whitespace-nowrap tabular-nums">
                  {ms(r.duration_us / 1000)}
                  <p className="text-[13px] text-muted-foreground">{t("hub {v}", { v: ms(Math.max(0, r.duration_us - r.upstream_us) / 1000) })}</p>
                </Td>
                <Td>
                  <Outcome ok={r.ok} />
                </Td>
              </tr>
            )}
          />
        </TabsContent>
        {can("admin") && (
          <TabsContent value="audit">
            <History
              path="/audit"
              head={
                <>
                  <Th>{t("Time")}</Th>
                  <Th>{t("Who")}</Th>
                  <Th>{t("What")}</Th>
                  <Th className="max-md:hidden">{t("Address")}</Th>
                  <Th>{t("Result")}</Th>
                </>
              }
              row={(r) => (
                <tr key={r.id}>
                  <Td className="whitespace-nowrap tabular-nums">{dateTime(r.ts)}</Td>
                  <Td>{r.user ?? t("Hub")}</Td>
                  <Td className="max-w-lg">
                    {actionText(r.action)}
                    <p className="text-[13px] break-words text-muted-foreground">{r.detail}</p>
                  </Td>
                  <Td className="ltr max-md:hidden">{r.ip ?? "–"}</Td>
                  <Td>
                    <Outcome ok={r.ok} />
                  </Td>
                </tr>
              )}
            />
          </TabsContent>
        )}
      </Tabs>
    </>
  );
}
