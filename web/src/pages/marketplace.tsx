import { ChevronLeft, ChevronRight, Database, Heart, KeyRound, PackageSearch, Pencil, Plus, RotateCw, SlidersHorizontal, Store, Trash2 } from "lucide-react";
import { type FormEvent, useEffect, useRef, useState } from "react";
import { useSearchParams } from "react-router";
import { Empty, Field, Loaded, Notice, PageHeader, PasswordInput, Row, SearchInput, Time, useConfirm } from "@/components/common";
import { EntryIcon, EntrySheet } from "@/components/install";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Select, Switch, Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/controls";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { api, type Card as Entry, type Registries, type Registry, useAction, useApi } from "@/lib/api";
import { number } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { categories, packageNames } from "@/lib/labels";
import { useSession } from "@/lib/session";
import { cn } from "@/lib/utils";

const FILTERS = ["q", "category", "registry_id", "package", "transport", "status", "sort", "favorites", "installed", "installable", "no_auth"] as const;

function Tile({ e, onOpen }: { e: Entry; onOpen: () => void }) {
  const { t } = useI18n();
  const { run } = useAction();
  const outdated = e.installed_version && e.version && e.installed_version !== e.version;
  return (
    <li className="relative flex flex-col rounded-xl border bg-card p-4 focus-within:ring-2 focus-within:ring-ring hover:border-input">
      <div className="flex items-start gap-3">
        <EntryIcon entry={e} />
        <div className="min-w-0 flex-1">
          <button type="button" onClick={onOpen} className="block w-full truncate text-start font-medium outline-none after:absolute after:inset-0 after:rounded-xl">
            {e.title}
          </button>
          <p className="ltr truncate text-[13px] text-muted-foreground rtl:text-right">{e.publisher}</p>
        </div>
        <Button
          variant="ghost"
          size="icon-sm"
          className="relative z-10 -me-1.5 -mt-1"
          aria-pressed={e.favorite}
          aria-label={e.favorite ? t("Remove from favorites") : t("Add to favorites")}
          onClick={() => run(() => api("POST", "/marketplace/favorite", { registry: e.registry_id, name: e.name, favorite: !e.favorite }))}
        >
          <Heart className={cn("text-muted-foreground", e.favorite && "fill-current text-destructive")} />
        </Button>
      </div>
      <p className="mt-2.5 line-clamp-2 min-h-[2.6em] text-sm text-muted-foreground rtl:text-right" dir="auto">
        {e.description}
      </p>
      <div className="mt-3 flex flex-wrap items-center gap-1.5">
        {e.status !== "active" && <Badge tone="warning">{e.status === "deprecated" ? t("Deprecated") : t("Deleted")}</Badge>}
        {e.installed_id && <Badge tone={outdated ? "warning" : "good"}>{outdated ? t("Installed {v}", { v: e.installed_version! }) : t("Installed")}</Badge>}
        {[...new Set([...e.packages, ...e.transports.filter((x) => x !== "stdio")])].slice(0, 3).map((p) => (
          <Badge key={p}>{packageNames[p] ?? p}</Badge>
        ))}
        {e.needs_auth && (
          <span title={t("Needs credentials")}>
            <KeyRound className="size-3.5 text-muted-foreground" aria-label={t("Needs credentials")} />
          </span>
        )}
        <span className="ltr ms-auto max-w-24 truncate text-xs text-muted-foreground">{e.version}</span>
      </div>
    </li>
  );
}

function Browse() {
  const { t } = useI18n();
  const { can } = useSession();
  const [params, setParams] = useSearchParams();
  const [text, setText] = useState(params.get("q") ?? "");
  const [open, setOpen] = useState(false);
  const page = Number(params.get("page") ?? 0);
  const facets = useApi<any>("/marketplace/facets");
  const query = new URLSearchParams();
  for (const k of FILTERS) {
    const v = params.get(k);
    if (v) query.set(k === "registry_id" ? "registry" : k, v);
  }
  query.set("page", String(page));
  const q = useApi<{ total: number; size: number; items: Entry[] }>(`/marketplace?${query}`, { keep: true });
  const { run, busy } = useAction();
  const set = (k: string, v: string) => {
    // The address bar is ahead of `params` while a click is still being shown.
    const n = new URLSearchParams(window.location.search);
    if ((n.get(k) ?? "") === v) return;
    if (v) n.set(k, v);
    else n.delete(k);
    if (k !== "page") n.delete("page");
    setParams(n, { replace: true });
  };
  const latest = useRef(set);
  useEffect(() => {
    latest.current = set;
  });
  useEffect(() => {
    const id = setTimeout(() => latest.current("q", text.trim()), 250);
    return () => clearTimeout(id);
  }, [text]);
  const flag = (k: string, label: string) => (
    <button
      key={k}
      type="button"
      aria-pressed={params.has(k)}
      onClick={() => set(k, params.has(k) ? "" : "true")}
      className={cn("h-8 rounded-lg border px-3 text-[13px] font-medium outline-none focus-visible:ring-2 focus-visible:ring-ring", params.has(k) ? "border-primary bg-accent text-accent-foreground" : "bg-card hover:bg-muted")}
    >
      {label}
    </button>
  );
  const lookup = async () => {
    const r = await run(() => api("POST", "/marketplace/lookup", { name: text.trim() }));
    if (r) setParams({ registry: r.registry, entry: r.name });
  };
  const cats = (facets.data?.categories ?? []).filter((c: any) => c.count);
  return (
    <div className="gap-6 lg:grid lg:grid-cols-[13rem_1fr]">
      <aside className={cn("mb-4 space-y-4 lg:block", !open && "hidden")}>
        <ul className="space-y-0.5" aria-label={t("Categories")}>
          {[{ id: "", count: null }, ...cats].map((c: any) => (
            <li key={c.id}>
              <button
                type="button"
                aria-pressed={(params.get("category") ?? "") === c.id}
                onClick={() => set("category", c.id)}
                className={cn("flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-start text-sm outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring", (params.get("category") ?? "") === c.id && "bg-accent font-medium text-accent-foreground")}
              >
                {c.id ? t(categories[c.id] ?? c.id) : t("All categories")}
                {c.count != null && <span className="text-xs text-muted-foreground tabular-nums">{number(c.count)}</span>}
              </button>
            </li>
          ))}
        </ul>
        <Field label={t("Package")}>
          {(id) => <Select id={id} value={params.get("package") ?? ""} onChange={(v) => set("package", v)} options={[{ value: "", label: t("Any") }, ...(facets.data?.packages ?? []).map((p: any) => ({ value: p.id, label: `${packageNames[p.id] ?? p.id} (${number(p.count)})` }))]} />}
        </Field>
        <Field label={t("Transport")}>
          {(id) => <Select id={id} value={params.get("transport") ?? ""} onChange={(v) => set("transport", v)} options={[{ value: "", label: t("Any") }, ...["stdio", "streamable-http", "sse"].map((p) => ({ value: p, label: packageNames[p] }))]} />}
        </Field>
        {(facets.data?.registries?.length ?? 0) > 1 && (
          <Field label={t("Catalog")}>
            {(id) => <Select id={id} value={params.get("registry_id") ?? ""} onChange={(v) => set("registry_id", v)} options={[{ value: "", label: t("All catalogs") }, ...facets.data.registries.map((r: any) => ({ value: r.id, label: r.name }))]} />}
          </Field>
        )}
        <Field label={t("Status")}>
          {(id) => <Select id={id} value={params.get("status") ?? ""} onChange={(v) => set("status", v)} options={[{ value: "", label: t("Active") }, { value: "deprecated", label: t("Deprecated") }, { value: "any", label: t("Any") }]} />}
        </Field>
        <p className="text-xs text-muted-foreground">{t("Categories are the hub's guess from the description. The registry has none.")}</p>
      </aside>
      <div className="min-w-0">
        <div className="mb-3 flex flex-wrap items-center gap-2">
          <SearchInput value={text} onChange={setText} placeholder={t("Search the catalog")} className="sm:w-80" />
          <Button variant="outline" className="lg:hidden" aria-expanded={open} onClick={() => setOpen(!open)}>
            <SlidersHorizontal /> {t("Filters")}
          </Button>
          <Select
            className="w-44"
            aria-label={t("Sort")}
            value={params.get("sort") ?? ""}
            onChange={(v) => set("sort", v)}
            options={[
              { value: "", label: text ? t("Best match") : t("Recently updated") },
              { value: "newest", label: t("Newest") },
              { value: "name", label: t("Name") },
              ...(text ? [{ value: "updated", label: t("Recently updated") }] : []),
            ]}
          />
        </div>
        <div className="mb-4 flex flex-wrap items-center gap-2">
          {flag("installable", t("One-click install"))}
          {flag("no_auth", t("No credentials needed"))}
          {flag("favorites", t("Favorites"))}
          {flag("installed", t("Installed"))}
          <span className="ms-auto text-sm text-muted-foreground tabular-nums">{q.data && t("{n} results", { n: number(q.data.total) })}</span>
        </div>
        <Loaded query={q}>
          {(r) =>
            r.items.length ? (
              <>
                <ul className={cn("grid grid-cols-1 gap-3 sm:grid-cols-2 xl:grid-cols-3", q.isPlaceholderData && "opacity-60")}>
                  {r.items.map((e) => (
                    <Tile
                      key={e.registry_id + e.name}
                      e={e}
                      onOpen={() => {
                        const n = new URLSearchParams(window.location.search);
                        n.set("registry", e.registry_id);
                        n.set("entry", e.name);
                        setParams(n);
                      }}
                    />
                  ))}
                </ul>
                {r.total > r.size && (
                  <div className="mt-5 flex items-center justify-center gap-3 text-sm">
                    <Button variant="outline" size="icon" disabled={page === 0} aria-label={t("Previous page")} onClick={() => set("page", String(page - 1 || ""))}>
                      <ChevronLeft className="rtl:rotate-180" />
                    </Button>
                    <span className="tabular-nums">{t("Page {n} of {total}", { n: number(page + 1), total: number(Math.ceil(r.total / r.size)) })}</span>
                    <Button variant="outline" size="icon" disabled={(page + 1) * r.size >= r.total} aria-label={t("Next page")} onClick={() => set("page", String(page + 1))}>
                      <ChevronRight className="rtl:rotate-180" />
                    </Button>
                  </div>
                )}
              </>
            ) : (
              <Card>
                <Empty icon={Store} title={facets.data && !cats.length ? t("The catalog is empty. The first sync may still be running.") : t("Nothing matches")}>
                  {text && can("operator") && (
                    <Button variant="outline" onClick={lookup} busy={busy}>
                      <PackageSearch /> {t("Look for “{name}” on PyPI", { name: text })}
                    </Button>
                  )}
                </Empty>
              </Card>
            )
          }
        </Loaded>
      </div>
    </div>
  );
}

function RegistryForm({ registry, onClose }: { registry?: Registry; onClose: () => void }) {
  const { t } = useI18n();
  const { run, busy } = useAction();
  const [f, setF] = useState({ name: registry?.name ?? "", url: registry?.url ?? "", authorization: "", allow_lan: registry?.allow_lan ?? false });
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    const r = await run(
      () => (registry ? api("PATCH", `/registries/${registry.id}`, { name: registry.builtin ? null : f.name, url: f.url, allow_lan: f.allow_lan, authorization: f.authorization || null }) : api("POST", "/registries", f)),
      registry ? t("Saved") : t("Added. The first sync has started."),
    );
    if (r) onClose();
  };
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent title={registry ? t("Change {name}", { name: registry.name }) : t("Add a registry")} description={t("Any server that speaks the MCP Registry API.")}>
        <form onSubmit={submit} className="space-y-4">
          <Field label={t("Name")}>{(id) => <Input id={id} required disabled={registry?.builtin} value={f.name} onChange={(e) => setF({ ...f, name: e.target.value })} />}</Field>
          <Field label={t("Address")}>{(id) => <Input id={id} required type="url" value={f.url} placeholder="https://registry.example.com" className="ltr" onChange={(e) => setF({ ...f, url: e.target.value })} />}</Field>
          <Field label={t("Authorization header")} hint={t("Optional, such as “Bearer your-token”. Stored encrypted.")}>
            {(id) => <PasswordInput id={id} value={f.authorization} autoComplete="off" placeholder={registry?.has_auth ? t("Saved. Type to replace it.") : ""} onChange={(e) => setF({ ...f, authorization: e.target.value })} />}
          </Field>
          <Row label={t("Allow private network addresses")}>{(id) => <Switch id={id} checked={f.allow_lan} onCheckedChange={(allow_lan) => setF({ ...f, allow_lan })} />}</Row>
          <Button type="submit" busy={busy} className="w-full">
            {registry ? t("Save") : t("Add")}
          </Button>
        </form>
      </DialogContent>
    </Dialog>
  );
}

function Sources() {
  const { t } = useI18n();
  const { can } = useSession();
  const confirm = useConfirm();
  const q = useApi<Registries>("/registries", { every: 5000 });
  const { run, busy } = useAction();
  const [form, setForm] = useState<Registry | true | null>(null);
  return (
    <Loaded query={q}>
      {(r) => (
        <>
          <div className="mb-3 flex flex-wrap items-center justify-between gap-3">
            <p className="text-sm text-muted-foreground">{r.auto_sync ? t("Checks for changes every {n} minutes. Browsing works without internet.", { n: r.interval_minutes }) : t("Automatic sync is off in Settings.")}</p>
            {can("admin") && (
              <Button onClick={() => setForm(true)}>
                <Plus /> {t("Add a registry")}
              </Button>
            )}
          </div>
          <Card>
            <ul className="divide-y">
              {r.items.map((x) => {
                const running = r.progress?.registry === x.id;
                return (
                  <li key={x.id} className="flex flex-wrap items-center gap-x-4 gap-y-3 p-4">
                    <Database className="size-5 text-muted-foreground max-sm:hidden" />
                    <div className="min-w-56 flex-1 text-sm">
                      <p className="flex flex-wrap items-center gap-2 font-medium">
                        {x.name} {running && <Badge tone="accent">{t("Syncing: {n}", { n: number(r.progress!.fetched) })}</Badge>}
                      </p>
                      <p className="ltr truncate text-[13px] text-muted-foreground rtl:text-right">{x.url}</p>
                      {x.kind === "pypi" ? (
                        <p className="text-[13px] text-muted-foreground">{t("PyPI has no public search. Packages are looked up by their exact name.")}</p>
                      ) : (
                        <p className="text-[13px] text-muted-foreground">
                          {t("{n} entries", { n: number(x.entries) })} · {t("last sync")} <Time at={x.last_ok_at} />
                        </p>
                      )}
                      {x.last_error && x.enabled && <p className="text-[13px] text-destructive">{x.last_error}</p>}
                    </div>
                    <div className="flex items-center gap-1.5">
                      {can("operator") && x.kind !== "pypi" && (
                        <Button size="sm" variant="outline" disabled={!x.enabled || running || busy} onClick={() => run(() => api("POST", `/registries/${x.id}/sync`, {}), t("Sync started"))}>
                          <RotateCw className={cn(running && "animate-spin")} /> {t("Sync now")}
                        </Button>
                      )}
                      {can("admin") && (
                        <>
                          {x.kind !== "pypi" && (
                            <Button variant="ghost" size="icon-sm" aria-label={t("Change {name}", { name: x.name })} onClick={() => setForm(x)}>
                              <Pencil />
                            </Button>
                          )}
                          {!x.builtin && (
                            <Button
                              variant="ghost"
                              size="icon-sm"
                              aria-label={t("Remove {name}?", { name: x.name })}
                              onClick={async () => {
                                if (await confirm({ title: t("Remove {name}?", { name: x.name }), text: t("Its catalog entries disappear. Servers you installed from it stay."), action: t("Remove"), danger: true })) await run(() => api("DELETE", `/registries/${x.id}`));
                              }}
                            >
                              <Trash2 />
                            </Button>
                          )}
                          <Switch checked={x.enabled} disabled={busy} aria-label={t("{name}: on or off", { name: x.name })} onCheckedChange={(enabled) => run(() => api("PATCH", `/registries/${x.id}`, { enabled }))} />
                        </>
                      )}
                    </div>
                  </li>
                );
              })}
            </ul>
          </Card>
          <Notice className="mt-4">{t("npm, GitHub and Docker results are packages that call themselves MCP servers. Check them with extra care.")}</Notice>
          {form && <RegistryForm registry={form === true ? undefined : form} onClose={() => setForm(null)} />}
        </>
      )}
    </Loaded>
  );
}

export function Marketplace() {
  const { t } = useI18n();
  const [params, setParams] = useSearchParams();
  const entry = params.get("entry");
  const registry = params.get("registry");
  const close = () => {
    const n = new URLSearchParams(params);
    n.delete("entry");
    n.delete("registry");
    setParams(n);
  };
  return (
    <>
      <PageHeader title={t("MCP Marketplace")} hint={t("Servers from the official MCP Registry and the sources you add. Nothing runs before an administrator approves it.")} />
      <Tabs value={params.get("tab") ?? "browse"} onValueChange={(v) => setParams(v === "browse" ? {} : { tab: v })}>
        <TabsList className="mb-4">
          <TabsTrigger value="browse">{t("Browse")}</TabsTrigger>
          <TabsTrigger value="sources">{t("Sources")}</TabsTrigger>
        </TabsList>
        <TabsContent value="browse">
          <Browse />
        </TabsContent>
        <TabsContent value="sources">
          <Sources />
        </TabsContent>
      </Tabs>
      {entry && registry && <EntrySheet key={registry + entry} registry={registry} name={entry} onClose={close} />}
    </>
  );
}
