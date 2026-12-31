import { Hand, Monitor as MonitorIcon, Pause, Play } from "lucide-react";
import type { ReactNode } from "react";
import { Empty } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Select, Tip } from "@/components/ui/controls";
import { api, useAction } from "@/lib/api";
import { type Computer, moodOf, moods } from "@/lib/computer";
import { useI18n } from "@/lib/i18n";
import { useSession } from "@/lib/session";
import { cn } from "@/lib/utils";

export function MoodBadge({ computer: c }: { computer: Computer }) {
  const { t } = useI18n();
  const m = moods[moodOf(c)];
  const badge = (
    <Badge tone={m.tone} tabIndex={c.manual_by ? 0 : undefined}>
      <span className={cn("size-1.5 rounded-full", m.dot)} /> {t(m.label)}
    </Badge>
  );
  return c.manual_by ? <Tip text={t("Controlled by {name}", { name: c.manual_by })}>{badge}</Tip> : badge;
}

export function useControl() {
  const { t } = useI18n();
  const { run, busy } = useAction();
  const said = { pause: t("Paused"), resume: t("The work can go on"), stop: t("Stopped") };
  return { busy, control: (c: Computer, action: "pause" | "resume" | "stop") => run(() => api("POST", `/computers/${c.id}/control`, { action }), said[action]) };
}

/** Pause or resume, and stop. */
export function Controls({ computer: c }: { computer: Computer }) {
  const { t } = useI18n();
  const { can } = useSession();
  const { control, busy } = useControl();
  if (!can("operator") || !c.online) return null;
  const held = c.status?.mood === "paused" || c.status?.mood === "stopped";
  return (
    <>
      <Button size="sm" variant="outline" disabled={busy} onClick={() => control(c, held ? "resume" : "pause")}>
        {held ? <Play /> : <Pause />} {held ? t("Resume") : t("Pause")}
      </Button>
      {c.status?.mood !== "stopped" && (
        <Button size="sm" variant="destructive" disabled={busy} onClick={() => control(c, "stop")}>
          <Hand /> {t("Emergency stop")}
        </Button>
      )}
    </>
  );
}

export function ComputerPicker({ computers, value, onChange }: { computers: Computer[]; value: string; onChange: (id: string) => void }) {
  const { t } = useI18n();
  return <Select aria-label={t("Computer")} className="sm:w-64" value={value} onChange={onChange} options={computers.map((x) => ({ value: x.id, label: x.name }))} />;
}

export function NoComputers({ children }: { children?: ReactNode }) {
  const { t } = useI18n();
  return (
    <Card>
      <Empty icon={MonitorIcon} title={t("No computers yet")}>
        <p>{t("Install the agent HKCUA on a computer with Windows 10 or 11, and connect it with a code that works once.")}</p>
        {children}
      </Empty>
    </Card>
  );
}
