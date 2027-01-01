import { BookOpen, Check, LibraryBig, ListChecks, LogIn, Plus, SearchX, Trash2 } from "lucide-react";
import { useDeferredValue, useEffect, useState } from "react";
import { Link, useSearchParams } from "react-router";
import { toast } from "sonner";
import { CodeBlock, Empty, Field, Loaded, Notice, PageHeader, PasswordInput, Row, SearchInput, StateBadge, useConfirm } from "@/components/common";
import { NativeServices } from "@/components/native/library-cards";
import { type Started, useLogin, useSignedIn } from "@/components/login-dialog";
import { ServiceIcon } from "@/components/service-icon";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card } from "@/components/ui/card";
import { Checkbox, Select, Switch } from "@/components/ui/controls";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { api, type Server, useAction, useApi } from "@/lib/api";
import { date } from "@/lib/format";
import { mark, useI18n } from "@/lib/i18n";
import { categories } from "@/lib/labels";
import { useSession } from "@/lib/session";
import { cn } from "@/lib/utils";

type Text<T> = { en: T; ar: T };
type Service = {
  id: string;
  name: string;
  category: string;
  url: string;
  docs: string;
  description: Text<string>;
  registration: "auto" | "own_app" | "client_url" | "closed";
  setup: string | null;
  scopes: string[];
  /** Other entries that this one joins behind a single sign-in. */
  combines: { id: string; short: string; apis: string[] }[];
  variants: { label: string; url: string }[];
  own_address: string | null;
  lan: boolean;
  note: Text<string> | null;
  unconfirmed: boolean;
  allowlist: boolean;
  needs_https: boolean;
  paste_only: boolean;
};
type LibraryData = {
  checked: string;
  categories: string[];
  setups: Record<string, { name: string; url: string; steps: Text<string[]> }>;
  services: Service[];
  sign_in: { direct: string; pasted: string; paste: boolean; https: boolean };
  saved_clients: string[];
};

/** Any server with a login that is not in the list. */
const other: Service = {
  id: "other", name: "", category: "", url: "", docs: "", description: { en: "", ar: "" }, registration: "auto", setup: null, scopes: [], combines: [], variants: [], own_address: "https://mcp.example.com/mcp",
  lan: false, note: null, unconfirmed: false, allowlist: false, needs_https: false, paste_only: false,
};
const variantNames: Record<string, string> = {
  US: mark("United States"),
  EU: mark("European Union"),
  India: mark("India"),
  "Read and change": mark("Read and change"),
  "Read only": mark("Read only"),
  Live: mark("Live account"),
  Sandbox: mark("Test account (sandbox)"),
};

type Readiness = "ready" | "setup" | "blocked";
function readiness(s: Service, lib: LibraryData): Readiness {
  if (s.registration === "closed" || (s.needs_https && !lib.sign_in.https)) return "blocked";
  return s.registration === "own_app" && !lib.saved_clients.includes(s.setup!) ? "setup" : "ready";
}

/** The services of a combined entry that an account uses. */
const chosen = (suite: Service, account: Server) => suite.combines.filter((p) => account.config?.services?.[p.short]).map((p) => p.id);

function Choices({ suite, lib, value, onChange }: { suite: Service; lib: LibraryData; value: string[]; onChange: (v: string[]) => void }) {
  const { t, language } = useI18n();
  const all = suite.combines.map((p) => p.id);
  const apis = suite.combines.filter((p) => value.includes(p.id)).flatMap((p) => p.apis);
  return (
    <fieldset className="space-y-2">
      <div className="flex items-center justify-between gap-3">
        <legend className="contents text-sm font-medium">{t("Services to use")}</legend>
        <Button type="button" size="sm" variant="ghost" onClick={() => onChange(value.length === all.length ? [] : all)}>
          {value.length === all.length ? t("Clear") : t("Choose all")}
        </Button>
      </div>
      <div className="grid gap-2 sm:grid-cols-2">
        {suite.combines.map((p) => {
          const s = lib.services.find((x) => x.id === p.id)!;
          return (
            <label key={p.id} className="flex cursor-pointer items-center gap-3 rounded-lg border p-2.5 hover:bg-muted has-[[data-state=checked]]:border-primary has-[[data-state=checked]]:bg-accent">
              <Checkbox checked={value.includes(p.id)} onCheckedChange={(v) => onChange(v ? [...value, p.id] : value.filter((x) => x !== p.id))} aria-label={s.name} />
              <ServiceIcon id={s.id} name={s.name} className="size-8" />
              <span className="min-w-0">
                <span className="block text-sm font-medium">{s.name}</span>
                <span className="block text-xs text-muted-foreground">{s.description[language]}</span>
              </span>
            </label>
          );
        })}
      </div>
      {lib.services.filter((s) => value.includes(s.id) && s.note).map((s) => (
        <p key={s.id} className="text-[13px] text-muted-foreground">{s.name}: {s.note![language]}</p>
      ))}
      {apis.length > 0 && (
        <p className="text-[13px] text-muted-foreground">
          {t("Every service must also be on in your {name} project.", { name: suite.name })}{" "}
          <a href={`https://console.cloud.google.com/flows/enableapi?apiid=${apis.join(",")}`} target="_blank" rel="noreferrer" className="text-primary underline-offset-4 hover:underline">
            {t("Turn on the chosen services")}
          </a>
        </p>
      )}
    </fieldset>
  );
}

/** Changes what a combined account offers. New permissions need a new sign-in, the rest does not. */
function ChooseDialog({ suite, account, add, lib, onClose, onStarted, onAnother }: { suite: Service; account: Server; add?: string; lib: LibraryData; onClose: () => void; onStarted: (r: Started) => void; onAnother: () => void }) {
  const { t } = useI18n();
  const { busy, run } = useAction();
  const before = chosen(suite, account);
  const [value, setValue] = useState(add && !before.includes(add) ? [...before, add] : before);
  const same = value.length === before.length && value.every((x) => before.includes(x));
  const save = async () => {
    const r = await run(() => api<{ url: string | null; paste: boolean }>("PUT", `/library/accounts/${account.id}`, { services: value }));
    if (!r) return;
    if (r.url) return onStarted({ id: account.id, url: r.url, paste: r.paste });
    onClose();
    await run(() => api("POST", `/servers/${account.id}/refresh`), t("The services of {name} were changed", { name: account.name }));
  };
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent
        className="max-w-xl"
        title={t("Services of {name}", { name: account.name })}
        description={t("One account, one server. A service that is new to this account takes you to {name} once more to agree.", { name: suite.name })}
        footer={
          <>
            <Button variant="outline" onClick={onClose}>{t("Cancel")}</Button>
            <Button type="submit" form="choose-services" busy={busy} disabled={!value.length || same}>{t("Save")}</Button>
          </>
        }
      >
        <form
          id="choose-services"
          className="space-y-5"
          onSubmit={(e) => {
            e.preventDefault();
            void save();
          }}
        >
          <Choices suite={suite} lib={lib} value={value} onChange={setValue} />
          {add && <Button type="button" variant="link" onClick={onAnother}>{t("Use another {name} account instead", { name: suite.name })}</Button>}
        </form>
      </DialogContent>
    </Dialog>
  );
}

function ConnectDialog({ service: s, pick, lib, taken, onClose, onStarted }: { service: Service; pick?: string; lib: LibraryData; taken: string[]; onClose: () => void; onStarted: (r: Started) => void }) {
  const { t, language } = useI18n();
  const { busy, run } = useAction();
  const first = () => {
    if (!s.name || !taken.includes(s.name)) return s.name;
    let n = 2;
    while (taken.includes(`${s.name} ${n}`)) n++;
    return `${s.name} ${n}`;
  };
  const [name, setName] = useState(first);
  const [variant, setVariant] = useState(s.variants[0]?.url ?? "");
  const [address, setAddress] = useState("");
  const [lan, setLan] = useState(s.lan);
  const [client, setClient] = useState("");
  const [secret, setSecret] = useState("");
  const [paste, setPaste] = useState(s.paste_only || lib.sign_in.paste);
  const [another, setAnother] = useState(false);
  const [services, setServices] = useState(pick ? [pick] : s.combines.slice(0, 3).map((p) => p.id));

  const isOther = s.id === "other";
  const setup = s.setup ? lib.setups[s.setup] : undefined;
  const saved = s.setup !== null && lib.saved_clients.includes(s.setup);
  const enter = s.registration === "own_app" && (!saved || another);
  const ownOnly = !s.url && s.own_address !== null;
  const back = paste ? lib.sign_in.pasted : lib.sign_in.direct;
  const ready = name.trim() && (!enter || (client.trim() && secret.trim())) && (!ownOnly || address.trim()) && (!s.combines.length || services.length > 0);
  const scopes = s.combines.length ? [...new Set(lib.services.filter((x) => services.includes(x.id)).flatMap((x) => x.scopes))] : s.scopes;

  const connect = async () => {
    const r = await run(() =>
      api<Started>("POST", `/library/${s.id}/connect`, { name, url: address.trim() || variant || null, allow_lan: lan && !!address.trim(), client_id: client, client_secret: secret, paste, services: s.combines.length ? services : [] }),
    );
    if (r) onStarted(r);
  };
  const clientFields = (
    <div className="grid gap-4 sm:grid-cols-2">
      <Field label={t("Client ID")} required={enter}>
        {(id) => <Input id={id} value={client} onChange={(e) => setClient(e.target.value)} className="ltr" autoComplete="off" spellCheck={false} />}
      </Field>
      <Field label={t("Client secret")} required={enter}>
        {(id) => <PasswordInput id={id} value={secret} onChange={(e) => setSecret(e.target.value)} autoComplete="new-password" />}
      </Field>
    </div>
  );
  const steps = setup && (
    <>
      <ol className="list-decimal space-y-2 ps-5 text-sm marker:text-muted-foreground">
        {setup.steps[language].map((x) => (
          <li key={x}>{x}</li>
        ))}
      </ol>
      <div className="flex flex-wrap gap-x-5 gap-y-1 text-sm">
        <a href={setup.url} target="_blank" rel="noreferrer" className="text-primary underline-offset-4 hover:underline">
          {t("Open {name}", { name: setup.name })}
        </a>
        <a href={s.docs} target="_blank" rel="noreferrer" className="text-primary underline-offset-4 hover:underline">
          {t("Read the provider's guide")}
        </a>
      </div>
      <div className="space-y-1.5">
        <p className="text-sm font-medium">{t("Return address")}</p>
        <CodeBlock code={back} />
      </div>
    </>
  );

  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent
        className="max-w-xl"
        title={isOther ? t("Connect another service") : t("Connect {name}", { name: s.name })}
        description={isOther ? t("For any MCP server with a login page. Enter its address and sign in there.") : s.description[language]}
        footer={
          <>
            <Button variant="outline" onClick={onClose}>{t("Cancel")}</Button>
            <Button type="submit" form="connect-service" busy={busy} disabled={!ready}>
              <LogIn className="rtl:-scale-x-100" /> {t("Go to sign-in")}
            </Button>
          </>
        }
      >
        <form
          id="connect-service"
          className="space-y-5"
          onSubmit={(e) => {
            e.preventDefault();
            void connect();
          }}
        >
          {s.combines.length > 0 && <Choices suite={s} lib={lib} value={services} onChange={setServices} />}
          {s.note && <Notice>{s.note[language]}</Notice>}
          {s.unconfirmed && <Notice>{t("{name} does not say whether every app may sign in, so it may refuse this hub.", { name: s.name })}</Notice>}
          {s.allowlist && <Notice tone="warning">{t("{name} checks the return address against its own list, so it may refuse this hub.", { name: s.name })}</Notice>}
          <Field label={t("Name")} hint={t("Tells two accounts of one service apart, such as Work and Home.")} required>
            {(id) => <Input id={id} value={name} onChange={(e) => setName(e.target.value)} />}
          </Field>
          {s.variants.length > 0 && <Field label={t("Account type or region")}>{(id) => <Select id={id} value={variant} onChange={setVariant} options={s.variants.map((v) => ({ value: v.url, label: t(variantNames[v.label] ?? v.label) }))} />}</Field>}
          {s.own_address !== null && (
            <div>
              <Field label={t("Address")} required={ownOnly} hint={ownOnly ? undefined : t("Only when you run {name} yourself. Leave it empty otherwise.", { name: s.name })}>
                {(id) => <Input id={id} value={address} onChange={(e) => setAddress(e.target.value)} placeholder={s.own_address!} className="ltr" spellCheck={false} />}
              </Field>
              {(ownOnly || address) && (
                <Row label={t("It is on my home network")} hint={t("Lets this server use private network addresses.")}>
                  {(id) => <Switch id={id} checked={lan} onCheckedChange={setLan} />}
                </Row>
              )}
            </div>
          )}
          {setup && !enter && (
            <div className="space-y-3">
              <Notice>{s.combines.length ? t("Your {name} setup is saved, so the next step is {name}'s own sign-in page.", { name: setup.name }) : t("The {name} client you entered before is used. Check that its setup also covers this service.", { name: setup.name })}</Notice>
              <details className="space-y-4">
                <summary className="cursor-pointer text-sm font-medium">{t("Setup steps")}</summary>
                <div className="space-y-4 pt-1">{steps}</div>
              </details>
              <Button variant="link" onClick={() => setAnother(true)}>{t("Use another client")}</Button>
            </div>
          )}
          {setup && enter && (
            <section className="space-y-4 rounded-lg border p-4">
              <div>
                <h3 className="text-sm font-semibold">{t("One-time setup at {name}", { name: setup.name })}</h3>
                <p className="mt-0.5 text-[13px] text-muted-foreground">{t("{name} only lets apps sign in that you registered there. You do this once.", { name: setup.name })}</p>
              </div>
              {steps}
              {clientFields}
            </section>
          )}
          <details>
            <summary className="cursor-pointer text-sm font-medium">{t("More options")}</summary>
            <div className="space-y-4 pt-2">
              {!s.needs_https && (
                <Row label={t("Return to localhost and paste the address")} hint={s.paste_only ? t("{name} accepts no other way.", { name: s.name }) : t("Works from any address of the hub. Use it when the service refuses the return address.")}>
                  {(id) => <Switch id={id} checked={paste} disabled={s.paste_only} onCheckedChange={setPaste} />}
                </Row>
              )}
              {s.registration === "auto" && (
                <>
                  <p className="text-[13px] text-muted-foreground">{t("Only if the service gave you a client of your own:")}</p>
                  {clientFields}
                </>
              )}
              {scopes.length > 0 && (
                <div className="space-y-1.5">
                  <p className="text-sm font-medium">{t("The hub asks for these permissions")}</p>
                  <ul className="ltr space-y-0.5 font-mono text-[12.5px] break-all text-muted-foreground">
                    {scopes.map((x) => (
                      <li key={x}>{x}</li>
                    ))}
                  </ul>
                </div>
              )}
            </div>
          </details>
        </form>
      </DialogContent>
    </Dialog>
  );
}

function Accounts({ list, lib, login, onChoose }: { list: Server[]; lib: LibraryData; login: ReturnType<typeof useLogin>; onChoose: (s: Server) => void }) {
  const { t } = useI18n();
  const { can } = useSession();
  const { busy, run } = useAction();
  const confirm = useConfirm();
  const remove = async (s: Server) => {
    if (!(await confirm({ title: t("Remove {name}?", { name: s.name }), text: t("Its tools disappear from every endpoint, and its saved credentials are deleted."), action: t("Remove"), danger: true }))) return;
    await run(() => api("DELETE", `/servers/${s.id}`), t("{name} was removed", { name: s.name }));
  };
  return (
    <section className="mb-8" aria-labelledby="your-accounts">
      <h2 id="your-accounts" className="mb-3 text-base font-semibold">
        {t("Your accounts")} <span className="ms-1 text-sm font-normal text-muted-foreground">{list.length}</span>
      </h2>
      <Card>
        <ul className="divide-y">
          {list.map((s) => {
            const service = lib.services.find((x) => x.id === s.registry_name);
            const parts = service ? chosen(service, s) : [];
            const state = s.enabled && !s.signed_in ? "auth_required" : (s.status?.state ?? "disabled");
            return (
              <li key={s.id} className="flex flex-wrap items-center gap-x-4 gap-y-2 px-4 py-3">
                <ServiceIcon id={s.registry_name} name={s.name} className="size-9" />
                <div className="min-w-0 flex-1">
                  <Link to={`/servers/${s.id}`} className="font-medium break-words underline-offset-4 hover:underline">
                    {s.name}
                  </Link>
                  <p className="truncate text-[13px] text-muted-foreground">
                    {service && service.name !== s.name && `${service.name} · `}
                    {parts.length > 0 && `${parts.map((p) => lib.services.find((x) => x.id === p)!.name).join(", ")} · `}
                    {t("{n} tools", { n: s.tools })}
                  </p>
                </div>
                <StateBadge state={state} />
                {can("admin") && (
                  <div className="flex flex-wrap gap-1">
                    {parts.length > 0 && (
                      <Button size="sm" variant="outline" onClick={() => onChoose(s)}>
                        <ListChecks /> {t("Choose services")}
                      </Button>
                    )}
                    <Button size="sm" variant={s.signed_in ? "outline" : "default"} disabled={login.busy} onClick={() => login.again(s.id, true)}>
                      <LogIn className="rtl:-scale-x-100" /> {s.signed_in ? t("Sign in again") : t("Sign in")}
                    </Button>
                    <Button size="icon-sm" variant="ghost" disabled={busy} aria-label={t("Remove {name}", { name: s.name })} onClick={() => remove(s)}>
                      <Trash2 className="text-destructive" />
                    </Button>
                  </div>
                )}
              </li>
            );
          })}
        </ul>
      </Card>
    </section>
  );
}

function ServiceCard({ service: s, lib, connected, onConnect }: { service: Service; lib: LibraryData; connected: number; onConnect: () => void }) {
  const { t, language } = useI18n();
  const { can } = useSession();
  const state = readiness(s, lib);
  return (
    <Card className="flex flex-col gap-3 p-4">
      <div className="flex items-start gap-3">
        <ServiceIcon id={s.id} name={s.name} />
        <div className="min-w-0 flex-1">
          <h3 className="font-medium break-words">{s.name}</h3>
          <div className="mt-1 flex flex-wrap gap-1.5">
            {connected > 0 && (
              <Badge tone="good">
                <Check /> {t("{n} connected", { n: connected })}
              </Badge>
            )}
            {state === "setup" && <Badge>{t("One-time setup")}</Badge>}
            {state === "blocked" && <Badge tone="warning">{s.registration === "closed" ? t("Not open to this hub") : t("Needs a domain and https")}</Badge>}
            {state === "ready" && connected === 0 && (s.unconfirmed || s.allowlist ? <Badge>{t("May refuse the hub")}</Badge> : <Badge tone="accent">{t("Just sign in")}</Badge>)}
          </div>
        </div>
      </div>
      <p className="flex-1 text-sm text-muted-foreground">{s.description[language]}</p>
      {s.registration === "closed" && s.note && <p className="text-[13px] text-muted-foreground">{s.note[language]}</p>}
      <div className="flex items-center justify-between gap-2">
        {can("admin") && state !== "blocked" ? (
          <Button size="sm" variant={connected ? "outline" : "default"} onClick={onConnect} aria-label={connected ? t("Add another {name} account", { name: s.name }) : t("Connect {name}", { name: s.name })}>
            {connected ? <Plus /> : <LogIn className="rtl:-scale-x-100" />} {connected ? t("Add account") : t("Connect")}
          </Button>
        ) : (
          <span />
        )}
        <Button asChild size="sm" variant="ghost">
          <a href={s.docs} target="_blank" rel="noreferrer" aria-label={t("Guide for {name}", { name: s.name })}>
            <BookOpen /> {t("Guide")}
          </a>
        </Button>
      </div>
    </Card>
  );
}

export function Library() {
  const { t, language } = useI18n();
  const { can } = useSession();
  const [params, setParams] = useSearchParams();
  const lib = useApi<LibraryData>("/library");
  const servers = useApi<Server[]>("/servers");
  const login = useLogin();
  const signedIn = useSignedIn();
  const [text, setText] = useState("");
  const [category, setCategory] = useState("");
  const [show, setShow] = useState("");
  const [open, setOpen] = useState<{ service: Service; pick?: string } | null>(null);
  const [choosing, setChoosing] = useState<{ suite: Service; account: Server; add?: string } | null>(null);
  const q = useDeferredValue(text.trim().toLowerCase());

  const back = params.get("signed_in");
  const failed = params.get("oauth_error");
  useEffect(() => {
    if (!back && !failed) return;
    setParams({}, { replace: true });
    if (back) void signedIn(back);
    if (failed) toast.error(t("The sign-in did not work: {why}", { why: failed }), { duration: 15000 });
  }, [back, failed, setParams, signedIn, t]);

  const accounts = (servers.data ?? []).filter((s) => s.registry_id === "library");
  const suiteOf = (id: string) => lib.data?.services.find((s) => s.combines.some((p) => p.id === id));
  const uses = (id: string) => (s: Server) => {
    const suite = suiteOf(id);
    return s.registry_name === id || (!!suite && s.registry_name === suite.id && chosen(suite, s).includes(id));
  };
  const count = (id: string) => accounts.filter((s) => s.signed_in && uses(id)(s)).length;
  /** Gmail and the like are part of one Google account, so they are added to the one that is there. */
  const start = (s: Service) => {
    const suite = suiteOf(s.id);
    const account = suite && accounts.find((a) => a.registry_name === suite.id && !uses(s.id)(a));
    if (account) setChoosing({ suite, account, add: s.id });
    else setOpen(suite ? { service: suite, pick: s.id } : { service: s });
  };
  return (
    <>
      <PageHeader title={t("Services Library")} hint={t("Connect Gmail, Notion, GitHub and other services by signing in on their own login page. Every entry is the provider's official MCP server.")}>
        {can("admin") && lib.data && (
          <Button variant="outline" onClick={() => setOpen({ service: other })}>
            <Plus /> {t("Another service")}
          </Button>
        )}
      </PageHeader>
      {login.dialog}
      <Loaded query={lib} rows={6}>
        {(data) => {
          const found = data.services.filter(
            (s) =>
              (!q || [s.name, s.description[language], t(categories[s.category]!), ...s.combines.map((p) => data.services.find((x) => x.id === p.id)!.name)].some((x) => x.toLowerCase().includes(q))) &&
              (!show || (show === "connected" ? count(s.id) > 0 : readiness(s, data) === show)),
          );
          const sections = data.categories.map((c) => ({ id: c, all: found.filter((s) => s.category === c) })).filter((c) => c.all.length);
          const shown = sections.filter((c) => !category || c.id === category);
          const chip = (id: string, label: string, n: number) => (
            <button
              key={id}
              type="button"
              aria-pressed={category === id}
              onClick={() => setCategory(id)}
              className={cn("shrink-0 rounded-full border px-3 py-1.5 text-[13px] whitespace-nowrap outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring", category === id && "border-primary bg-accent font-medium text-accent-foreground hover:bg-accent")}
            >
              {label} <span className="text-muted-foreground">{n}</span>
            </button>
          );
          return (
            <>
              {accounts.length > 0 && <Accounts list={accounts} lib={data} login={login} onChoose={(account) => setChoosing({ suite: data.services.find((x) => x.id === account.registry_name)!, account })} />}
              <div className="mb-3 flex flex-wrap gap-2">
                <SearchInput value={text} onChange={setText} placeholder={t("Search services")} />
                <Select
                  className="w-full sm:w-56"
                  aria-label={t("Show services")}
                  value={show}
                  onChange={setShow}
                  options={[
                    { value: "", label: t("All services") },
                    { value: "ready", label: t("No setup needed") },
                    { value: "setup", label: t("Need a one-time setup") },
                    { value: "connected", label: t("Already connected") },
                    { value: "blocked", label: t("Not possible from here") },
                  ]}
                />
              </div>
              <div role="group" aria-label={t("Categories")} className="mb-6 flex gap-2 overflow-x-auto p-0.5 md:flex-wrap">
                {chip("", t("All categories"), found.length)}
                {sections.map((c) => chip(c.id, t(categories[c.id]!), c.all.length))}
              </div>
              {!category && !show && <NativeServices find={q} />}
              {shown.map((c) => (
                <section key={c.id} className="mb-8" aria-labelledby={`category-${c.id}`}>
                  <h2 id={`category-${c.id}`} className="mb-3 text-base font-semibold">
                    {t(categories[c.id]!)} <span className="ms-1 text-sm font-normal text-muted-foreground">{c.all.length}</span>
                  </h2>
                  <div className="grid gap-3 sm:grid-cols-2 xl:grid-cols-3">
                    {c.all.map((s) => (
                      <ServiceCard key={s.id} service={s} lib={data} connected={count(s.id)} onConnect={() => start(s)} />
                    ))}
                  </div>
                </section>
              ))}
              {!shown.length && (
                <Card>
                  <Empty icon={q ? SearchX : LibraryBig} title={t("Nothing matches")}>
                    <Button
                      variant="outline"
                      onClick={() => {
                        setText("");
                        setCategory("");
                        setShow("");
                      }}
                    >
                      {t("Show all services")}
                    </Button>
                  </Empty>
                </Card>
              )}
              <p className="text-[13px] text-muted-foreground">{t("Compared with the providers' documents on {day}. Logos belong to their owners.", { day: date(`${data.checked}T12:00`) })}</p>
              {choosing && (
                <ChooseDialog
                  {...choosing}
                  key={choosing.account.id}
                  lib={data}
                  onClose={() => setChoosing(null)}
                  onStarted={(r) => {
                    setChoosing(null);
                    login.begin(r);
                  }}
                  onAnother={() => {
                    setOpen({ service: choosing.suite, pick: choosing.add });
                    setChoosing(null);
                  }}
                />
              )}
              {open && (
                <ConnectDialog
                  key={open.service.id}
                  {...open}
                  lib={data}
                  taken={(servers.data ?? []).map((s) => s.name)}
                  onClose={() => setOpen(null)}
                  onStarted={(r) => {
                    setOpen(null);
                    login.begin(r);
                  }}
                />
              )}
            </>
          );
        }}
      </Loaded>
    </>
  );
}
