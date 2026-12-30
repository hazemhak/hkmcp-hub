import { Gauge } from "lucide-react";
import { Empty, Time } from "@/components/common";
import { Facts, FromServer } from "@/components/native/shared";
import { Badge } from "@/components/ui/badge";
import { Card, CardHeader } from "@/components/ui/card";
import { Table, Td, Th } from "@/components/ui/table";
import { useApi } from "@/lib/api";
import type { Computer } from "@/lib/computer";
import { bytes, ms, number } from "@/lib/format";
import { mark, useI18n } from "@/lib/i18n";

type Spread = { n: number; p50: number; p95: number; max: number } | null;
type Key = "input" | "find_cached" | "find" | "capture" | "encode" | "execution" | "waiting" | "around";
type Measured = Record<Key, Spread> & { latency_ms: number | null; recent: { at: number; what: string; hub_us: number; times: { total: number; wait: number; capture: number; encode: number } }[] };
const rows: { key: Key; label: string; hint?: string; goal?: number }[] = [
  { key: "input", label: mark("One mouse or keyboard event"), goal: 5 },
  { key: "find_cached", label: mark("Finding a known element"), goal: 10 },
  { key: "find", label: mark("Finding a new element") },
  { key: "capture", label: mark("Taking a picture of the screen"), goal: 20 },
  { key: "encode", label: mark("Compressing the picture"), goal: 30 },
  { key: "execution", label: mark("A whole request on the computer"), hint: mark("With the time that programs need to react") },
  { key: "waiting", label: mark("Waiting inside a request"), hint: mark("For programs, windows and pages") },
  { key: "around", label: mark("Added by the network and the hub") },
];

export function Performance({ computer: c }: { computer: Computer }) {
  const { t } = useI18n();
  const q = useApi<Measured>(`/computers/${c.id}/performance`, { every: 5000 });
  return (
    <FromServer query={q}>
      {(d) => (
        <div className="space-y-4">
          <Card className="p-4">
            <Facts
              items={[
                [t("Delay to this computer"), ms(c.online ? d.latency_ms : null)],
                [t("Processor used by the agent"), c.online && c.status ? `${number(c.status.agent_cpu, 1)}%` : "–"],
                [t("Memory used by the agent"), c.online && c.status ? bytes(c.status.agent_memory) : "–"],
              ]}
            />
          </Card>
          <Card>
            <CardHeader className="pb-3" title={t("Measured times")} hint={t("Of the last requests since the hub started. The time that the AI itself thinks is not part of any of them.")} />
            {d.recent.length ? (
              <Table>
                <thead>
                  <tr>
                    <Th>{t("What")}</Th>
                    <Th>{t("Usual")}</Th>
                    <Th>{t("95% are under")}</Th>
                    <Th className="max-sm:hidden">{t("Slowest")}</Th>
                    <Th>{t("Goal")}</Th>
                  </tr>
                </thead>
                <tbody>
                  {rows.map((r) => {
                    const v = d[r.key];
                    return (
                      <tr key={r.key}>
                        <Td>
                          {t(r.label)}
                          {r.hint && <span className="block text-xs text-muted-foreground">{t(r.hint)}</span>}
                        </Td>
                        <Td className="tabular-nums">{ms(v?.p50)}</Td>
                        <Td className="tabular-nums">{ms(v?.p95)}</Td>
                        <Td className="tabular-nums max-sm:hidden">{ms(v?.max)}</Td>
                        <Td>{r.goal ? <Badge tone={!v ? "neutral" : v.p50 < r.goal ? "good" : "warning"}>{!v ? t("under {t}", { t: ms(r.goal) }) : v.p50 < r.goal ? t("Met: under {t}", { t: ms(r.goal) }) : t("Missed: under {t}", { t: ms(r.goal) })}</Badge> : "–"}</Td>
                      </tr>
                    );
                  })}
                </tbody>
              </Table>
            ) : (
              <Empty icon={Gauge} title={t("Nothing was measured yet")}>
                <p>{t("Times appear here once an AI app has used this computer.")}</p>
              </Empty>
            )}
          </Card>
          {!!d.recent.length && (
            <Card>
              <CardHeader className="pb-3" title={t("Last requests")} />
              <Table>
                <thead>
                  <tr>
                    <Th>{t("Time")}</Th>
                    <Th>{t("Operation")}</Th>
                    <Th>{t("In all")}</Th>
                    <Th>{t("On the computer")}</Th>
                    <Th className="max-sm:hidden">{t("Waiting")}</Th>
                  </tr>
                </thead>
                <tbody>
                  {d.recent.slice(0, 20).map((m, i) => (
                    <tr key={i}>
                      <Td>
                        <Time at={m.at} />
                      </Td>
                      <Td className="ltr font-mono text-[13px]">{m.what}</Td>
                      <Td className="tabular-nums">{ms(m.hub_us / 1000)}</Td>
                      <Td className="tabular-nums">{ms(m.times.total / 1000)}</Td>
                      <Td className="tabular-nums max-sm:hidden">{ms(m.times.wait / 1000)}</Td>
                    </tr>
                  ))}
                </tbody>
              </Table>
            </Card>
          )}
        </div>
      )}
    </FromServer>
  );
}
