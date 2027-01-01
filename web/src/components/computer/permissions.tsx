import { useState } from "react";
import { Field, ListEditor, Notice, Row } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Checkbox, Select, Switch } from "@/components/ui/controls";
import { Input } from "@/components/ui/input";
import { api, useAction } from "@/lib/api";
import { type Computer, permissions, pictureProfiles, type Rules } from "@/lib/computer";
import { mark, useI18n } from "@/lib/i18n";
import { useSession } from "@/lib/session";
import { cn } from "@/lib/utils";

const approvals: [Rules["approval"], string, string][] = [
  ["sensitive", mark("Only for sensitive actions"), mark("The actions that you choose below wait for a yes. The rest runs at once.")],
  ["always", mark("Always"), mark("Every request that changes something waits for a yes.")],
  ["never", mark("Never"), mark("AI apps use this computer without asking you.")],
];

export function Permissions({ computer: c, actions }: { computer: Computer; actions: string[] }) {
  const { t } = useI18n();
  const { can } = useSession();
  const { run, busy } = useAction();
  const [draft, setDraft] = useState<Partial<Rules>>({});
  const r: Rules = { ...c.rules, ...draft };
  const set = (p: Partial<Rules>) => setDraft({ ...draft, ...p });
  const dirty = Object.entries(draft).some(([k, v]) => JSON.stringify(v) !== JSON.stringify(c.rules[k as keyof Rules]));
  const save = async () => {
    const rules = { ...r, allowed_apps: r.allowed_apps.filter((a) => a.trim()), blocked_apps: r.blocked_apps.filter((a) => a.trim()) };
    if (await run(() => api("PATCH", `/computers/${c.id}`, { rules }), t("Saved and in use"))) setDraft({});
  };
  const off = !can("admin");
  // Looking at things is never sensitive in itself.
  const choices = ["close_app_force", ...actions.filter((a) => !["wait", "wait_for", "wait_idle", "wait_for_window", "verify", "if", "repeat"].includes(a))];
  return (
    <fieldset disabled={off} className="max-w-3xl space-y-4">
      {off && <Notice>{t("Only an administrator can change this.")}</Notice>}
      <Card className="p-4">
        <h2 className="text-sm font-semibold">{t("What AI apps may do")}</h2>
        <div className="divide-y">
          {permissions.map((p) => (
            <Row key={p.key} label={t(p.label)} hint={t(p.hint)} badge={c.info.permissions && !c.info.permissions[p.key] && <Badge tone="warning">{t("Turned off at the computer")}</Badge>}>
              {(id) => <Switch id={id} disabled={off} checked={r.permissions[p.key]} onCheckedChange={(v) => set({ permissions: { ...r.permissions, [p.key]: v } })} />}
            </Row>
          ))}
        </div>
      </Card>
      <Card className="space-y-3 p-4">
        <h2 className="text-sm font-semibold">{t("Unlocking and signing in")}</h2>
        <div className="divide-y">
          <Row label={t("Unlock and sign in from the hub")} hint={t("For you and for AI apps, while the computer is on and awake. After a restart only accounts that were added at the computer can be signed in.")}>
            {(id) => <Switch id={id} disabled={off} checked={r.permissions.unlock} onCheckedChange={(unlock) => set({ permissions: { ...r.permissions, unlock } })} />}
          </Row>
          {r.permissions.unlock && (
            <>
              <Row label={t("Ask me each time an AI app wants to unlock it or sign in")} hint={t("Also when the other actions need no approval.")}>
                {(id) => <Switch id={id} disabled={off} checked={r.unlock_approval} onCheckedChange={(unlock_approval) => set({ unlock_approval })} />}
              </Row>
              <Row label={t("Lock again after (seconds without work)")} hint={t("Only when it was unlocked or signed in from here. An emergency stop locks it at once.")}>
                {(id) => <Input id={id} className="w-28" type="number" min={15} max={3600} value={Number.isNaN(r.relock_secs) ? "" : r.relock_secs} onChange={(e) => set({ relock_secs: e.target.valueAsNumber })} />}
              </Row>
            </>
          )}
        </div>
        {r.permissions.unlock && (
          <>
            <UnlockState computer={c} />
            <Accounts computer={c} />
            {!r.unlock_approval && <Notice tone="warning">{t("AI apps can unlock this computer and sign in on it without asking you. Anybody near its screen can use it until it locks again.")}</Notice>}
          </>
        )}
      </Card>
      <Card className="space-y-4 p-4">
        <h2 className="text-sm font-semibold">{t("Which programs")}</h2>
        <Field label={t("Only these programs")} hint={t("When this list has entries, AI apps can start and control nothing else.")}>
          {(id) => <ListEditor id={id} value={r.allowed_apps} onChange={(allowed_apps) => set({ allowed_apps })} placeholder="notepad.exe" addLabel={t("Add a program")} />}
        </Field>
        <Field label={t("Never these programs")}>{(id) => <ListEditor id={id} value={r.blocked_apps} onChange={(blocked_apps) => set({ blocked_apps })} placeholder="keepass.exe" addLabel={t("Add a program")} />}</Field>
        <Row label={t("Allow command windows and system tools")} hint={t("Command Prompt, PowerShell, Registry Editor, Task Manager and similar. For administrative work the Windows Manager is the safer way.")}>
          {(id) => <Switch id={id} disabled={off} checked={r.allow_shells} onCheckedChange={(allow_shells) => set({ allow_shells })} />}
        </Row>
        {r.allow_shells && <Notice tone="warning">{t("With a command window an AI app can do everything that the signed-in user can do.")}</Notice>}
      </Card>
      <Card className="space-y-3 p-4">
        <h2 className="text-sm font-semibold">{t("When to ask you first")}</h2>
        <div role="radiogroup" aria-label={t("When to ask you first")} className="space-y-2">
          {approvals.map(([value, label, hint]) => (
            <button key={value} type="button" role="radio" aria-checked={r.approval === value} onClick={() => set({ approval: value })} className={cn("block w-full rounded-lg border p-3 text-start text-sm outline-none hover:bg-muted/50 focus-visible:ring-2 focus-visible:ring-ring", r.approval === value && "border-primary bg-accent")}>
              <span className="font-medium">{t(label)}</span>
              <span className="block text-[13px] text-muted-foreground">{t(hint)}</span>
            </button>
          ))}
        </div>
        {r.approval !== "never" && (
          <div>
            <p className="mb-2 text-sm font-medium">{t("Sensitive actions")}</p>
            <div className="grid gap-x-4 gap-y-2 sm:grid-cols-3">
              {choices.map((a) => (
                <label key={a} className="flex items-center gap-2 text-[13px]">
                  <Checkbox disabled={off} checked={r.sensitive.includes(a)} onCheckedChange={(on) => set({ sensitive: on ? [...r.sensitive, a].sort() : r.sensitive.filter((x) => x !== a) })} />
                  <span className="ltr font-mono">{a}</span>
                </label>
              ))}
            </div>
          </div>
        )}
      </Card>
      <Card className="p-4">
        <h2 className="text-sm font-semibold">{t("At the computer")}</h2>
        <div className="divide-y">
          <Row label={t("Wait while somebody uses the mouse or keyboard")} hint={t("The work goes on once the person has been quiet for a while.")}>
            {(id) => <Switch id={id} disabled={off} checked={r.pause_on_user} onCheckedChange={(pause_on_user) => set({ pause_on_user })} />}
          </Row>
          {r.pause_on_user && (
            <Row label={t("Quiet for (seconds)")}>
              {(id) => <Input id={id} className="w-28" type="number" min={0.5} max={600} step={0.5} value={Number.isNaN(r.user_quiet_ms) ? "" : r.user_quiet_ms / 1000} onChange={(e) => set({ user_quiet_ms: Math.round(e.target.valueAsNumber * 1000) })} />}
            </Row>
          )}
          <Row label={t("Show a frame around the screen while AI works")} hint={t("With a note on how to stop it. The icon next to the clock changes in any case.")}>
            {(id) => <Switch id={id} disabled={off} checked={r.indicator} onCheckedChange={(indicator) => set({ indicator })} />}
          </Row>
        </div>
        {c.online && !c.info.hotkey && <Notice tone="warning">{t("Another program holds Ctrl+Alt+F12 on this computer, so the emergency stop key does not work there. The stop buttons do.")}</Notice>}
      </Card>
      <Card className="space-y-4 p-4">
        <Field label={t("Live view")} hint={t(pictureProfiles.find((p) => p.key === r.profile)!.hint)}>
          {(id) => <Select id={id} disabled={off} className="sm:w-64" value={r.profile} onChange={(v) => set({ profile: v as Rules["profile"] })} options={pictureProfiles.map((p) => ({ value: p.key, label: t(p.label) }))} />}
        </Field>
        {r.profile === "custom" && (
          <div className="grid gap-4 sm:grid-cols-3">
            {(
              [
                ["max_side", t("Longest side (pixels, 0 for full size)"), 0, 7680],
                ["quality", t("Quality (percent)"), 20, 100],
                ["fps", t("Pictures a second"), 1, 60],
              ] as const
            ).map(([k, label, min, max]) => (
              <Field key={k} label={label}>
                {(id) => <Input id={id} type="number" min={min} max={max} value={Number.isNaN(r.picture[k]) ? "" : r.picture[k]} onChange={(e) => set({ picture: { ...r.picture, [k]: e.target.valueAsNumber } })} />}
              </Field>
            ))}
            <Row label={t("Adapt to a slow connection")}>{(id) => <Switch id={id} disabled={off} checked={r.picture.adaptive} onCheckedChange={(adaptive) => set({ picture: { ...r.picture, adaptive } })} />}</Row>
          </div>
        )}
      </Card>
      {!off && (
        <div className={cn("sticky bottom-0 z-20 flex flex-wrap items-center gap-2 rounded-xl border bg-card p-3", dirty && "shadow-lg")}>
          <Button onClick={save} disabled={!dirty} busy={busy}>
            {t("Save and apply")}
          </Button>
          <Button variant="outline" onClick={() => setDraft({})} disabled={!dirty || busy}>
            {t("Undo changes")}
          </Button>
        </div>
      )}
    </fieldset>
  );
}

/** What is left to do at the computer itself. The password is typed there and never comes here. */
function UnlockState({ computer: c }: { computer: Computer }) {
  const { t } = useI18n();
  if (!c.info.features) return null;
  if (c.info.unlock === "ready" && c.info.permissions.unlock) return <Notice>{t("Unlocking is set up at the computer.")}</Notice>;
  if (c.info.unlock === "unsupported") return <Notice tone="warning">{t("The agent there cannot do this. It needs agent 0.14 or newer, on a computer with an Intel or AMD processor.")}</Notice>;
  return (
    <Notice tone="warning">
      {c.info.unlock === "refused" && <p>{t("Windows did not accept the stored password, so it was deleted. It probably changed.")}</p>}
      <p>{t("One step is left at the computer: open HKCUA there, press “Turn on…” next to Remote unlock, and enter the Windows password (not the PIN). It stays on that computer, encrypted.")}</p>
    </Notice>
  );
}

/** The accounts that somebody added at the computer. */
function Accounts({ computer: c }: { computer: Computer }) {
  const { t } = useI18n();
  const all = c.service?.accounts ?? [];
  // Only operators get the names.
  if (c.service && !c.service.accounts) return null;
  if (!all.length)
    return <Notice>{t("To sign accounts in from here, also after a restart, add them once at the computer: open HKCUA there, press “Accounts…” next to Sign-in from the hub, and enter the Windows password of each account. It needs agent 0.16 or newer. The passwords stay on that computer, encrypted.")}</Notice>;
  return (
    <div className="rounded-lg border p-3">
      <p className="text-[13px] font-medium">{t("Accounts that can be signed in from here")}</p>
      <ul className="mt-2 space-y-2 text-sm">
        {all.map((a) => (
          <li key={a.id} className="flex flex-wrap items-center justify-between gap-2">
            <bdi className="min-w-0 break-all">{a.name}</bdi>
            <Badge tone={a.refused ? "bad" : a.signed_in ? "good" : "neutral"}>{a.refused ? t("Needs its new password") : a.signed_in ? t("Signed in") : t("Not signed in")}</Badge>
          </li>
        ))}
      </ul>
      {all.some((a) => a.refused) && <p className="mt-2 text-[13px] text-muted-foreground">{t("Windows did not accept a stored password, so it was deleted. Enter the new one at the computer.")}</p>}
    </div>
  );
}
