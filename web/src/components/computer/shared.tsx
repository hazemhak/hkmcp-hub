import { Hand, Lock, LockOpen, Monitor as MonitorIcon, Pause, Play } from "lucide-react";
import type { ReactNode } from "react";
import { Empty } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Select, Tip } from "@/components/ui/controls";
import { MenuItem } from "@/components/ui/menu";
import { api, useAction } from "@/lib/api";
import { canLock, canUnlock, type Computer, moodOf, moods } from "@/lib/computer";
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
  const said = { pause: t("Paused"), resume: t("The work can go on"), stop: t("Stopped"), lock: t("Locked"), unlock: t("Unlocked") };
  return { busy, control: (c: Computer, action: keyof typeof said) => run(() => api("POST", `/computers/${c.id}/control`, { action }), said[action]) };
}

/** Unlock, pause or resume, and stop. */
export function Controls({ computer: c }: { computer: Computer }) {
  const { t } = useI18n();
  const { can } = useSession();
  const { control, busy } = useControl();
  if (!can("operator") || !c.online) return null;
  const held = c.status?.mood === "paused" || c.status?.mood === "stopped";
  return (
    <>
      {c.status?.mood === "locked" && canUnlock(c) && (
        <Button size="sm" busy={busy} onClick={() => control(c, "unlock")}>
          <LockOpen /> {t("Unlock")}
        </Button>
      )}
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

/** Lock or unlock, as an entry of a menu. */
export function LockItem({ computer: c }: { computer: Computer }) {
  const { t } = useI18n();
  const { control } = useControl();
  const locked = c.status?.mood === "locked";
  if (!c.online || !(locked ? canUnlock(c) : canLock(c))) return null;
  return (
    <MenuItem onSelect={() => void control(c, locked ? "unlock" : "lock")}>
      {locked ? <LockOpen /> : <Lock />} {locked ? t("Unlock") : t("Lock")}
    </MenuItem>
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
