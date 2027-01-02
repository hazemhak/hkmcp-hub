import { useState } from "react";
import { SearchInput } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Checkbox, Select } from "@/components/ui/controls";
import { useI18n } from "@/lib/i18n";
import { categoryNames, includes, inRule, type Manager, type Op, type Profile, profiles, type Rule, useCatalog, web } from "@/lib/native";
import { FullControlWarning } from "./full-control";

const without = (list: string[], names: string[]) => list.filter((x) => !names.includes(x));
/** Replaces "the whole category" by its operations, so that one of them can be changed. */
const spread = (list: string[], ops: Op[]) => [...new Set(list.flatMap((x) => (x.startsWith("category:") ? ops.filter((o) => `category:${o.category}` === x).map((o) => o.name) : [x])))];


/**
 * Chooses what clients may do. `kind` says whose rule it is: a server or group can also decide about approvals,
 * while a client's rule only takes away from what servers allow.
 */
export function RuleEditor({ manager, value, onChange, kind, inherited, full }: { manager?: Manager; value: Rule; onChange: (r: Rule) => void; kind: "target" | "group" | "client"; inherited?: Profile | null; /** Offers "Full control" beside the profiles. It is saved by its own request. */ full?: { name: string; on: boolean; set: (on: boolean) => void } }) {
  const { t } = useI18n();
  const catalog = useCatalog().data;
  const [find, setFind] = useState("");
  const [asking, setAsking] = useState(false);
  if (!catalog) return null;
  const ops = catalog.ops.filter((o) => !manager || o.manager === manager);
  const profile: Profile | null = value.profile ?? (kind === "client" ? null : (inherited ?? "monitoring"));
  const custom = profile === "custom";
  const inProfile = (o: Op) => profile === null || (custom ? inRule(value.ops, o) : includes(profile, value.ops, o));
  const allowed = (o: Op) => inProfile(o) && !inRule(value.deny, o);
  const locked = (o: Op) => !custom && !inProfile(o);
  const set = (list: Op[], on: boolean) => {
    const names = list.filter((o) => !locked(o)).map((o) => o.name);
    const deny = without(spread(value.deny, catalog.ops), names);
    if (custom) onChange({ ...value, deny, ops: on ? [...new Set([...spread(value.ops, catalog.ops), ...names])] : without(spread(value.ops, catalog.ops), names) });
    else onChange({ ...value, deny: on ? deny : [...deny, ...names] });
  };
  const ask = (o: Op) => (inRule(value.approve, o) ? "ask" : inRule(value.auto, o) ? "auto" : "");
  const setAsk = (o: Op, v: string) => {
    const approve = without(spread(value.approve, catalog.ops), [o.name]);
    const auto = without(spread(value.auto, catalog.ops), [o.name]);
    onChange({ ...value, approve: v === "ask" ? [...approve, o.name] : approve, auto: v === "auto" ? [...auto, o.name] : auto });
  };
  const hints = { monitoring: t("Look only: status, processes, services, logs and events. No commands, no files and no changes."), operator: t("Monitoring, plus files in the allowed folders, allowed services and programs, and prepared commands."), administrator: t("Everything the account on the server can do, including any command. Risky steps still wait for your approval."), custom: t("Only what you tick below.") };
  if (manager && web(manager)) {
    hints.monitoring = t("Look only: status, lists and logs. No files and no changes.");
    hints.operator = t("Monitoring, plus files in the allowed folders and everyday work such as starting and stopping.");
    hints.administrator = t("Everything the account on the device can do. Risky steps still wait for your approval.");
  }
  const none = kind === "client" ? t("No extra limit") : kind === "group" ? t("None (Monitoring)") : inherited ? t("From the group ({profile})", { profile: t(profiles[inherited]) }) : t("From the group, or Monitoring");
  const text = find.toLowerCase();
  return (
    <div className="space-y-4">
      <div className="space-y-1.5">
        <Select
          aria-label={t("Permission profile")}
          className="max-w-xs"
          value={full?.on ? "full_control" : (value.profile ?? "")}
          onChange={(v) => {
            if (v === "full_control") return setAsking(!full?.on);
            full?.set(false);
            onChange({ ...value, profile: (v || null) as Profile | null, ops: v === "custom" && !value.ops.length && profile && profile !== "custom" ? ops.filter((o) => includes(profile, [], o)).map((o) => o.name) : v === "custom" ? value.ops : [] });
          }}
          options={[{ value: "", label: none }, ...(Object.keys(profiles) as Profile[]).map((p) => ({ value: p, label: t(profiles[p]) })), ...(full ? [{ value: "full_control", label: t("Full control") }] : [])]}
        />
        {full?.on ? <p className="text-[13px] text-destructive">{t("Apps do everything here without asking you. The other permissions do not limit them.")}</p> : profile && <p className="text-[13px] text-muted-foreground">{hints[profile]}</p>}
      </div>
      {asking && full && manager && (
        <FullControlWarning
          manager={manager}
          name={full.name}
          onClose={() => setAsking(false)}
          onYes={() => {
            full.set(true);
            setAsking(false);
          }}
        />
      )}
      {!full?.on && <>
      <SearchInput value={find} onChange={setFind} placeholder={t("Find a permission")} />
      <div className="space-y-3">
        {catalog.categories.map((c) => {
          const all = ops.filter((o) => o.category === c && (!text || o.name.includes(text) || o.help.toLowerCase().includes(text)));
          if (!all.length) return null;
          const on = all.filter(allowed).length;
          return (
            <details key={c} className="rounded-lg border" open={!!text || undefined}>
              <summary className="flex cursor-pointer items-center gap-3 px-3 py-2.5 text-sm font-medium">
                <Checkbox
                  aria-label={t("All of {name}", { name: t(categoryNames[c]!) })}
                  checked={on === 0 ? false : on === all.length ? true : "indeterminate"}
                  disabled={all.every(locked)}
                  onClick={(e) => e.stopPropagation()}
                  onCheckedChange={() => set(all, on < all.filter((o) => !locked(o)).length)}
                />
                <span className="flex-1">{t(categoryNames[c]!)}</span>
                <span className="text-xs font-normal text-muted-foreground tabular-nums">
                  {on} / {all.length}
                </span>
              </summary>
              <ul className="divide-y border-t">
                {all.map((o) => (
                  <li key={o.name} className="flex flex-wrap items-start gap-x-3 gap-y-2 px-3 py-2">
                    <label className="flex min-w-0 flex-1 basis-60 items-start gap-3 text-sm">
                      <Checkbox className="mt-0.5" checked={allowed(o)} disabled={locked(o)} onCheckedChange={(v) => set([o], v === true)} />
                      <span className="min-w-0">
                        <span className="ltr font-mono text-[13px] break-all">{o.name}</span>
                        <span className="block text-[13px] text-muted-foreground" dir="auto">
                          {o.help}
                        </span>
                      </span>
                    </label>
                    {kind !== "client" &&
                      allowed(o) &&
                      (o.approval === "always" ? (
                        <Badge tone="warning">{t("Always asks first")}</Badge>
                      ) : (
                        <Select
                          aria-label={t("Approval for {name}", { name: o.name })}
                          className="h-8 w-44 text-[13px]"
                          value={ask(o)}
                          onChange={(v) => setAsk(o, v)}
                          options={[
                            { value: "", label: o.approval === "yes" ? t("Asks first") : o.approval === "overwrite" ? t("Asks before replacing") : t("Runs at once") },
                            ...(o.approval === "yes" ? [] : [{ value: "ask", label: t("Always ask first") }]),
                            ...(o.approval === "no" ? [] : [{ value: "auto", label: t("Never ask") }]),
                          ]}
                        />
                      ))}
                  </li>
                ))}
              </ul>
            </details>
          );
        })}
      </div>
      </>}
    </div>
  );
}
