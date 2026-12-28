import { FileJson, Globe, KeyRound, type LucideIcon, PlugZap, Plus, Radio, Terminal, Trash2, X } from "lucide-react";
import { type ReactNode, useState } from "react";
import { type Kind, type RestOperation, type Server, type ServerConfig, api, errorText, useAction } from "@/lib/api";
import { mark, useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";
import { CodeBlock, Field, ListEditor, Notice, PasswordInput, Row } from "./common";
import { Badge } from "./ui/badge";
import { Button } from "./ui/button";
import { Checkbox, Select, Switch, Tip } from "./ui/controls";
import { Dialog, SheetContent } from "./ui/dialog";
import { Input, Textarea } from "./ui/input";

type Pair = { name: string; value: string; secret: boolean; stored: boolean };
export const emptyConfig: ServerConfig = {
  command: "", args: [], env: {}, url: "", headers: {}, variables: {}, oauth: false, oauth_client_id: "", oauth_scopes: [], openapi_url: "", operations: [], allow_lan: false, lazy: true,
  isolation: "shared", pool_size: 1, prefix: null, connect_timeout_secs: null, call_timeout_secs: null, idle_shutdown_secs: null, max_concurrency: null,
};

const kinds: { kind: Kind; label: string; hint: string; icon: LucideIcon }[] = [
  { kind: "stdio", label: mark("Local program"), hint: mark("npx, uvx, Docker or an executable on this machine"), icon: Terminal },
  { kind: "http", label: mark("Remote server"), hint: mark("Streamable HTTP, the current MCP standard"), icon: Globe },
  { kind: "sse", label: mark("Older remote server"), hint: mark("HTTP + SSE, for servers that have not moved on"), icon: Radio },
  { kind: "rest", label: mark("REST API"), hint: mark("Turn web requests or an OpenAPI document into tools"), icon: FileJson },
];

const toPairs = (plain: Record<string, string> = {}, secret: string[] = []): Pair[] => [
  ...Object.entries(plain).map(([name, value]) => ({ name, value, secret: false, stored: false })),
  ...secret.map((name) => ({ name, value: "", secret: true, stored: true })),
];
const plainOf = (p: Pair[]) => Object.fromEntries(p.filter((x) => x.name.trim() && !x.secret).map((x) => [x.name.trim(), x.value]));
const secretOf = (p: Pair[]) => Object.fromEntries(p.filter((x) => x.name.trim() && x.secret).map((x) => [x.name.trim(), x.stored && !x.value ? null : x.value]));

function PairsEditor({ value, onChange, names, addLabel }: { value: Pair[]; onChange: (v: Pair[]) => void; names: string; addLabel: string }) {
  const { t } = useI18n();
  const set = (i: number, p: Partial<Pair>) => onChange(value.map((x, j) => (j === i ? { ...x, ...p } : x)));
  return (
    <div className="space-y-2">
      {value.map((p, i) => (
        <div key={i} className="flex flex-wrap items-center gap-2 sm:flex-nowrap">
          <Input value={p.name} placeholder={names} aria-label={names} className="ltr font-mono text-[13px] sm:w-44" disabled={p.stored} onChange={(e) => set(i, { name: e.target.value })} />
          {p.secret ? (
            <PasswordInput
              value={p.value}
              className="flex-1"
              placeholder={p.stored ? t("Saved. Type to replace it.") : t("Value")}
              aria-label={t("Value")}
              autoComplete="off"
              onChange={(e) => set(i, { value: e.target.value })}
            />
          ) : (
            <Input value={p.value} placeholder={t("Value")} aria-label={t("Value")} className="ltr flex-1 font-mono text-[13px]" onChange={(e) => set(i, { value: e.target.value })} />
          )}
          <Tip text={t("Secret: stored encrypted and never shown again")}>
            <Button
              variant={p.secret ? "secondary" : "ghost"}
              size="icon"
              aria-pressed={p.secret}
              aria-label={t("Secret: stored encrypted and never shown again")}
              className={cn(p.secret && "text-primary")}
              disabled={p.stored}
              onClick={() => set(i, { secret: !p.secret })}
            >
              <KeyRound />
            </Button>
          </Tip>
          <Button variant="ghost" size="icon" aria-label={t("Remove")} onClick={() => onChange(value.filter((_, j) => j !== i))}>
            <X />
          </Button>
        </div>
      ))}
      <Button variant="outline" size="sm" onClick={() => onChange([...value, { name: "", value: "", secret: true, stored: false }])}>
        <Plus /> {addLabel}
      </Button>
    </div>
  );
}

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="space-y-4 border-t pt-4 first:border-0 first:pt-0">
      <h3 className="text-sm font-semibold">{title}</h3>
      {children}
    </section>
  );
}

function OperationEditor({ value, onSave, onCancel }: { value: RestOperation; onSave: (o: RestOperation) => void; onCancel: () => void }) {
  const { t } = useI18n();
  const [o, setO] = useState(value);
  const [query, setQuery] = useState(value.parameters.filter((p) => p.in === "query").map((p) => p.name));
  const [body, setBody] = useState(value.body ? JSON.stringify(value.body, null, 2) : "");
  const [error, setError] = useState("");
  const save = () => {
    let schema: unknown;
    try {
      schema = body.trim() ? JSON.parse(body) : null;
    } catch {
      return setError(t("The body schema is not valid JSON"));
    }
    if (!/^[A-Za-z0-9_-]{1,64}$/.test(o.name)) return setError(t("The tool name uses letters, digits, - and _"));
    if (!o.path.startsWith("/")) return setError(t("The path starts with /"));
    const known = new Map(value.parameters.map((p) => [`${p.in}:${p.name}`, p]));
    const keep = (location: string, name: string, required: boolean) => known.get(`${location}:${name}`) ?? { name, in: location, required, description: "", schema: { type: "string" } };
    const parameters = [
      ...[...o.path.matchAll(/\{([^}]+)\}/g)].map((m) => keep("path", m[1]!, true)),
      ...query.filter((q) => q.trim()).map((q) => keep("query", q.trim(), false)),
      ...value.parameters.filter((p) => p.in === "header"),
    ];
    onSave({ ...o, parameters, body: schema, body_required: schema ? (value.body_required ?? true) : false });
  };
  return (
    <div className="space-y-3 rounded-lg border p-3">
      {error && <Notice tone="bad">{error}</Notice>}
      <div className="grid gap-3 sm:grid-cols-[7rem_1fr]">
        <Field label={t("Method")}>
          {(id) => <Select id={id} value={o.method} onChange={(method) => setO({ ...o, method })} options={["GET", "POST", "PUT", "PATCH", "DELETE"].map((m) => ({ value: m, label: m }))} />}
        </Field>
        <Field label={t("Path")}>{(id) => <Input id={id} value={o.path} placeholder="/items/{id}" className="ltr font-mono text-[13px]" onChange={(e) => setO({ ...o, path: e.target.value })} />}</Field>
      </div>
      <Field label={t("Tool name")}>{(id) => <Input id={id} value={o.name} placeholder="get_item" className="ltr font-mono text-[13px]" onChange={(e) => setO({ ...o, name: e.target.value })} />}</Field>
      <Field label={t("Description")} hint={t("Assistants read this to decide when to use the tool.")}>
        {(id) => <Input id={id} value={o.description} onChange={(e) => setO({ ...o, description: e.target.value })} />}
      </Field>
      <Field label={t("Query parameters")}>{(id) => <ListEditor id={id} value={query} onChange={setQuery} placeholder="limit" addLabel={t("Add parameter")} />}</Field>
      {o.method !== "GET" && (
        <Field label={t("Body, as JSON Schema")}>
          {(id) => <Textarea id={id} value={body} onChange={(e) => setBody(e.target.value)} placeholder='{"type":"object","properties":{"name":{"type":"string"}}}' className="ltr font-mono text-[13px]" />}
        </Field>
      )}
      <div className="flex justify-end gap-2">
        <Button size="sm" variant="outline" onClick={onCancel}>
          {t("Cancel")}
        </Button>
        <Button size="sm" onClick={save}>
          {t("Use this tool")}
        </Button>
      </div>
    </div>
  );
}

const newOperation: RestOperation = { name: "", description: "", method: "GET", path: "/", parameters: [] };

export function ServerEditor({ server, onClose, onSaved }: { server?: Server; onClose: () => void; onSaved?: (id: string) => void }) {
  const { t } = useI18n();
  const { run, busy } = useAction();
  const old = server?.config ?? emptyConfig;
  const [kind, setKind] = useState<Kind>(server?.kind ?? "stdio");
  const [name, setName] = useState(server?.name ?? "");
  const [slug, setSlug] = useState(server?.slug ?? "");
  const [description, setDescription] = useState(server?.description ?? "");
  const [c, setC] = useState<ServerConfig>({ ...old });
  const [env, setEnv] = useState(toPairs(old.env, server?.secret_names?.env));
  const [headers, setHeaders] = useState(toPairs(old.headers, server?.secret_names?.headers));
  const [variables, setVariables] = useState(toPairs(old.variables, server?.secret_names?.variables));
  const [clientSecret, setClientSecret] = useState("");
  const [advanced, setAdvanced] = useState(false);
  const [api_, setApi] = useState({ url: old.openapi_url, text: "", busy: false, error: "", skipped: [] as string[] });
  const [found, setFound] = useState<RestOperation[]>(old.operations);
  const [editing, setEditing] = useState<number | null>(null);
  const [tested, setTested] = useState<{ ok?: any; error?: string } | null>(null);
  const [testing, setTesting] = useState(false);
  const set = (p: Partial<ServerConfig>) => setC((c) => ({ ...c, ...p }));
  const remote = kind !== "stdio";

  const body = () => ({
    id: server?.id,
    name: name.trim(),
    slug: slug.trim() || null,
    description,
    kind,
    enabled: server?.enabled ?? true,
    config: {
      ...c,
      args: kind === "stdio" ? c.args : [],
      command: kind === "stdio" ? c.command.trim() : "",
      url: remote ? c.url.trim() : "",
      env: kind === "stdio" ? plainOf(env) : {},
      headers: remote ? plainOf(headers) : {},
      variables: plainOf(variables),
      oauth_scopes: c.oauth_scopes.map((s) => s.trim()).filter(Boolean),
      openapi_url: kind === "rest" ? api_.url.trim() : "",
      operations: kind === "rest" ? c.operations : [],
      oauth: remote && kind !== "rest" && c.oauth,
      lazy: kind === "stdio" && c.lazy,
    },
    secrets: { env: kind === "stdio" ? secretOf(env) : {}, headers: remote ? secretOf(headers) : {}, variables: secretOf(variables), oauth_client_secret: clientSecret || null },
  });
  const test = async () => {
    setTesting(true);
    setTested(null);
    try {
      setTested({ ok: await api("POST", "/servers/test", { ...body(), name: name.trim() || "test" }) });
    } catch (e) {
      setTested({ error: errorText(e) });
    }
    setTesting(false);
  };
  const save = async () => {
    const r = await run(() => (server ? api("PUT", `/servers/${server.id}`, body()) : api("POST", "/servers", body())), server ? t("Saved") : t("Server added"));
    if (r) {
      onClose();
      onSaved?.(server?.id ?? r.id);
    }
  };
  const read = async () => {
    setApi({ ...api_, busy: true, error: "" });
    try {
      const r = await api("POST", "/openapi/preview", { url: api_.url.trim() || null, text: api_.text || null, allow_lan: c.allow_lan });
      setFound(r.operations);
      set({ operations: r.operations, url: c.url || r.base_url });
      if (!name) setName(r.title.slice(0, 80));
      if (!headers.length) setHeaders(r.auth.map((a: any) => ({ name: a.header, value: a.prefix, secret: true, stored: false })));
      setApi((a) => ({ ...a, busy: false, skipped: r.skipped }));
    } catch (e) {
      setApi((a) => ({ ...a, busy: false, error: errorText(e) }));
    }
  };
  const on = new Set(c.operations.map((o) => o.name));
  const num = (key: "connect_timeout_secs" | "call_timeout_secs" | "idle_shutdown_secs" | "max_concurrency", label: string, hint?: string) => (
    <Field label={label} hint={hint}>
      {(id) => (
        <Input id={id} type="number" min={key === "idle_shutdown_secs" ? 0 : 1} value={c[key] ?? ""} placeholder={t("Same as in Settings")} onChange={(e) => set({ [key]: e.target.value === "" ? null : Number(e.target.value) })} />
      )}
    </Field>
  );

  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <SheetContent
        title={server ? t("Change {name}", { name: server.name }) : t("Add a server")}
        // A click outside must not throw away a long form.
        onInteractOutside={(e) => e.preventDefault()}
        footer={
          <>
            <Button variant="outline" onClick={test} busy={testing} className="me-auto">
              <PlugZap /> {t("Test connection")}
            </Button>
            <Button variant="ghost" onClick={onClose}>
              {t("Cancel")}
            </Button>
            <Button onClick={save} busy={busy} disabled={!name.trim()}>
              {server ? t("Save") : t("Add server")}
            </Button>
          </>
        }
      >
        <div className="space-y-6">
          {tested && (
            <Notice tone={tested.ok ? "info" : "bad"}>
              {tested.ok ? (
                <>
                  <p className="font-medium">
                    {t("It works: {name} offers {n} tools", { name: tested.ok.server_name ?? name, n: tested.ok.tools.length })}
                  </p>
                  <p className="ltr font-mono text-xs">{tested.ok.tools.slice(0, 30).map((x: any) => x.name).join(", ")}</p>
                </>
              ) : (
                <p>{tested.error}</p>
              )}
            </Notice>
          )}
          <div role="radiogroup" aria-label={t("Type")} className="grid grid-cols-1 gap-2 sm:grid-cols-2">
            {kinds.map((k) => (
              <button
                key={k.kind}
                type="button"
                role="radio"
                aria-checked={kind === k.kind}
                onClick={() => setKind(k.kind)}
                className={cn("flex items-start gap-3 rounded-lg border p-3 text-start outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring", kind === k.kind && "border-primary bg-accent hover:bg-accent")}
              >
                <k.icon className="mt-0.5 size-4 shrink-0 text-primary" />
                <span>
                  <span className="block text-sm font-medium">{t(k.label)}</span>
                  <span className="text-[13px] text-muted-foreground">{t(k.hint)}</span>
                </span>
              </button>
            ))}
          </div>

          {kind === "rest" && (
            <Section title={t("OpenAPI document")}>
              {api_.error && <Notice tone="bad">{api_.error}</Notice>}
              <Field label={t("Address of the document")} hint={t("Optional. You can also paste the document, or add tools by hand.")}>
                {(id) => <Input id={id} value={api_.url} placeholder="https://api.example.com/openapi.json" className="ltr font-mono text-[13px]" onChange={(e) => setApi({ ...api_, url: e.target.value })} />}
              </Field>
              <Field label={t("Or paste it here (JSON or YAML)")}>{(id) => <Textarea id={id} value={api_.text} className="ltr font-mono text-[13px]" onChange={(e) => setApi({ ...api_, text: e.target.value })} />}</Field>
              <Button variant="outline" onClick={read} busy={api_.busy} disabled={!api_.url.trim() && !api_.text.trim()}>
                {t("Read the document")}
              </Button>
              {api_.skipped.length > 0 && (
                <Notice tone="warning">
                  {t("{n} operations were left out:", { n: api_.skipped.length })} <span className="ltr">{api_.skipped.slice(0, 8).join("; ")}</span>
                </Notice>
              )}
            </Section>
          )}

          <Section title={t("Connection")}>
            <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
              <Field label={t("Name")} required>
                {(id) => <Input id={id} value={name} maxLength={80} onChange={(e) => setName(e.target.value)} />}
              </Field>
              <Field label={t("Short name")} hint={t("Goes in front of tool names. Made from the name when empty.")}>
                {(id) => <Input id={id} value={slug} maxLength={32} placeholder={name.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "") || "github"} className="ltr font-mono text-[13px]" onChange={(e) => setSlug(e.target.value)} />}
              </Field>
            </div>
            {kind === "stdio" ? (
              <>
                <Field label={t("Program")} required hint={t("Only programs on the allowlist in Settings, Security can run. No shell is involved.")}>
                  {(id) => <Input id={id} value={c.command} placeholder="npx" className="ltr font-mono text-[13px]" onChange={(e) => set({ command: e.target.value })} />}
                </Field>
                <Field label={t("Arguments")} hint={t("One per line. Give packages an exact version, such as name@1.2.3.")}>
                  {(id) => <Textarea id={id} rows={4} value={c.args.join("\n")} placeholder={"-y\n@modelcontextprotocol/server-memory@2026.8.31"} className="ltr font-mono text-[13px]" onChange={(e) => set({ args: e.target.value === "" ? [] : e.target.value.split("\n") })} />}
                </Field>
                <Field label={t("Environment variables")}>{() => <PairsEditor value={env} onChange={setEnv} names="API_KEY" addLabel={t("Add variable")} />}</Field>
                {c.command.trim() && (
                  <div className="space-y-1.5">
                    <p className="text-sm font-medium">{t("This runs on the server:")}</p>
                    <CodeBlock code={[c.command, ...c.args].map((a) => (/[\s"']/.test(a) ? JSON.stringify(a) : a)).join(" ")} />
                  </div>
                )}
              </>
            ) : (
              <>
                <Field label={kind === "rest" ? t("Base address") : t("Address")} required>
                  {(id) => <Input id={id} value={c.url} placeholder={kind === "rest" ? "https://api.example.com/v1" : kind === "sse" ? "https://example.com/sse" : "https://example.com/mcp"} className="ltr font-mono text-[13px]" onChange={(e) => set({ url: e.target.value })} />}
                </Field>
                <Field label={t("Headers")} hint={t("For a bearer token, use the header Authorization with the value “Bearer your-token”.")}>
                  {() => <PairsEditor value={headers} onChange={setHeaders} names="Authorization" addLabel={t("Add header")} />}
                </Field>
                <Row label={t("Allow private network addresses")} hint={t("Needed for servers on your own network. The allowed networks are set in Settings, Security.")}>
                  {(id) => <Switch id={id} checked={c.allow_lan} onCheckedChange={(allow_lan) => set({ allow_lan })} />}
                </Row>
              </>
            )}
          </Section>

          {(kind === "http" || kind === "sse") && (
            <Section title={t("Sign-in")}>
              <Row label={t("Sign in with OAuth")} hint={t("After saving, open the server and press Sign in. The hub keeps the sign-in encrypted and renews it.")}>
                {(id) => <Switch id={id} checked={c.oauth} onCheckedChange={(oauth) => set({ oauth })} />}
              </Row>
              {c.oauth && (
                <>
                  <p className="text-[13px] text-muted-foreground">{t("Most servers register the hub by themselves. Fill these in only when the provider gave them to you.")}</p>
                  <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                    <Field label={t("Client ID")}>{(id) => <Input id={id} value={c.oauth_client_id} className="ltr font-mono text-[13px]" onChange={(e) => set({ oauth_client_id: e.target.value })} />}</Field>
                    <Field label={t("Client secret")}>
                      {(id) => <PasswordInput id={id} value={clientSecret} placeholder={server?.secret_names?.oauth_client_secret ? t("Saved. Type to replace it.") : ""} autoComplete="off" onChange={(e) => setClientSecret(e.target.value)} />}
                    </Field>
                  </div>
                  <Field label={t("Scopes")}>{(id) => <ListEditor id={id} value={c.oauth_scopes} onChange={(oauth_scopes) => set({ oauth_scopes })} placeholder="read" addLabel={t("Add scope")} />}</Field>
                </>
              )}
            </Section>
          )}

          {kind === "rest" && (
            <Section title={t("Tools ({n} of {total} on)", { n: c.operations.length, total: found.length })}>
              {found.length > 0 && (
                <ul className="max-h-96 space-y-1 overflow-y-auto">
                  {found.map((o, i) => (
                    <li key={i}>
                      {editing === i ? (
                        <OperationEditor
                          value={o}
                          onCancel={() => setEditing(null)}
                          onSave={(n) => {
                            setFound(found.map((x, j) => (j === i ? n : x)));
                            set({ operations: [...c.operations.filter((x) => x.name !== o.name), n] });
                            setEditing(null);
                          }}
                        />
                      ) : (
                        <div className="flex items-center gap-3 rounded-lg px-2 py-1.5 hover:bg-muted">
                          <Checkbox
                            checked={on.has(o.name)}
                            aria-label={o.name}
                            onCheckedChange={(v) => set({ operations: v ? [...c.operations, o] : c.operations.filter((x) => x.name !== o.name) })}
                          />
                          <Badge className="ltr w-14 justify-center">{o.method}</Badge>
                          <button type="button" className="min-w-0 flex-1 text-start text-sm" onClick={() => setEditing(i)}>
                            <span className="ltr font-mono text-[13px]">{o.name}</span>
                            <span className="ltr block truncate text-xs text-muted-foreground rtl:text-right">{o.path}</span>
                          </button>
                          <Button
                            variant="ghost"
                            size="icon-sm"
                            aria-label={t("Remove")}
                            onClick={() => {
                              setFound(found.filter((_, j) => j !== i));
                              set({ operations: c.operations.filter((x) => x.name !== o.name) });
                            }}
                          >
                            <Trash2 />
                          </Button>
                        </div>
                      )}
                    </li>
                  ))}
                </ul>
              )}
              {editing === -1 ? (
                <OperationEditor
                  value={newOperation}
                  onCancel={() => setEditing(null)}
                  onSave={(n) => {
                    setFound([...found, n]);
                    set({ operations: [...c.operations, n] });
                    setEditing(null);
                  }}
                />
              ) : (
                <Button variant="outline" size="sm" onClick={() => setEditing(-1)}>
                  <Plus /> {t("Add a tool by hand")}
                </Button>
              )}
            </Section>
          )}

          <section className="border-t pt-4">
            <button type="button" className="text-sm font-semibold text-primary underline-offset-4 hover:underline" aria-expanded={advanced} onClick={() => setAdvanced(!advanced)}>
              {advanced ? t("Hide advanced options") : t("Show advanced options")}
            </button>
            {advanced && (
              <div className="mt-4 space-y-4">
                <Field label={t("Description")}>{(id) => <Input id={id} value={description} onChange={(e) => setDescription(e.target.value)} />}</Field>
                {kind === "stdio" && (
                  <Row label={t("Start on first use")} hint={t("Saves memory: the program starts with the first request and stops when idle.")}>
                    {(id) => <Switch id={id} checked={c.lazy} onCheckedChange={(lazy) => set({ lazy })} />}
                  </Row>
                )}
                <Field label={t("Sharing")} hint={c.isolation === "session" ? t("Safer for servers that remember things between calls. Uses more memory.") : t("Fastest. All clients use the same connections.")}>
                  {(id) => (
                    <Select
                      id={id}
                      value={c.isolation}
                      onChange={(v) => set({ isolation: v as "shared" | "session" })}
                      options={[
                        { value: "shared", label: t("One connection shared by all clients") },
                        { value: "session", label: t("A separate connection for every client") },
                      ]}
                    />
                  )}
                </Field>
                <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
                  {c.isolation === "shared" && (
                    <Field label={t("Parallel connections")}>{(id) => <Input id={id} type="number" min={1} max={32} value={c.pool_size || 1} onChange={(e) => set({ pool_size: Number(e.target.value) })} />}</Field>
                  )}
                  {num("max_concurrency", t("Requests at the same time"))}
                  {num("connect_timeout_secs", t("Connection timeout (seconds)"))}
                  {num("call_timeout_secs", t("Request timeout (seconds)"))}
                  {num("idle_shutdown_secs", t("Stop when idle for (seconds)"), t("0 keeps it running."))}
                </div>
                <Row label={t("Tool names without prefix")} hint={t("Shows this server's tools under their own names. Names that clash still get a prefix.")}>
                  {(id) => <Switch id={id} checked={c.prefix === ""} onCheckedChange={(v) => set({ prefix: v ? "" : null })} />}
                </Row>
                <Field label={t("Placeholders")} hint={t("Values for {name} in the address, headers and arguments.", { name: "{name}" })}>
                  {() => <PairsEditor value={variables} onChange={setVariables} names="tenant" addLabel={t("Add placeholder")} />}
                </Field>
              </div>
            )}
          </section>
        </div>
      </SheetContent>
    </Dialog>
  );
}
