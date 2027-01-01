import { useQueryClient } from "@tanstack/react-query";
import { Bot, BotOff } from "lucide-react";
import type { ReactNode } from "react";
import { Notice, Row, useConfirm } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Checkbox, Select, Switch, Tip } from "@/components/ui/controls";
import { api, useAction } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useSession } from "@/lib/session";

type Device = { id: string; name: string; mcp_enabled: boolean };
/** Every list of devices changes AI access through this one request, so all of them show the same. */
export function useAccess() {
  const { t } = useI18n();
  const confirm = useConfirm();
  const qc = useQueryClient();
  const { run, busy } = useAction();
  const set = async (all: Device[], enabled: boolean) => {
    const name = all[0]?.name ?? "";
    const r = await run(
      async () => (await api("POST", "/devices/access", { ids: all.map((x) => x.id), enabled }), true),
      all.length > 1 ? (enabled ? t("AI apps may use {n} devices now", { n: all.length }) : t("{n} devices are hidden from AI apps now", { n: all.length })) : enabled ? t("AI apps may use {name} now", { name }) : t("{name} is hidden from AI apps now", { name }),
    );
    if (r) void qc.invalidateQueries();
  };
  const many = async (all: Device[], enabled: boolean) => {
    const change = all.filter((x) => x.mcp_enabled !== enabled);
    if (
      change.length &&
      (await confirm({
        title: enabled ? t("Let AI apps use {n} devices?", { n: change.length }) : t("Hide {n} devices from AI apps?", { n: change.length }),
        text: change.map((x) => x.name).join(", "),
        action: enabled ? t("Allow") : t("Stop access"),
        danger: !enabled,
      }))
    )
      await set(change, enabled);
  };
  return { set, many, busy };
}

/** The box in a list. It saves at once. */
export function AccessBox({ device }: { device: Device }) {
  const { t } = useI18n();
  const { can } = useSession();
  const { set, busy } = useAccess();
  if (!can("admin")) return <AccessBadge on={device.mcp_enabled} />;
  return (
    <span className="inline-flex items-center gap-2">
      <Checkbox checked={device.mcp_enabled} disabled={busy} aria-label={t("Allow MCP access to {name}", { name: device.name })} onCheckedChange={(v) => void set([device], v === true)} />
      <span className="text-[13px] text-muted-foreground">{device.mcp_enabled ? t("Allowed") : t("Off")}</span>
    </span>
  );
}
export function AccessBadge({ on }: { on: boolean }) {
  const { t } = useI18n();
  return (
    <Tip text={on ? t("AI apps may use this device, within its permissions.") : t("AI apps cannot see or use this device. You still can.")}>
      <Badge tone={on ? "accent" : "neutral"} tabIndex={0}>
        {on ? <Bot className="size-3" /> : <BotOff className="size-3" />} {on ? t("MCP access on") : t("MCP access off")}
      </Badge>
    </Tip>
  );
}
/** The same switch in a dialog or on a page about one device. */
export function AccessRow({ value, onChange, disabled }: { value: boolean; onChange: (v: boolean) => void; disabled?: boolean }) {
  const { t } = useI18n();
  return (
    <Row label={t("Allow MCP access")} hint={t("When off, AI apps cannot see this device or use it in any way. You can still manage it here.")}>
      {(id) => <Switch id={id} checked={value} disabled={disabled} onCheckedChange={onChange} />}
    </Row>
  );
}
export const accessMatches = (filter: string, on: boolean) => !filter || (filter === "on") === on;
export function AccessFilter({ value, onChange }: { value: string; onChange: (v: string) => void }) {
  const { t } = useI18n();
  return (
    <Select
      aria-label={t("MCP access")}
      className="w-44"
      value={value}
      onChange={onChange}
      options={[
        { value: "", label: t("Any MCP access") },
        { value: "on", label: t("MCP access on") },
        { value: "off", label: t("MCP access off") },
      ]}
    />
  );
}
/** Changes all devices that a list shows now. */
export function AccessBulk({ devices }: { devices: Device[] }) {
  const { t } = useI18n();
  const { can } = useSession();
  const { many, busy } = useAccess();
  if (!can("admin") || devices.length < 2) return null;
  return (
    <>
      <Button size="sm" variant="outline" disabled={busy || devices.every((x) => x.mcp_enabled)} onClick={() => void many(devices, true)}>
        <Bot /> {t("Allow all shown")}
      </Button>
      <Button size="sm" variant="outline" disabled={busy || devices.every((x) => !x.mcp_enabled)} onClick={() => void many(devices, false)}>
        <BotOff /> {t("Stop all shown")}
      </Button>
    </>
  );
}

export type Changed = { on: number; off: number };
/** What an update from a version without this switch has chosen, until an administrator closes it. */
export function AccessNotice({ notice: n, children }: { notice: Changed; children?: ReactNode }) {
  const { t } = useI18n();
  const { run, busy } = useAction();
  return (
    <Notice tone={n.off ? "warning" : "info"}>
      <p className="font-medium">{t("The update has set AI access for the devices you had.")}</p>
      {n.on > 0 && <p>{t("{n} devices stay open to AI apps, because apps could use them before.", { n: n.on })}</p>}
      {n.off > 0 && <p>{t("{n} devices are closed, because they or their service were off. Turn on those that AI apps should use.", { n: n.off })}</p>}
      <div className="flex flex-wrap gap-2 pt-1">
        {children}
        <Button size="sm" variant="outline" busy={busy} onClick={() => void run(() => api("POST", "/devices/notice/dismiss"))}>
          {t("Close this notice")}
        </Button>
      </div>
    </Notice>
  );
}
