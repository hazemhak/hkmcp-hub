import { ShieldAlert, ShieldQuestion } from "lucide-react";
import { useState } from "react";
import { CopyButton } from "@/components/common";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/controls";
import { useI18n } from "@/lib/i18n";

/** Shows a host key that nobody has confirmed yet. Trusting it takes a deliberate tick. */
export function HostKey({ fingerprint, algorithm, changed, old, busy, onTrust, onDismiss }: { fingerprint: string; algorithm?: string; changed: boolean; old?: string | null; busy?: boolean; onTrust: () => void; onDismiss?: () => void }) {
  const { t } = useI18n();
  const [sure, setSure] = useState(false);
  const Icon = changed ? ShieldAlert : ShieldQuestion;
  return (
    <div role="alert" className="space-y-3 rounded-lg border border-[var(--warning-mark)]/50 bg-[var(--warning-mark)]/10 p-3 text-sm">
      <p className="flex items-center gap-2 font-medium">
        <Icon className="size-4 text-warning" /> {changed ? t("The server's fingerprint has changed") : t("This server is new to the hub")}
      </p>
      <p>
        {changed
          ? t("This happens after the server was installed again. It can also mean that another machine answers in its place. Trust it only if you know why it changed.")
          : t("Compare this fingerprint with the one on the server itself. If they match, you are talking to the right machine.")}
      </p>
      <div className="flex items-start gap-2">
        <code className="ltr min-w-0 flex-1 rounded bg-card px-2 py-1.5 font-mono text-[13px] break-all">{fingerprint}</code>
        <CopyButton text={fingerprint} />
      </div>
      {algorithm && <p className="text-[13px] text-muted-foreground">{t("Key type: {kind}", { kind: algorithm })}</p>}
      {old && (
        <p className="text-[13px] text-muted-foreground">
          {t("Trusted until now:")} <code className="ltr font-mono break-all">{old}</code>
        </p>
      )}
      <details>
        <summary className="cursor-pointer text-[13px] font-medium">{t("How to see it on the server")}</summary>
        <div className="mt-2 space-y-1 text-[13px]">
          <p>{t("On Linux:")}</p>
          <code className="ltr block rounded bg-card px-2 py-1.5 font-mono break-all">{"for k in /etc/ssh/ssh_host_*_key.pub; do ssh-keygen -lf $k; done"}</code>
          <p>{t("On Windows, in PowerShell as administrator:")}</p>
          <code className="ltr block rounded bg-card px-2 py-1.5 font-mono break-all">{"Get-ChildItem $env:ProgramData\\ssh\\ssh_host_*_key.pub | ForEach-Object { ssh-keygen -lf $_ }"}</code>
        </div>
      </details>
      <label className="flex items-start gap-2">
        <Checkbox className="mt-0.5" checked={sure} onCheckedChange={(v) => setSure(v === true)} />
        <span>{t("I compared the fingerprint and it is the right one")}</span>
      </label>
      <div className="flex gap-2">
        <Button size="sm" disabled={!sure} busy={busy} onClick={onTrust}>
          {t("Trust this key")}
        </Button>
        {onDismiss && (
          <Button size="sm" variant="outline" disabled={busy} onClick={onDismiss}>
            {t("Do not trust")}
          </Button>
        )}
      </div>
    </div>
  );
}
