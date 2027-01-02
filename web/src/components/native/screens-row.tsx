import { Row } from "@/components/common";
import { Switch } from "@/components/ui/controls";
import { api, useAction } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import type { Target } from "@/lib/native";

/** Whether administrators may see and use the screens of the machines on a host. */
export function ScreensRow({ target: x }: { target: Target }) {
  const { t } = useI18n();
  const { run, busy } = useAction();
  const set = (on: boolean) => run(() => api("POST", `/native/targets/${x.id}/screens`, { on }), on ? t("The screens of {name} are allowed now", { name: x.name }) : t("The screens of {name} are off", { name: x.name }));
  return (
    <Row label={t("Screens of the virtual machines")} hint={t("Administrators can then see and control the screen of each machine here in the dashboard. Each opening is recorded. AI apps cannot use it.")}>
      {(id) => <Switch id={id} checked={x.config.screens} disabled={busy} onCheckedChange={(on) => void set(on)} />}
    </Row>
  );
}
