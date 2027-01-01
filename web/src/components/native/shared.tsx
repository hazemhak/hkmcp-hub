import { HardDrive, Laptop, type LucideIcon, Server as ServerIcon } from "lucide-react";
import type { ReactNode } from "react";
import { Link as RouteLink } from "react-router";
import { Empty, Loaded, Notice } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Select, Tip } from "@/components/ui/controls";
import type { ApiError } from "@/lib/api";
import { bytes, number } from "@/lib/format";
import { mark, useI18n } from "@/lib/i18n";
import { base, type Link, type LinkState, type Manager, type Owner, problemText, type Profile, profiles, type Target } from "@/lib/native";
import { cn } from "@/lib/utils";

const states: Record<LinkState | "off", { label: string; tone: "good" | "neutral" | "warning" | "bad"; dot: string }> = {
  connected: { label: mark("Connected"), tone: "good", dot: "bg-[var(--good-mark)]" },
  connecting: { label: mark("Connecting"), tone: "warning", dot: "bg-[var(--warning-mark)] animate-pulse" },
  disconnected: { label: mark("Disconnected"), tone: "neutral", dot: "bg-muted-foreground/50" },
  failed: { label: mark("Failed"), tone: "bad", dot: "bg-[var(--critical-mark)]" },
  off: { label: mark("Off"), tone: "neutral", dot: "bg-muted-foreground/50" },
};
export function LinkBadge({ enabled = true, link }: { enabled?: boolean; link: Pick<Link, "state" | "code" | "error"> | null }) {
  const { t } = useI18n();
  const s = states[enabled ? (link?.state ?? "disconnected") : "off"];
  const failed = enabled && link?.state === "failed";
  const badge = (
    <Badge tone={s.tone} tabIndex={failed ? 0 : undefined}>
      <span className={cn("size-1.5 rounded-full", s.dot)} /> {failed && link.code ? problemText(link.code) : t(s.label)}
    </Badge>
  );
  return failed && link.error ? <Tip text={link.error}>{badge}</Tip> : badge;
}

export function ProfileBadge({ profile }: { profile: Profile }) {
  const { t } = useI18n();
  return <Badge tone={profile === "administrator" ? "warning" : profile === "monitoring" ? "neutral" : "accent"}>{t(profiles[profile])}</Badge>;
}
export function RiskBadge({ risk }: { risk: "low" | "medium" | "high" }) {
  const { t } = useI18n();
  return <Badge tone={risk === "high" ? "bad" : risk === "medium" ? "warning" : "neutral"}>{t(risk === "high" ? "High risk" : risk === "medium" ? "Medium risk" : "Low risk")}</Badge>;
}
export const riskTexts = [mark("High risk"), mark("Medium risk"), mark("Low risk")];

/** A share of something, as a number and a short bar. */
export function Meter({ value, label, wide }: { value: number | null | undefined; label: string; wide?: boolean }) {
  if (value == null) return <span className="text-muted-foreground">–</span>;
  const tone = value >= 95 ? "bg-[var(--critical-mark)]" : value >= 85 ? "bg-[var(--warning-mark)]" : "bg-[var(--series-1)]";
  return (
    <div className={cn("flex items-center gap-2", wide ? "w-full" : "w-24")}>
      <div role="meter" aria-label={label} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(value)} className="h-1.5 min-w-8 flex-1 overflow-hidden rounded-full bg-muted">
        <div className={cn("h-full rounded-full", tone)} style={{ width: `${Math.min(100, value)}%` }} />
      </div>
      <span className="w-9 text-end text-xs tabular-nums">{number(value)}%</span>
    </div>
  );
}
export const used = (a: number | null | undefined, b: number | null | undefined) => (a == null || b == null ? "–" : `${bytes(a)} / ${bytes(b)}`);

/** An error with a short name for it. */
export function Problem({ error, children }: { error: ApiError | { code: string; message: string }; children?: ReactNode }) {
  return (
    <Notice tone="bad">
      <p className="font-medium">{problemText(error.code)}</p>
      <p dir="auto">{error.message}</p>
      {children}
    </Notice>
  );
}

/** Data from a server, its error, or the way it is loading. */
export function FromServer<T>({ query, children, rows }: { query: { data?: T; error: ApiError | null; refetch: () => unknown; isFetching: boolean }; children: (d: T) => ReactNode; rows?: number }) {
  const { t } = useI18n();
  // A part that this device does not have is no fault.
  if (query.error?.code === "unsupported" && query.data === undefined)
    return (
      <p className="px-4 pt-1 pb-4 text-sm text-muted-foreground">
        {t("Not available on this device.")} <bdi className="text-[13px]">{query.error.message}</bdi>
      </p>
    );
  if (query.error && query.data === undefined)
    return (
      <div className="p-4">
        <Problem error={query.error}>
          <Button size="sm" variant="outline" busy={query.isFetching} onClick={() => query.refetch()}>
            {t("Try again")}
          </Button>
        </Problem>
      </div>
    );
  return (
    <Loaded query={{ ...query, error: null }} rows={rows}>
      {children}
    </Loaded>
  );
}

const deviceWords: Record<Manager, { one: string; choose: string; none: string; hint: string; add: string; search: string; go: string; configured: string; icon: LucideIcon }> = {
  ssh: { one: mark("Server"), choose: mark("Choose a server"), none: mark("No servers yet"), hint: mark("Add a Linux server, a NAS or a Raspberry Pi that runs an SSH server."), add: mark("Add server"), search: mark("Search servers"), go: mark("Go to the servers"), configured: mark("Configured servers"), icon: ServerIcon },
  windows: { one: mark("Computer"), choose: mark("Choose a computer"), none: mark("No computers yet"), hint: mark("Add a Windows computer that runs OpenSSH Server. Nothing else has to be installed on it."), add: mark("Add computer"), search: mark("Search computers"), go: mark("Go to the computers"), configured: mark("Configured computers"), icon: Laptop },
  esxi: { one: mark("Host"), choose: mark("Choose a host"), none: mark("No hosts yet"), hint: mark("Add a VMware ESXi host, version 6.7, 7 or 8. It needs neither vCenter nor SSH."), add: mark("Add ESXi host"), search: mark("Search hosts"), go: mark("Go to the hosts"), configured: mark("Configured hosts"), icon: ServerIcon },
  synology: { one: mark("Device"), choose: mark("Choose a NAS"), none: mark("No NAS devices yet"), hint: mark("Add a Synology NAS with DSM 7, or 6.2. Nothing has to be installed on it."), add: mark("Add Synology NAS"), search: mark("Search devices"), go: mark("Go to the devices"), configured: mark("Configured devices"), icon: HardDrive },
};
export const words = (m: Manager) => deviceWords[m];
export const ownerWord = (m: Owner) => (m in deviceWords ? deviceWords[m as Manager].one : m === "computer" ? mark("Computer") : mark("Device"));

/** Lets the person choose which server a page is about. */
export function TargetPicker({ manager, targets, value, onChange }: { manager: Manager; targets: Target[]; value: string; onChange: (id: string) => void }) {
  const { t } = useI18n();
  return (
    <Select
      aria-label={t(words(manager).one)}
      className="sm:w-64"
      value={value}
      placeholder={t(words(manager).choose)}
      onChange={onChange}
      options={targets.filter((x) => x.enabled).map((x) => ({ value: x.id, label: x.name }))}
    />
  );
}

export function NoTargets({ manager, children }: { manager: Manager; children?: ReactNode }) {
  const { t } = useI18n();
  return (
    <Card>
      <Empty icon={words(manager).icon} title={t(words(manager).none)}>
        <p>{t(words(manager).hint)}</p>
        {children}
      </Empty>
    </Card>
  );
}

export function TargetLink({ manager, id, name }: { manager: Owner; id: string | null; name: string }) {
  if (!id) return <span dir="auto">{name || "–"}</span>;
  return (
    <RouteLink to={`${base[manager]}/${id}`} className="font-medium underline-offset-4 outline-none hover:underline focus-visible:underline" dir="auto">
      {name}
    </RouteLink>
  );
}

export function Facts({ items }: { items: [string, ReactNode][] }) {
  const shown = items.filter(([, v]) => v !== null && v !== undefined && v !== "" && v !== false);
  return (
    <dl className="grid grid-cols-1 gap-x-8 gap-y-2.5 text-sm sm:grid-cols-2 xl:grid-cols-3">
      {shown.map(([k, v]) => (
        <div key={k} className="min-w-0">
          <dt className="text-[13px] text-muted-foreground">{k}</dt>
          <dd className="break-words">
            <bdi>{v}</bdi>
          </dd>
        </div>
      ))}
    </dl>
  );
}
