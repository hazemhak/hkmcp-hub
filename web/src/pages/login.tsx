import { type FormEvent, type ReactNode, useState } from "react";
import { useNavigate, useSearchParams } from "react-router";
import { Field, Notice, PasswordInput } from "@/components/common";
import { Logo } from "@/components/logo";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { ApiError, api, errorText, queryClient } from "@/lib/api";
import { useI18n } from "@/lib/i18n";

export function Front({ title, hint, children }: { title: string; hint?: ReactNode; children: ReactNode }) {
  const { language, setLanguage } = useI18n();
  return (
    <main className="grid min-h-dvh place-items-center p-4">
      <div className="w-full max-w-md">
        <div className="mb-5 flex items-center justify-between">
          <Logo className="size-10" />
          <Button variant="ghost" size="sm" onClick={() => setLanguage(language === "ar" ? "en" : "ar")} lang={language === "ar" ? "en" : "ar"}>
            {language === "ar" ? "English" : "العربية"}
          </Button>
        </div>
        <div className="rounded-xl border bg-card p-6">
          <h1 className="text-lg font-semibold break-words">{title}</h1>
          {hint && <div className="mt-1.5 text-sm text-muted-foreground">{hint}</div>}
          <div className="mt-5">{children}</div>
        </div>
      </div>
    </main>
  );
}

const refresh = () => queryClient.invalidateQueries({ queryKey: ["/auth/state"] });

export function Setup() {
  const { t } = useI18n();
  const [params] = useSearchParams();
  const [token, setToken] = useState(params.get("token") ?? "");
  const [name, setName] = useState("admin");
  const [password, setPassword] = useState("");
  const [again, setAgain] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    if (password !== again) return setError(t("The two passwords are not the same"));
    setBusy(true);
    setError("");
    try {
      await api("POST", "/auth/setup", { token, username: name, password });
      await refresh();
    } catch (e) {
      setError(errorText(e));
      setBusy(false);
    }
  };
  return (
    <Front title={t("Create the administrator")} hint={t("This runs once. The setup code proves that you control this server.")}>
      <form onSubmit={submit} className="space-y-4">
        {error && <Notice tone="bad">{error}</Notice>}
        <Field label={t("Setup code")} hint={t("Printed in the log at first start, and saved as setup-token in the data folder.")}>
          {(id) => <Input id={id} required value={token} onChange={(e) => setToken(e.target.value)} className="ltr font-mono" autoComplete="off" autoFocus={!token} />}
        </Field>
        <Field label={t("User name")}>{(id) => <Input id={id} required value={name} onChange={(e) => setName(e.target.value)} className="ltr" autoComplete="username" />}</Field>
        <Field label={t("Password")} hint={t("At least 10 characters. A few unrelated words work well.")}>
          {(id) => <PasswordInput id={id} required minLength={10} value={password} onChange={(e) => setPassword(e.target.value)} autoComplete="new-password" autoFocus={!!token} />}
        </Field>
        <Field label={t("Password again")}>{(id) => <PasswordInput id={id} required value={again} onChange={(e) => setAgain(e.target.value)} autoComplete="new-password" />}</Field>
        <Button type="submit" className="w-full" busy={busy}>
          {t("Create and sign in")}
        </Button>
      </form>
    </Front>
  );
}

export function Login({ name, back }: { name: string; back: string }) {
  const { t } = useI18n();
  const go = useNavigate();
  const [user, setUser] = useState("");
  const [password, setPassword] = useState("");
  const [code, setCode] = useState("");
  const [needsCode, setNeedsCode] = useState(false);
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    setBusy(true);
    setError("");
    try {
      await api("POST", "/auth/login", { username: user, password, code: needsCode ? code : null });
      void go(back, { replace: true });
      await refresh();
    } catch (e) {
      if (e instanceof ApiError && e.code === "totp_required") setNeedsCode(true);
      else setError(errorText(e));
      setBusy(false);
    }
  };
  return (
    <Front title={t("Sign in to {name}", { name })}>
      <form onSubmit={submit} className="space-y-4">
        {error && <Notice tone="bad">{error}</Notice>}
        <Field label={t("User name")}>{(id) => <Input id={id} required value={user} onChange={(e) => setUser(e.target.value)} className="ltr" autoComplete="username" autoFocus />}</Field>
        <Field label={t("Password")}>{(id) => <PasswordInput id={id} required value={password} onChange={(e) => setPassword(e.target.value)} autoComplete="current-password" />}</Field>
        {needsCode && (
          <Field label={t("Code from your authenticator app")}>
            {(id) => <Input id={id} required value={code} onChange={(e) => setCode(e.target.value)} inputMode="numeric" autoComplete="one-time-code" maxLength={8} className="ltr font-mono tracking-widest" autoFocus />}
          </Field>
        )}
        <Button type="submit" className="w-full" busy={busy}>
          {t("Sign in")}
        </Button>
      </form>
    </Front>
  );
}
