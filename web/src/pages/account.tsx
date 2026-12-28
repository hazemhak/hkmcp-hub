import { type FormEvent, useState } from "react";
import { CopyButton, Field, Loaded, Notice, PageHeader, PasswordInput, Time } from "@/components/common";
import { roleNames } from "@/components/layout";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardHeader } from "@/components/ui/card";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { api, useAction, useApi } from "@/lib/api";
import { browser } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useSession } from "@/lib/session";

function Password() {
  const { t } = useI18n();
  const { user } = useSession();
  const { run, busy } = useAction();
  const [f, setF] = useState({ current: "", new: "", again: "" });
  const set = (k: keyof typeof f) => (e: React.ChangeEvent<HTMLInputElement>) => setF({ ...f, [k]: e.target.value });
  const differ = f.again !== "" && f.again !== f.new;
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (f.again !== f.new) return;
    if (await run(() => api("POST", "/auth/password", { current: f.current, new: f.new }), t("Password changed. Your other sessions were signed out."))) setF({ current: "", new: "", again: "" });
  };
  return (
    <Card>
      <CardHeader title={t("Password")} />
      <form onSubmit={submit} className="space-y-4 p-4">
        <input type="text" autoComplete="username" value={user.username} readOnly hidden />
        <Field label={t("Current password")}>{(id) => <PasswordInput id={id} required value={f.current} onChange={set("current")} autoComplete="current-password" />}</Field>
        <Field label={t("New password")} hint={t("At least 10 characters. A few unrelated words work well.")}>
          {(id) => <PasswordInput id={id} required minLength={10} value={f.new} onChange={set("new")} autoComplete="new-password" />}
        </Field>
        <Field label={t("New password again")} error={differ ? t("The two passwords are not the same") : undefined}>
          {(id) => <PasswordInput id={id} required value={f.again} onChange={set("again")} autoComplete="new-password" />}
        </Field>
        <Button type="submit" busy={busy} disabled={differ}>
          {t("Change password")}
        </Button>
      </form>
    </Card>
  );
}

function TwoFactor() {
  const { t } = useI18n();
  const { user } = useSession();
  const { run, busy } = useAction();
  const [open, setOpen] = useState(false);
  const [password, setPassword] = useState("");
  const [code, setCode] = useState("");
  const [begun, setBegun] = useState<{ secret: string; qr: string } | null>(null);
  const on = user.totp_enabled;
  const close = () => {
    setOpen(false);
    setPassword("");
    setCode("");
    setBegun(null);
  };
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (on) {
      if (await run(() => api("POST", "/auth/totp/disable", { password }), t("Two-factor sign-in is off"))) close();
    } else if (!begun) {
      const r = await run(() => api("POST", "/auth/totp/begin", { password }));
      if (r) setBegun(r);
    } else if (await run(() => api("POST", "/auth/totp/enable", { code }), t("Two-factor sign-in is on"))) close();
  };
  return (
    <Card>
      <CardHeader title={t("Two-factor sign-in")}>
        <Badge tone={on ? "good" : "neutral"}>{on ? t("On") : t("Off")}</Badge>
      </CardHeader>
      <div className="space-y-4 p-4 text-sm">
        <p className="text-muted-foreground">{t("Asks for a code from an authenticator app after your password.")}</p>
        <Button variant={on ? "outline" : "default"} onClick={() => setOpen(true)}>
          {on ? t("Turn off") : t("Set up")}
        </Button>
      </div>
      <Dialog open={open} onOpenChange={(o) => (o ? setOpen(true) : close())}>
        <DialogContent title={on ? t("Turn off two-factor sign-in") : t("Set up two-factor sign-in")}>
          <form onSubmit={submit} className="space-y-4">
            {!begun ? (
              <Field label={t("Current password")}>{(id) => <PasswordInput id={id} required autoFocus value={password} onChange={(e) => setPassword(e.target.value)} autoComplete="current-password" />}</Field>
            ) : (
              <>
                <p className="text-sm">{t("Scan this with your authenticator app, then enter the code it shows.")}</p>
                <img src={begun.qr} alt={t("QR code for your authenticator app")} className="mx-auto size-52 rounded-lg bg-white p-2" />
                <div className="flex items-center justify-center gap-1">
                  <code className="font-mono text-[13px] break-all">{begun.secret}</code>
                  <CopyButton text={begun.secret} />
                </div>
                <Field label={t("Code")}>
                  {(id) => <Input id={id} required autoFocus inputMode="numeric" autoComplete="one-time-code" maxLength={8} value={code} onChange={(e) => setCode(e.target.value)} className="ltr font-mono tracking-widest" />}
                </Field>
                <Notice>{t("If you lose the app, an administrator can reset this, or run “hkmcp-hub reset-password” on the server.")}</Notice>
              </>
            )}
            <Button type="submit" busy={busy} variant={on ? "destructive" : "default"} className="w-full">
              {on ? t("Turn off") : begun ? t("Turn on") : t("Continue")}
            </Button>
          </form>
        </DialogContent>
      </Dialog>
    </Card>
  );
}

function Sessions() {
  const { t } = useI18n();
  const q = useApi<any[]>("/auth/sessions");
  const { run, busy } = useAction();
  return (
    <Card className="lg:col-span-2">
      <CardHeader title={t("Where you are signed in")} />
      <Loaded query={q}>
        {(list) => (
          <ul className="p-2">
            {list.map((s) => (
              <li key={s.id} className="flex flex-wrap items-center gap-3 px-2 py-2 text-sm">
                <div className="min-w-0 flex-1">
                  <p className="ltr truncate rtl:text-right" title={s.user_agent}>
                    {browser(s.user_agent)}
                  </p>
                  <p className="text-[13px] text-muted-foreground">
                    <span className="ltr">{s.ip}</span> · {t("last used")} <Time at={s.last_seen_at} />
                  </p>
                </div>
                {s.current ? (
                  <Badge tone="accent">{t("This browser")}</Badge>
                ) : (
                  <Button size="sm" variant="outline" disabled={busy} onClick={() => run(() => api("DELETE", `/auth/sessions/${s.id}`), t("Session ended"))}>
                    {t("Sign out")}
                  </Button>
                )}
              </li>
            ))}
          </ul>
        )}
      </Loaded>
    </Card>
  );
}

export function Account() {
  const { t } = useI18n();
  const { user } = useSession();
  return (
    <>
      <PageHeader title={user.username} hint={t(roleNames[user.role])} />
      <div className="grid grid-cols-1 items-start gap-5 lg:grid-cols-2">
        <Password />
        <TwoFactor />
        <Sessions />
      </div>
    </>
  );
}
