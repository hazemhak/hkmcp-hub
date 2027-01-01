import { useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Field } from "@/components/common";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { api, useAction } from "@/lib/api";
import { useI18n } from "@/lib/i18n";

/** Signs in to a NAS once with the code of an authenticator app. The NAS then remembers the hub. */
export function CodeEntry({ id, onDone }: { id: string; onDone?: () => void }) {
  const { t } = useI18n();
  const qc = useQueryClient();
  const { run, busy } = useAction();
  const [code, setCode] = useState("");
  const go = async () => {
    if (await run(() => api("POST", `/native/targets/${id}/code`, { code: code.trim() }), t("The NAS knows the hub now"))) {
      void qc.invalidateQueries();
      onDone?.();
    }
  };
  return (
    <div className="space-y-3 rounded-lg border p-3">
      <Field label={t("Code of the authenticator app")} hint={t("This account uses 2-factor authentication. The code is needed once; the NAS then remembers the hub.")}>
        {(f) => <Input id={f} className="ltr max-w-40" inputMode="numeric" autoComplete="one-time-code" value={code} onChange={(e) => setCode(e.target.value)} />}
      </Field>
      <Button size="sm" busy={busy} disabled={code.trim().length < 6} onClick={go}>
        {t("Sign in with the code")}
      </Button>
    </div>
  );
}
