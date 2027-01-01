import { Link } from "react-router";
import { useState } from "react";
import { Loaded, SearchInput } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Checkbox, Select } from "@/components/ui/controls";
import { mark, useI18n } from "@/lib/i18n";
import { categoryNames, managerNames, type Owner, useCatalog } from "@/lib/native";
import { cn } from "@/lib/utils";
import { modeNames, SaveBar, useSettings } from "./settings";

const hints: Record<string, string> = {
  compact: mark("A few grouped tools with an action to choose. Best for most AI apps, because a long list of tools costs them attention."),
  full: mark("One tool for every operation."),
  both: mark("Grouped and single tools together. For apps that still use the other names."),
  custom: mark("Only the tools that you choose below."),
};
type Exposure = { mode: string; picked: string[] };

function Option({ on, label, hint, badge, onPick }: { on: boolean; label: string; hint?: string; badge?: string; onPick: () => void }) {
  return (
    <button type="button" role="radio" aria-checked={on} onClick={onPick} className={cn("flex w-full items-start gap-3 rounded-lg border p-3 text-start text-sm outline-none hover:bg-muted/50 focus-visible:ring-2 focus-visible:ring-ring", on && "border-primary bg-accent")}>
      <span className={cn("mt-0.5 grid size-4 shrink-0 place-items-center rounded-full border border-input bg-card", on && "border-primary")}>{on && <span className="size-2 rounded-full bg-primary" />}</span>
      <span>
        <span className="flex flex-wrap items-center gap-2 font-medium">{label} {badge && <Badge>{badge}</Badge>}</span>
        {hint && <span className="text-[13px] text-muted-foreground">{hint}</span>}
      </span>
    </button>
  );
}

/** How one service shows its tools to AI apps. */
export function ToolModes({ service }: { service: Owner }) {
  const { t } = useI18n();
  const s = useSettings("tools");
  const catalog = useCatalog().data;
  const now: Exposure = s.v[service] ?? { mode: "default", picked: [] };
  const grouped = catalog?.grouped[service] ?? [];
  const single = catalog?.single[service] ?? [];
  const set = (p: Partial<Exposure>) => s.set({ [service]: { ...now, ...p } });
  // The single tools of Computer Use come on top of the grouped ones.
  const count: Record<string, number> = { compact: grouped.length, full: single.length + (service === "computer" ? grouped.length : 0) };
  const wide = s.v.mode ?? "compact";
  return (
    <Loaded query={s.q}>
      {() => (
        <>
          <Card className="p-4">
            <h2 className="text-sm font-semibold">{t("Which tools AI apps see")}</h2>
            <p className="mt-0.5 mb-3 text-[13px] text-muted-foreground">{t("Permissions and approvals are the same in every mode. Connected apps are told about a change, without a restart.")}</p>
            <div role="radiogroup" aria-label={t("Which tools AI apps see")} className="space-y-2">
              <Option on={now.mode === "default"} label={t("As set for all services")} badge={t(modeNames[wide]!)} onPick={() => set({ mode: "default" })} />
              {["compact", "full", "custom", "both"].map((m) => <Option key={m} on={now.mode === m} label={t(modeNames[m]!)} hint={t(hints[m]!)} badge={count[m] ? t("{n} tools", { n: count[m] }) : undefined} onPick={() => set({ mode: m, ...(m === "custom" && !now.picked.length && { picked: grouped }) })} />)}
            </div>
            <div className="mt-4 flex flex-wrap items-center gap-3 border-t pt-4 text-sm">
              <span>{t("For all services without a mode of their own:")}</span>
              <Select aria-label={t("Mode for all services")} className="w-44" value={wide} onChange={(mode) => s.set({ mode })} options={["compact", "full", "both"].map((m) => ({ value: m, label: t(modeNames[m]!) }))} />
            </div>
          </Card>
          {now.mode === "custom" && <Picker service={service} picked={now.picked} grouped={grouped} single={single} onChange={(picked) => set({ picked })} />}
          <SaveBar s={s} keys={[service]} />
        </>
      )}
    </Loaded>
  );
}

function Picker({ service, picked, grouped, single, onChange }: { service: Owner; picked: string[]; grouped: string[]; single: string[]; onChange: (v: string[]) => void }) {
  const { t } = useI18n();
  const [text, setText] = useState("");
  const ops = useCatalog().data?.ops ?? [];
  const find = text.trim().toLowerCase();
  const help = (n: string) => ops.find((o) => o.name === n)?.help ?? "";
  const kind = (n: string) => ops.find((o) => o.name === n)?.category ?? "other";
  const groups: [string, string[]][] = [[t("Grouped tools"), grouped], ...[...new Set(single.map(kind))].map((k): [string, string[]] => [categoryNames[k] ? t(categoryNames[k]!) : t("Single tools"), single.filter((n) => kind(n) === k)])];
  const set = (names: string[], on: boolean) => onChange(on ? [...new Set([...picked, ...names])] : picked.filter((x) => !names.includes(x)));
  const gone = picked.filter((x) => !grouped.includes(x) && !single.includes(x));
  return (
    <Card className="p-4">
      <div className="mb-3 flex flex-wrap items-center justify-between gap-2">
        <h2 className="text-sm font-semibold">{t("Tools of {name}", { name: t(managerNames[service]) })} <Badge>{t("{n} chosen tools", { n: picked.length - gone.length })}</Badge></h2>
        <SearchInput value={text} onChange={setText} placeholder={t("Search")} className="sm:w-52" />
      </div>
      <div className="max-h-[32rem] space-y-4 overflow-y-auto">
        {groups.map(([label, names]) => {
          const shown = names.filter((n) => !find || `${n} ${help(n)}`.toLowerCase().includes(find));
          if (!shown.length) return null;
          const all = shown.every((n) => picked.includes(n));
          return (
            <section key={label}>
              <div className="flex items-center justify-between gap-2 border-b pb-1">
                <h3 className="text-[13px] font-medium text-muted-foreground">{label}</h3>
                <Button size="sm" variant="ghost" onClick={() => set(shown, !all)}>{all ? t("None of them") : t("All of them")}</Button>
              </div>
              <ul>
                {shown.map((n) => (
                  <li key={n}>
                    <label className="flex cursor-pointer items-start gap-3 rounded px-1 py-1.5 text-sm hover:bg-muted/50">
                      <Checkbox className="mt-0.5" checked={picked.includes(n)} onCheckedChange={(v) => set([n], v === true)} />
                      <span className="min-w-0"><code className="ltr font-mono text-[13px] break-all">{n}</code>{help(n) && <span dir="auto" className="block text-xs text-muted-foreground">{help(n)}</span>}</span>
                    </label>
                  </li>
                ))}
              </ul>
            </section>
          );
        })}
      </div>
      <p className="mt-3 text-[13px] text-muted-foreground">{t("This only chooses what apps see. What they may do is decided by the permissions of each device:")} <Link className="underline underline-offset-4" to="/devices">{t("Device Access")}</Link></p>
    </Card>
  );
}
