import type { Preview } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { CodeBlock, Notice } from "./common";

/** Exactly what will run, for the administrator to approve. */
export function Review({ preview: p, before }: { preview: Preview; before?: string | null }) {
  const { t } = useI18n();
  return (
    <div className="space-y-4">
      {p.problems.map((x) => (
        <Notice key={x} tone="bad">
          {x}
        </Notice>
      ))}
      {p.warnings.map((x) => (
        <Notice key={x} tone="warning">
          {x}
        </Notice>
      ))}
      {before && (
        <div className="space-y-1.5">
          <p className="text-sm font-medium">{t("Now")}</p>
          <CodeBlock code={before} />
        </div>
      )}
      <div className="space-y-1.5">
        <p className="text-sm font-medium">{p.command ? t("This command will run on the server") : t("The hub will connect to")}</p>
        <CodeBlock code={p.command ?? p.url ?? ""} />
      </div>
      <dl className="grid grid-cols-1 gap-3 text-sm sm:grid-cols-2">
        <div>
          <dt className="text-[13px] text-muted-foreground">{t("Source")}</dt>
          <dd className="ltr break-all rtl:text-right">{p.source}</dd>
        </div>
        <div>
          <dt className="text-[13px] text-muted-foreground">{t("Version")}</dt>
          <dd className="ltr rtl:text-right">{p.version || "–"}</dd>
        </div>
        {p.environment.length > 0 && (
          <div>
            <dt className="text-[13px] text-muted-foreground">{t("Environment variables it gets")}</dt>
            <dd className="ltr font-mono text-[13px] break-all rtl:text-right">{p.environment.join(", ")}</dd>
          </div>
        )}
        {p.headers.length > 0 && (
          <div>
            <dt className="text-[13px] text-muted-foreground">{t("Headers it gets")}</dt>
            <dd className="ltr font-mono text-[13px] break-all rtl:text-right">{p.headers.join(", ")}</dd>
          </div>
        )}
      </dl>
    </div>
  );
}
