import { useDeferredValue, useState } from "react";
import { useSearchParams } from "react-router";
import { Loaded, PageHeader, SearchInput } from "@/components/common";
import { ToolSwitches } from "@/components/tool-switches";
import { Select } from "@/components/ui/controls";
import { type ToolRow, useApi } from "@/lib/api";
import { useI18n } from "@/lib/i18n";

export function Tools() {
  const { t } = useI18n();
  const [params, setParams] = useSearchParams();
  const text = params.get("q") ?? "";
  const [server, setServer] = useState("");
  const [show, setShow] = useState("");
  const q = useApi<ToolRow[]>("/tools");
  const needle = useDeferredValue(text.toLowerCase());
  const servers = [...new Map((q.data ?? []).map((x) => [x.server_id, x.server]))].sort((a, b) => a[1].localeCompare(b[1]));
  const list = (q.data ?? []).filter(
    (x) =>
      (!server || x.server_id === server) &&
      (!needle || `${x.name} ${x.title ?? ""} ${x.description ?? ""}`.toLowerCase().includes(needle)) &&
      (!show || { on: x.enabled && x.server_enabled, off: !x.enabled || !x.server_enabled, read: x.read_only, unconfirmed: !x.read_only }[show]),
  );
  return (
    <>
      <PageHeader title={t("Tools Explorer")} hint={t("Every tool the hub found. Turned-off tools are hidden from all clients.")} />
      <div className="mb-3 flex flex-wrap items-center gap-2">
        <SearchInput value={text} onChange={(v) => setParams(v ? { q: v } : {}, { replace: true })} placeholder={t("Find a tool")} />
        <Select className="w-48" aria-label={t("Server")} value={server} onChange={setServer} options={[{ value: "", label: t("All servers") }, ...servers.map(([value, label]) => ({ value, label }))]} />
        <Select
          className="w-52"
          aria-label={t("Show")}
          value={show}
          onChange={setShow}
          options={[
            { value: "", label: t("All tools") },
            { value: "on", label: t("Available to clients") },
            { value: "off", label: t("Turned off") },
            { value: "read", label: t("Confirmed read-only") },
            { value: "unconfirmed", label: t("Not confirmed read-only") },
          ]}
        />
        <span className="ms-auto text-sm text-muted-foreground tabular-nums">{t("{n} tools", { n: list.length })}</span>
      </div>
      <Loaded query={q}>{(all) => <ToolSwitches key={`${server}${show}`} tools={list} showServer empty={all.length ? t("No tool matches") : t("No tools yet. Add a server first.")} />}</Loaded>
    </>
  );
}
