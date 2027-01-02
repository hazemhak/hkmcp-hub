import { ShieldAlert } from "lucide-react";
import { useState } from "react";
import { Field, Row } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Checkbox, Select, Switch } from "@/components/ui/controls";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import { api, useAction } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import type { Manager, Target, TargetConfig } from "@/lib/native";

type Elevation = TargetConfig["elevation"];

export function FullControlBadge({ target, className }: { target: Target; className?: string }) {
  const { t } = useI18n();
  if (!target.config.full_control) return null;
  return (
    <Badge tone="bad" className={className}>
      <ShieldAlert className="size-3" /> {t("Full control")}
    </Badge>
  );
}

/** Lets AI apps do everything on one server or computer. Turning it on takes a warning and a deliberate tick, turning it off one click. */
export function FullControl({ target: x }: { target: Target }) {
  const { t } = useI18n();
  const { run, busy } = useAction();
  const [on, setOn] = useState(x.config.full_control);
  const [asking, setAsking] = useState(false);
  const win = x.manager === "windows";
  const set = async (body: { on: boolean; understood?: boolean; elevation?: Elevation }) => {
    const r = await run(() => api<Target>("POST", `/native/targets/${x.id}/full-control`, body), body.on ? t("AI apps have full control of {name}", { name: x.name }) : t("Full control of {name} is off", { name: x.name }));
    if (!r) return;
    setOn(r.config.full_control);
    setAsking(false);
  };
  return (
    <>
      <Row
        label={t("Full control for AI apps")}
        hint={on ? win ? t("On: apps do everything here without approval. The other permissions of this computer do not limit them.") : t("On: apps do everything here without approval, also as root. The other permissions of this server do not limit them.") : win ? t("Off: apps keep to the permissions of this computer, and risky steps wait for your approval.") : t("Off: apps keep to the permissions of this server, and risky steps wait for your approval.")}
      >
        {(id) => <Switch id={id} className="data-[state=checked]:bg-destructive" checked={on} disabled={busy} onCheckedChange={(v) => (v ? setAsking(true) : void set({ on: false }))} />}
      </Row>
      {asking && <FullControlWarning manager={x.manager} name={x.name} target={x} busy={busy} onClose={() => setAsking(false)} onYes={(elevation) => void set({ on: true, understood: true, ...(elevation && { elevation }) })} />}
    </>
  );
}

/** The warning in front of full control. For an SSH server it also asks how apps become root. */
export function FullControlWarning({ manager, name, target: x, busy, onClose, onYes }: { manager: Manager; name: string; target?: Target; busy?: boolean; onClose: () => void; onYes: (elevation?: Elevation) => void }) {
  const { t } = useI18n();
  const [sure, setSure] = useState(false);
  const win = manager === "windows";
  const [elevation, setElevation] = useState<Elevation>(x && x.config.elevation !== "none" ? x.config.elevation : x?.auth === "password" ? "sudo_password" : "sudo");
  const choose = !win && !!x && x.facts?.root !== true;
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent
        title={t("Give AI apps full control of {name}?", { name })}
        footer={
          <>
            <Button variant="outline" disabled={busy} onClick={onClose}>
              {t("Cancel")}
            </Button>
            <Button variant="destructive" disabled={!sure} busy={busy} onClick={() => onYes(choose ? elevation : undefined)}>
              {t("Turn on full control")}
            </Button>
          </>
        }
      >
        <div className="space-y-4 text-sm">
          <div role="alert" className="space-y-2 rounded-lg border border-destructive/50 bg-destructive/10 p-3">
            <p className="flex items-center gap-2 font-medium">
              <ShieldAlert className="size-4 shrink-0 text-destructive" /> {t("This is risky")}
            </p>
            <ul className="list-disc space-y-1.5 ps-5">
              <li>{win ? t("Apps can run any PowerShell command, delete files, install and remove programs, change settings, and restart or turn off this computer. Nobody is asked first.") : t("Apps can run any command as root, delete files, change settings, and restart or turn off this server. Nobody is asked first.")}</li>
              <li>{t("A mistake can destroy data or lock you out. So can text in a file, log or web page that misleads the app. The hub cannot undo it.")}</li>
              <li>{win ? t("It counts for every app that may use the Windows Manager, except those you limited yourself in its settings.") : t("It counts for every app that may use the SSH Manager, except those you limited yourself in its settings.")}</li>
              {win && <li>{t("Apps can do whatever the account of this connection may do. With an administrator account that is everything.")}</li>}
            </ul>
            <p>{win ? t("Turn it on only for a computer that has a recent backup. You can turn it off at any time.") : t("Turn it on only for a server that has a recent backup. You can turn it off at any time.")}</p>
          </div>
          {choose && (
            <Field label={t("How apps become root")} hint={elevation === "none" ? t("Without sudo, apps can do only what the account {user} may do.", { user: x.username }) : elevation === "sudo" ? t("Works only if the server lets this account use sudo without a password.") : t("The stored password is sent to sudo on the server, never on a command line.")}>
              {(id) => (
                <Select
                  id={id}
                  value={elevation}
                  onChange={(v) => setElevation(v as Elevation)}
                  options={[
                    ...(x.auth === "password" ? [{ value: "sudo_password", label: t("sudo with the stored password") }] : []),
                    { value: "sudo", label: t("sudo without a password") },
                    { value: "none", label: t("Only those of the account") },
                  ]}
                />
              )}
            </Field>
          )}
          <label className="flex items-start gap-2">
            <Checkbox className="mt-0.5" checked={sure} onCheckedChange={(v) => setSure(v === true)} />
            <span>{win ? t("I understand the risk and want no approvals on this computer") : t("I understand the risk and want no approvals on this server")}</span>
          </label>
        </div>
      </DialogContent>
    </Dialog>
  );
}
