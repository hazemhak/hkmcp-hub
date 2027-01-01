import { Field, Loaded } from "@/components/common";
import { ToolModes } from "@/components/native/modes";
import { SaveBar, useSettings } from "@/components/native/settings";
import { Card } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { mark, useI18n } from "@/lib/i18n";

const numbers: { key: string; label: string; min: number; max: number; hint?: string }[] = [
  { key: "execute_timeout_secs", label: mark("Time limit of one request (seconds)"), min: 5, max: 3600, hint: mark("Work that takes longer is ended.") },
  { key: "queue_secs", label: mark("Wait for a busy computer (seconds)"), min: 0, max: 600, hint: mark("Requests for the same computer run one after the other.") },
  { key: "shot_side", label: mark("Longest side of a screenshot (pixels)"), min: 320, max: 7680, hint: mark("For AI apps. Larger pictures cost them more.") },
  { key: "shot_quality", label: mark("Quality of a screenshot (percent)"), min: 20, max: 100 },
  { key: "pairing_minutes", label: mark("A code to add a computer is valid for (minutes)"), min: 1, max: 60 },
];

export function ComputerSettings() {
  const { t } = useI18n();
  const s = useSettings("computer");
  return (
    <div className="max-w-3xl space-y-4">
      <ToolModes service="computer" />
      <Loaded query={s.q}>
        {() => (
          <>
            <Card className="grid gap-4 p-4 sm:grid-cols-2">
              {numbers.map((l) => (
                <Field key={l.key} label={t(l.label)} hint={l.hint && t(l.hint)}>
                  {(id) => <Input id={id} type="number" min={l.min} max={l.max} value={Number.isNaN(s.v[l.key]) ? "" : s.v[l.key]} onChange={(e) => s.set({ [l.key]: e.target.valueAsNumber })} />}
                </Field>
              ))}
            </Card>
            <SaveBar s={s} keys={numbers.map((l) => l.key)} />
          </>
        )}
      </Loaded>
    </div>
  );
}
