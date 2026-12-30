import { useState } from "react";
import { Field, Loaded, Row } from "@/components/common";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Switch } from "@/components/ui/controls";
import { Input } from "@/components/ui/input";
import { api, type Settings, useAction, useApi } from "@/lib/api";
import { mark, useI18n } from "@/lib/i18n";

type State = { settings: Settings; defaults: Settings };
const numbers: { key: string; label: string; min: number; max: number; hint?: string }[] = [
  { key: "execute_timeout_secs", label: mark("Time limit of one request (seconds)"), min: 5, max: 3600, hint: mark("Work that takes longer is ended.") },
  { key: "queue_secs", label: mark("Wait for a busy computer (seconds)"), min: 0, max: 600, hint: mark("Requests for the same computer run one after the other.") },
  { key: "shot_side", label: mark("Longest side of a screenshot (pixels)"), min: 320, max: 7680, hint: mark("For AI apps. Larger pictures cost them more.") },
  { key: "shot_quality", label: mark("Quality of a screenshot (percent)"), min: 20, max: 100 },
  { key: "pairing_minutes", label: mark("A code to add a computer is valid for (minutes)"), min: 1, max: 60 },
];

export function ComputerSettings() {
  const { t } = useI18n();
  const q = useApi<State>("/settings");
  const { run, busy } = useAction();
  const [draft, setDraft] = useState<Record<string, any>>({});
  const now = q.data?.settings.computer ?? {};
  const v = { ...now, ...draft };
  const dirty = Object.entries(draft).some(([k, x]) => x !== now[k]);
  const save = async () => {
    const ok = await run(async () => {
      // The rest comes fresh from the hub, so an old page cannot undo somebody else's change.
      const s = await api<State>("GET", "/settings");
      await api("PUT", "/settings", { settings: { ...s.settings, computer: { ...s.settings.computer, ...draft } } });
      return true;
    }, t("Saved and in use"));
    if (ok) setDraft({});
  };
  return (
    <Loaded query={q}>
      {(d) => (
        <div className="max-w-3xl space-y-4">
          <Card className="p-4">
            <Row label={t("Advanced Mode")} hint={t("Also shows AI apps a tool for each common action. Seven tools do the same work and cost less attention, so most apps are better without it.")}>
              {(id) => <Switch id={id} checked={!!v.advanced_tools} onCheckedChange={(advanced_tools) => setDraft({ ...draft, advanced_tools })} />}
            </Row>
          </Card>
          <Card className="grid gap-4 p-4 sm:grid-cols-2">
            {numbers.map((l) => (
              <Field key={l.key} label={t(l.label)} hint={l.hint && t(l.hint)}>
                {(id) => <Input id={id} type="number" min={l.min} max={l.max} value={Number.isNaN(v[l.key]) ? "" : v[l.key]} onChange={(e) => setDraft({ ...draft, [l.key]: e.target.valueAsNumber })} />}
              </Field>
            ))}
          </Card>
          <div className="flex flex-wrap items-center gap-2">
            <Button onClick={save} disabled={!dirty} busy={busy}>
              {t("Save and apply")}
            </Button>
            <Button variant="outline" onClick={() => setDraft({})} disabled={!dirty || busy}>
              {t("Undo changes")}
            </Button>
            <Button variant="ghost" className="ms-auto" disabled={busy} onClick={() => setDraft(d.defaults.computer)}>
              {t("Fill in defaults")}
            </Button>
          </div>
        </div>
      )}
    </Loaded>
  );
}
