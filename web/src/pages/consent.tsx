import { useState } from "react";
import { useSearchParams } from "react-router";
import { Loaded, Notice, Row } from "@/components/common";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/controls";
import { api, useAction, useApi } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useSession } from "@/lib/session";
import { Front } from "./login";

/** An app such as Claude or ChatGPT asks to use one endpoint in the user's name. */
export function Consent() {
  const { t } = useI18n();
  const { user } = useSession();
  const [params] = useSearchParams();
  const id = params.get("request") ?? "";
  const q = useApi<any>(`/oauth/pending/${encodeURIComponent(id)}`);
  const [readOnly, setReadOnly] = useState(true);
  const { run, busy } = useAction();
  const decide = async (approve: boolean) => {
    const r = await run(() => api<{ redirect: string }>("POST", "/oauth/decide", { id, approve, read_only: readOnly }));
    if (r) window.location.assign(r.redirect);
  };
  return (
    <Front title={q.data ? t("Connect {app}?", { app: q.data.client_name }) : t("Connect an app")}>
      <Loaded query={q}>
        {(p) => {
          const limited = readOnly && !p.read_only;
          const shown = limited ? p.read_only_tools : p.tools;
          const nothing = limited && shown === 0 && p.tools > 0;
          return (
          <div className="space-y-4">
            {p.denied ? (
              <Notice tone="bad">{t("Your account cannot use this endpoint: {why}", { why: p.denied })}</Notice>
            ) : (
              <p className="text-sm">
                {t("It will be able to use {n} tools of the endpoint “{group}” as {user}.", { n: shown, group: p.group_name, user: user.username })}
              </p>
            )}
            <dl className="space-y-2 rounded-lg bg-muted/60 p-3 text-sm">
              <div>
                <dt className="text-muted-foreground">{t("After this you go to")}</dt>
                <dd className="ltr font-mono text-[13px] break-all">{new URL(p.redirect_uri).origin}</dd>
              </div>
              <div>
                <dt className="text-muted-foreground">{t("Endpoint")}</dt>
                <dd className="ltr font-mono text-[13px] break-all">{p.resource}</dd>
              </div>
            </dl>
            <Notice tone="warning">{t("The app chose its own name. Approve only if you started this yourself and recognise the address.")}</Notice>
            {!p.denied && !p.read_only && (
              <Row label={t("Read-only")} hint={t("Only tools that an administrator confirmed as read-only")}>
                {(f) => <Switch id={f} checked={readOnly} onCheckedChange={setReadOnly} />}
              </Row>
            )}
            {nothing && (
              <Notice tone="bad">
                {t("With Read-only on, {app} would connect but see no tools, because no tool is confirmed as read-only yet. Switch it off to allow all {n} tools, including those that change things.", { app: p.client_name, n: p.tools })}
              </Notice>
            )}
            {!p.denied && p.tools === 0 && <Notice>{t("This endpoint has no tools for you yet, so the app will see none until there are some.")}</Notice>}
            <div className="flex gap-2">
              <Button variant="outline" className="flex-1" disabled={busy} onClick={() => decide(false)}>
                {t("Refuse")}
              </Button>
              <Button className="flex-1" disabled={busy || !!p.denied || nothing} onClick={() => decide(true)}>
                {t("Approve")}
              </Button>
            </div>
          </div>
          );
        }}
      </Loaded>
    </Front>
  );
}
