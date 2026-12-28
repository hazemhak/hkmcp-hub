import { Cable, ChevronDown, Pencil, Plus, Route, Trash2 } from "lucide-react";
import { useState } from "react";
import { useSearchParams } from "react-router";
import { CopyButton, Empty, Field, Loaded, Notice, PageHeader, Row, SearchInput, useConfirm } from "@/components/common";
import { Connect } from "@/components/connect";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Checkbox, Select, Switch } from "@/components/ui/controls";
import { Dialog, SheetContent } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { api, type Group, type Server, type ToolRow, type UserRow, useAction, useApi } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useSession } from "@/lib/session";
import { cn } from "@/lib/utils";

const blank: Omit<Group, "id" | "url" | "tools" | "my_tools"> = {
  slug: "", name: "", description: "", enabled: true, include_all: false, read_only: false, expose_resources: true, expose_prompts: true, restrict_users: false,
  rate_limit_per_min: 0, max_concurrency: 0, timeout_secs: 0, servers: [], users: [],
};

/** Chooses servers and, inside each, all tools or a fixed list. */
function Members({ value, onChange, all, readOnly }: { value: Group["servers"]; onChange: (v: Group["servers"]) => void; all: boolean; readOnly: boolean }) {
  const { t } = useI18n();
  const servers = useApi<Server[]>("/servers").data ?? [];
  const tools = useApi<ToolRow[]>("/tools").data ?? [];
  const [open, setOpen] = useState<string | null>(null);
  const [text, setText] = useState("");
  const set = (id: string, tools: string[] | null | undefined) => {
    const rest = value.filter((m) => m.server_id !== id);
    onChange(tools === undefined ? rest : [...rest, { server_id: id, tools }]);
  };
  if (!servers.length) return <p className="text-sm text-muted-foreground">{t("No servers yet")}</p>;
  return (
    <div className="space-y-2">
      {servers.length > 8 && <SearchInput value={text} onChange={setText} placeholder={t("Find a server")} className="sm:w-full" />}
      <ul className="divide-y rounded-lg border">
        {servers
          .filter((s) => s.name.toLowerCase().includes(text.toLowerCase()))
          .map((s) => {
            const m = value.find((x) => x.server_id === s.id);
            const offered = !!m || all;
            const own = tools.filter((x) => x.server_id === s.id);
            const list = m?.tools ?? null;
            const usable = own.filter((x) => x.enabled && (!readOnly || x.read_only) && (!list || list.includes(x.name))).length;
            return (
              <li key={s.id}>
                <div className="flex items-center gap-3 px-3 py-2.5">
                  <Checkbox checked={offered} disabled={all} aria-label={s.name} onCheckedChange={(v) => set(s.id, v ? null : undefined)} />
                  <button type="button" disabled={!offered} aria-expanded={open === s.id} onClick={() => setOpen(open === s.id ? null : s.id)} className="flex min-w-0 flex-1 items-center gap-2 text-start text-sm disabled:cursor-default">
                    <span className="truncate font-medium">{s.name}</span>
                    <span className="ms-auto shrink-0 text-[13px] text-muted-foreground">{offered && (list ? t("{n} chosen tools", { n: usable }) : t("all {n} tools", { n: usable }))}</span>
                    {offered && <ChevronDown className={cn("size-4 shrink-0 text-muted-foreground transition-transform", open === s.id && "rotate-180")} />}
                  </button>
                </div>
                {open === s.id && offered && (
                  <div className="space-y-2 border-t bg-muted/30 px-3 py-3">
                    <Select
                      aria-label={t("Tools")}
                      value={list ? "some" : "all"}
                      onChange={(v) => set(s.id, v === "all" ? (all ? undefined : null) : own.map((x) => x.name))}
                      options={[
                        { value: "all", label: t("All tools, also ones added later") },
                        { value: "some", label: t("Only the tools chosen here") },
                      ]}
                    />
                    {list && (
                      <ul className="max-h-72 space-y-1.5 overflow-y-auto">
                        {own.map((x) => (
                          <li key={x.name}>
                            <label className="flex cursor-pointer items-center gap-2.5 text-sm">
                              <Checkbox checked={list.includes(x.name)} onCheckedChange={(v) => set(s.id, v ? [...list, x.name] : list.filter((n) => n !== x.name))} />
                              <span className="ltr min-w-0 truncate font-mono text-[13px]">{x.name}</span>
                              {readOnly && !x.read_only && <span className="text-xs text-muted-foreground">{t("hidden: not confirmed read-only")}</span>}
                              {!x.enabled && <span className="text-xs text-muted-foreground">{t("turned off")}</span>}
                            </label>
                          </li>
                        ))}
                        {!own.length && <li className="text-sm text-muted-foreground">{t("No tools known yet")}</li>}
                      </ul>
                    )}
                  </div>
                )}
              </li>
            );
          })}
      </ul>
    </div>
  );
}

function Editor({ group, onClose }: { group?: Group; onClose: () => void }) {
  const { t } = useI18n();
  const { run, busy } = useAction();
  const base = useApi<Group[]>("/groups").data?.find((g) => g.slug === "")?.url ?? "/mcp";
  const users = useApi<UserRow[]>("/users").data ?? [];
  const [g, setG] = useState(group ? { ...blank, ...group } : blank);
  const [touched, setTouched] = useState(!!group);
  const set = (p: Partial<typeof g>) => setG({ ...g, ...p });
  const isDefault = group?.id === "default";
  const save = async () => {
    const body = Object.fromEntries(Object.keys(blank).map((k) => [k, g[k as keyof typeof blank]]));
    if (await run(() => (group ? api("PUT", `/groups/${group.id}`, body) : api("POST", "/groups", body)), group ? t("Saved") : t("Endpoint created"))) onClose();
  };
  const limit = (key: "rate_limit_per_min" | "max_concurrency" | "timeout_secs", label: string, none: string) => (
    <Field label={label}>{(id) => <Input id={id} type="number" min={0} value={g[key] || ""} placeholder={none} onChange={(e) => set({ [key]: Number(e.target.value) || 0 })} />}</Field>
  );
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <SheetContent
        title={group ? t("Change {name}", { name: group.name }) : t("Create an endpoint")}
        onInteractOutside={(e) => e.preventDefault()}
        footer={
          <>
            <Button variant="ghost" onClick={onClose}>
              {t("Cancel")}
            </Button>
            <Button onClick={save} busy={busy} disabled={!g.name.trim() || (!isDefault && !g.slug)}>
              {group ? t("Save") : t("Create")}
            </Button>
          </>
        }
      >
        <div className="space-y-5">
          <Field label={t("Name")} required>
            {(id) => (
              <Input
                id={id}
                value={g.name}
                maxLength={80}
                onChange={(e) => set({ name: e.target.value, ...(!touched && { slug: e.target.value.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "").slice(0, 40) }) })}
              />
            )}
          </Field>
          {!isDefault && (
            <Field label={t("Address")} required hint={<span className="ltr font-mono">{`${base}/${g.slug || "…"}`}</span>}>
              {(id) => (
                <Input
                  id={id}
                  value={g.slug}
                  maxLength={40}
                  className="ltr font-mono text-[13px]"
                  onChange={(e) => {
                    setTouched(true);
                    set({ slug: e.target.value.toLowerCase().replace(/[^a-z0-9-]/g, "") });
                  }}
                />
              )}
            </Field>
          )}
          <Field label={t("Description")}>{(id) => <Input id={id} value={g.description} onChange={(e) => set({ description: e.target.value })} />}</Field>
          <section className="space-y-3 border-t pt-4">
            <h3 className="text-sm font-semibold">{t("What it offers")}</h3>
            <Row label={t("All servers")} hint={t("Also servers you add later")}>
              {(id) => <Switch id={id} checked={g.include_all} onCheckedChange={(include_all) => set({ include_all, servers: include_all ? g.servers.filter((s) => s.tools) : g.servers })} />}
            </Row>
            <Row label={t("Read-only")} hint={t("Offers only tools that an administrator confirmed as read-only in the Tools Explorer.")}>
              {(id) => <Switch id={id} checked={g.read_only} onCheckedChange={(read_only) => set({ read_only })} />}
            </Row>
            <Members value={g.servers} onChange={(servers) => set({ servers })} all={g.include_all} readOnly={g.read_only} />
            <Row label={t("Offer resources")}>{(id) => <Switch id={id} checked={g.expose_resources} onCheckedChange={(expose_resources) => set({ expose_resources })} />}</Row>
            <Row label={t("Offer prompts")}>{(id) => <Switch id={id} checked={g.expose_prompts} onCheckedChange={(expose_prompts) => set({ expose_prompts })} />}</Row>
          </section>
          <section className="space-y-3 border-t pt-4">
            <h3 className="text-sm font-semibold">{t("Who may use it")}</h3>
            <Row label={t("Only chosen users")} hint={t("Administrators can always use it. When off, every user can.")}>
              {(id) => <Switch id={id} checked={g.restrict_users} onCheckedChange={(restrict_users) => set({ restrict_users })} />}
            </Row>
            <ul className="divide-y rounded-lg border">
              {users
                .filter((u) => u.role !== "admin")
                .map((u) => {
                  const m = g.users?.find((x) => x.user_id === u.id);
                  const put = (v: string) => set({ users: [...(g.users ?? []).filter((x) => x.user_id !== u.id), ...(v ? [{ user_id: u.id, read_only: v === "read" }] : [])] });
                  return (
                    <li key={u.id} className="flex items-center justify-between gap-3 px-3 py-2 text-sm">
                      <span className="font-medium">{u.username}</span>
                      <Select
                        className="w-52"
                        aria-label={t("Access for {name}", { name: u.username })}
                        value={m ? (m.read_only ? "read" : "full") : ""}
                        onChange={put}
                        options={[
                          { value: "", label: g.restrict_users ? t("No access") : t("Same as everyone") },
                          { value: "read", label: t("Read-only") },
                          { value: "full", label: t("Read and write") },
                        ]}
                      />
                    </li>
                  );
                })}
              {!users.some((u) => u.role !== "admin") && <li className="px-3 py-3 text-sm text-muted-foreground">{t("There are only administrators so far.")}</li>}
            </ul>
          </section>
          <section className="space-y-3 border-t pt-4">
            <h3 className="text-sm font-semibold">{t("Limits")}</h3>
            <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
              {limit("rate_limit_per_min", t("Requests per minute"), t("No limit"))}
              {limit("max_concurrency", t("Requests at the same time"), t("No limit"))}
              {limit("timeout_secs", t("Request timeout (seconds)"), t("Same as in Settings"))}
            </div>
          </section>
        </div>
      </SheetContent>
    </Dialog>
  );
}

export function Groups() {
  const { t } = useI18n();
  const { can } = useSession();
  const confirm = useConfirm();
  const q = useApi<Group[]>("/groups");
  const { run, busy } = useAction();
  const [params, setParams] = useSearchParams();
  const [edit, setEdit] = useState<Group | true | null>(null);
  const connect = q.data?.find((g) => g.id === params.get("open"));
  const toggle = (g: Group, enabled: boolean) => run(() => api("PUT", `/groups/${g.id}`, { ...Object.fromEntries(Object.keys(blank).map((k) => [k, (g as any)[k] ?? (blank as any)[k]])), enabled }));
  const remove = async (g: Group) => {
    if (await confirm({ title: t("Delete {name}?", { name: g.name }), text: t("Clients that use this address stop working. Keys made only for it work nowhere."), action: t("Delete"), danger: true })) await run(() => api("DELETE", `/groups/${g.id}`), t("Endpoint deleted"));
  };
  return (
    <>
      <PageHeader title={t("Groups and Endpoints")} hint={t("Each endpoint is one address with its own servers, tools, users and limits.")}>
        {can("admin") && (
          <Button onClick={() => setEdit(true)}>
            <Plus /> {t("Create an endpoint")}
          </Button>
        )}
      </PageHeader>
      <Loaded query={q}>
        {(list) =>
          list.length ? (
            <ul className="grid grid-cols-1 gap-4 lg:grid-cols-2">
              {list.map((g) => (
                <li key={g.id}>
                  <Card className={cn("flex h-full flex-col p-4", !g.enabled && "opacity-75")}>
                    <div className="flex items-start justify-between gap-3">
                      <div className="min-w-0">
                        <h2 className="truncate font-semibold">{g.name}</h2>
                        <p className="text-sm text-muted-foreground">{g.description}</p>
                      </div>
                      {can("admin") && <Switch checked={g.enabled} disabled={busy} aria-label={t("{name}: on or off", { name: g.name })} onCheckedChange={(v) => toggle(g, v)} />}
                    </div>
                    <div className="mt-3 flex items-center gap-1 rounded-lg bg-muted ps-3">
                      <span className="ltr min-w-0 flex-1 truncate font-mono text-[13px] rtl:text-right">{g.url}</span>
                      <CopyButton text={g.url} />
                    </div>
                    <div className="mt-3 flex flex-wrap gap-1.5">
                      <Badge tone="accent">{can("admin") ? t("{n} tools", { n: g.tools }) : t("{n} tools for you", { n: g.my_tools })}</Badge>
                      <Badge>{g.include_all ? t("All servers") : t("{n} servers", { n: g.servers.length })}</Badge>
                      {g.read_only && <Badge>{t("Read-only")}</Badge>}
                      {g.restrict_users && <Badge>{t("Only chosen users")}</Badge>}
                      {g.rate_limit_per_min > 0 && <Badge>{t("{n} requests per minute", { n: g.rate_limit_per_min })}</Badge>}
                      {!g.enabled && <Badge tone="warning">{t("Off")}</Badge>}
                    </div>
                    {g.read_only && g.tools === 0 && (
                      <Notice className="mt-3">{t("Nothing is offered yet, because no tool is confirmed as read-only. An administrator does that in the Tools Explorer.")}</Notice>
                    )}
                    <div className="mt-auto flex gap-2 pt-4">
                      <Button size="sm" onClick={() => setParams({ open: g.id })}>
                        <Cable /> {t("Connect a client")}
                      </Button>
                      {can("admin") && (
                        <>
                          <Button size="sm" variant="outline" onClick={() => setEdit(g)}>
                            <Pencil /> {t("Change")}
                          </Button>
                          {g.id !== "default" && (
                            <Button size="icon-sm" variant="ghost" aria-label={t("Delete {name}?", { name: g.name })} onClick={() => remove(g)}>
                              <Trash2 className="text-destructive" />
                            </Button>
                          )}
                        </>
                      )}
                    </div>
                  </Card>
                </li>
              ))}
            </ul>
          ) : (
            <Card>
              <Empty icon={Route} title={t("There is no endpoint you can use.")} />
            </Card>
          )
        }
      </Loaded>
      {edit && <Editor group={edit === true ? undefined : edit} onClose={() => setEdit(null)} />}
      {connect && <Connect group={connect} onClose={() => setParams({})} />}
    </>
  );
}
