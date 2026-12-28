import { CircleAlert, CircleCheck, ExternalLink, Heart, KeyRound, ShieldAlert } from "lucide-react";
import { useState } from "react";
import { Link, useNavigate } from "react-router";
import { toast } from "sonner";
import { api, type Card as Entry, type Choice, type Field as Asked, type Preview, useAction, useApi } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { categories, packageNames } from "@/lib/labels";
import { useSession } from "@/lib/session";
import { cn } from "@/lib/utils";
import { CodeBlock, Field, Loaded, Notice, PasswordInput, Time } from "./common";
import { Review } from "./review";
import { Badge } from "./ui/badge";
import { Button } from "./ui/button";
import { Select } from "./ui/controls";
import { Dialog, SheetContent } from "./ui/dialog";
import { Input } from "./ui/input";

export function EntryIcon({ entry, className }: { entry: { icon: string | null; title: string; name: string }; className?: string }) {
  const { load_icons } = useSession();
  const [bad, setBad] = useState(false);
  const letter = (entry.title || entry.name).replace(/[^\p{L}\p{N}]/gu, "").slice(0, 1).toUpperCase() || "?";
  return entry.icon && load_icons && !bad ? (
    <img src={entry.icon} alt="" loading="lazy" referrerPolicy="no-referrer" onError={() => setBad(true)} className={cn("size-10 shrink-0 rounded-lg bg-white object-contain p-0.5", className)} />
  ) : (
    <span aria-hidden className={cn("grid size-10 shrink-0 place-items-center rounded-lg bg-accent font-semibold text-accent-foreground", className)}>
      {letter}
    </span>
  );
}

function Answer({ field: f, value, onChange }: { field: Asked; value: string; onChange: (v: string) => void }) {
  const { t } = useI18n();
  return (
    <Field label={<span className="ltr font-mono text-[13px]">{f.label}</span>} hint={f.description} required={f.required} badge={f.secret && <Badge><KeyRound /> {t("Secret")}</Badge>}>
      {(id) => {
        if (f.choices.length || f.format === "boolean")
          return <Select id={id} value={value} onChange={onChange} options={[...(f.required ? [] : [{ value: "", label: t("Not set") }]), ...(f.choices.length ? f.choices : ["true", "false"]).map((c) => ({ value: c, label: c }))]} />;
        if (f.secret) return <PasswordInput id={id} value={value} onChange={(e) => onChange(e.target.value)} autoComplete="off" />;
        return <Input id={id} type={f.format === "number" ? "number" : "text"} step="any" value={value} placeholder={f.format === "filepath" ? t("A path on the server") : ""} onChange={(e) => onChange(e.target.value)} className="ltr" />;
      }}
    </Field>
  );
}

type Detail = Entry & { platforms: string[]; choices: Choice[]; website: string | null; tools: string[]; shown_version: string; server: any };

export function EntrySheet({ registry, name, onClose }: { registry: string; name: string; onClose: () => void }) {
  const { t } = useI18n();
  const { can } = useSession();
  const go = useNavigate();
  const { run, busy } = useAction();
  const [version, setVersion] = useState("");
  const at = `registry=${encodeURIComponent(registry)}&name=${encodeURIComponent(name)}`;
  const q = useApi<Detail>(`/marketplace/entry?${at}${version && `&version=${encodeURIComponent(version)}`}`, { keep: true });
  const versions = useApi<{ version: string; status: string }[]>(registry === "official" || q.data ? `/marketplace/versions?${at}` : null);
  const [option, setOption] = useState<number | null>(null);
  const [values, setValues] = useState<Record<string, string>>({});
  const [label, setLabel] = useState("");
  const [preview, setPreview] = useState<Preview | null>(null);
  const [step, setStep] = useState<"about" | "configure" | "review">("about");
  const e = q.data;
  const choice = e?.choices.find((c) => c.index === option) ?? e?.choices.find((c) => !c.unsupported && c.dependencies.every((d) => d.found)) ?? e?.choices.find((c) => !c.unsupported);
  const answers = Object.fromEntries((choice?.fields ?? []).map((f) => [f.id, values[f.id] ?? f.default ?? ""]).filter(([, v]) => v !== ""));
  const missing = (choice?.fields ?? []).filter((f) => f.required && !answers[f.id]);
  const request = { registry, name, version, option: choice?.index, values: answers, label };

  const review = async () => {
    const p = await run(() => api<Preview>("POST", "/marketplace/preview", request));
    if (p) {
      setPreview(p);
      setStep("review");
    }
  };
  const install = async () => {
    const r = await run(() => api("POST", "/marketplace/install", { ...request, approval: preview!.approval }), t("Installed. Reading its tools."));
    if (!r) return;
    try {
      const n = await api("POST", `/servers/${r.id}/refresh`);
      toast.success(t("It works and offers {n} tools", { n: n.tools }));
    } catch {
      toast.warning(t("Installed, but it did not start. Its page shows why."));
    }
    void go(`/servers/${r.id}`);
  };
  const footer =
    step === "review" ? (
      <>
        <Button variant="outline" onClick={() => setStep("configure")}>
          {t("Back")}
        </Button>
        <Button onClick={install} busy={busy} disabled={!preview || preview.problems.length > 0}>
          {t("Approve and install")}
        </Button>
      </>
    ) : step === "configure" ? (
      <>
        <Button variant="outline" onClick={() => setStep("about")}>
          {t("Back")}
        </Button>
        <Button onClick={review} busy={busy} disabled={missing.length > 0}>
          {t("Review")}
        </Button>
      </>
    ) : (
      e && (
        <>
          <Button
            variant="ghost"
            className="me-auto"
            aria-pressed={e.favorite}
            onClick={() => run(() => api("POST", "/marketplace/favorite", { registry, name, favorite: !e.favorite }))}
          >
            <Heart className={cn(e.favorite && "fill-current text-destructive")} /> {e.favorite ? t("Favorite") : t("Add to favorites")}
          </Button>
          {e.installed_id && (
            <Button variant="outline" asChild>
              <Link to={`/servers/${e.installed_id}`}>{t("Open installed server")}</Link>
            </Button>
          )}
          {can("admin") ? (
            <Button onClick={() => setStep("configure")} disabled={!choice} variant={e.installed_id ? "outline" : "default"}>
              {e.installed_id ? t("Install another copy") : t("Install")}
            </Button>
          ) : (
            <span className="text-sm text-muted-foreground">{t("Only administrators install servers")}</span>
          )}
        </>
      )
    );

  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <SheetContent title={e?.title ?? name} description={<span className="ltr break-all">{name}</span>} footer={footer} onInteractOutside={(x) => step !== "about" && x.preventDefault()}>
        <Loaded query={q}>
          {(e) => {
            if (step === "review" && preview)
              return (
                <div className="space-y-4">
                  <Notice tone="warning">
                    <p className="font-medium">{t("Anyone can publish to this catalog. The hub has not checked this software.")}</p>
                    <p>{preview.command ? t("It will run on your server with the hub's user account. Look at the source before you approve.") : t("It will see everything your tools send to it. Look at who runs it before you approve.")}</p>
                  </Notice>
                  <Review preview={preview} />
                </div>
              );
            if (step === "configure")
              return (
                <div className="space-y-5">
                  {e.choices.length > 1 && (
                    <Field label={t("How to install")}>
                      {(id) => (
                        <Select
                          id={id}
                          value={String(choice?.index)}
                          onChange={(v) => setOption(Number(v))}
                          options={e.choices.filter((c) => !c.unsupported).map((c) => ({ value: String(c.index), label: `${packageNames[c.kind] ?? c.kind}: ${c.source}` }))}
                        />
                      )}
                    </Field>
                  )}
                  <Field label={t("Name in the hub")}>{(id) => <Input id={id} value={label} maxLength={80} placeholder={e.title} onChange={(x) => setLabel(x.target.value)} />}</Field>
                  {choice?.dependencies.map((d) => (
                    <p key={d.name} className="flex items-start gap-2 text-sm">
                      {d.found ? <CircleCheck className="mt-0.5 size-4 shrink-0 text-good" /> : <CircleAlert className="mt-0.5 size-4 shrink-0 text-destructive" />}
                      {d.found ? t("{name} is installed", { name: d.name }) : `${t("{name} is missing on the server.", { name: d.name })} ${d.help}`}
                    </p>
                  ))}
                  {choice?.fields.map((f) => <Answer key={f.id} field={f} value={values[f.id] ?? f.default ?? ""} onChange={(v) => setValues({ ...values, [f.id]: v })} />)}
                  {choice?.fields.length === 0 && <p className="text-sm text-muted-foreground">{t("It asks for no settings.")}</p>}
                </div>
              );
            return (
              <div className="space-y-5">
                <div className="flex gap-4">
                  <EntryIcon entry={e} className="size-14 text-xl" />
                  <div className="min-w-0 space-y-2">
                    <p className="text-sm rtl:text-right" dir="auto">{e.description}</p>
                    <div className="flex flex-wrap gap-1.5">
                      {e.status !== "active" && <Badge tone="warning">{e.status === "deprecated" ? t("Deprecated") : t("Deleted")}</Badge>}
                      <Badge>{t(categories[e.category] ?? e.category)}</Badge>
                      {e.needs_auth && (
                        <Badge>
                          <KeyRound /> {t("Needs credentials")}
                        </Badge>
                      )}
                      {e.installed_id && <Badge tone="good">{t("Installed")}</Badge>}
                    </div>
                  </div>
                </div>
                <dl className="grid grid-cols-2 gap-x-6 gap-y-3 text-sm">
                  <div>
                    <dt className="text-[13px] text-muted-foreground">{t("Publisher")}</dt>
                    <dd className="ltr break-all rtl:text-right">{e.publisher}</dd>
                  </div>
                  <div>
                    <dt className="text-[13px] text-muted-foreground">{t("Latest version")}</dt>
                    <dd className="ltr rtl:text-right">{e.version || "–"}</dd>
                  </div>
                  {e.installed_version && (
                    <div>
                      <dt className="text-[13px] text-muted-foreground">{t("Installed version")}</dt>
                      <dd className="ltr rtl:text-right">{e.installed_version}</dd>
                    </div>
                  )}
                  <div>
                    <dt className="text-[13px] text-muted-foreground">{t("Last update")}</dt>
                    <dd>{e.updated_at ? <Time at={e.updated_at} /> : "–"}</dd>
                  </div>
                  <div>
                    <dt className="text-[13px] text-muted-foreground">{t("Platforms")}</dt>
                    <dd>{e.platforms.length ? e.platforms.join(", ") : t("Any")}</dd>
                  </div>
                  <div>
                    <dt className="text-[13px] text-muted-foreground">{t("Transport")}</dt>
                    <dd>{e.transports.map((x) => packageNames[x] ?? x).join(", ") || "–"}</dd>
                  </div>
                  <div>
                    <dt className="text-[13px] text-muted-foreground">{t("Catalog")}</dt>
                    <dd>{e.registry}</dd>
                  </div>
                </dl>
                <div className="flex flex-wrap gap-4 text-sm">
                  {[
                    [e.repo_url, t("Source code")],
                    [e.website, t("Website")],
                  ].map(
                    ([url, text]) =>
                      url?.startsWith("https://") && (
                        <a key={text} href={url} target="_blank" rel="noreferrer noopener" className="inline-flex items-center gap-1.5 text-primary underline-offset-4 hover:underline">
                          {text} <ExternalLink className="size-3.5" />
                        </a>
                      ),
                  )}
                  {!e.repo_url && (
                    <span className="inline-flex items-center gap-1.5 text-muted-foreground">
                      <ShieldAlert className="size-4" /> {t("No source code link was published")}
                    </span>
                  )}
                </div>
                {(versions.data?.length ?? 0) > 1 && (
                  <Field label={t("Version")}>
                    {(id) => (
                      <Select
                        id={id}
                        value={version}
                        onChange={(v) => {
                          setVersion(v);
                          setOption(null);
                        }}
                        options={[{ value: "", label: t("Latest ({v})", { v: e.version }) }, ...versions.data!.filter((v) => v.version !== e.version && v.status !== "deleted").map((v) => ({ value: v.version, label: v.version }))]}
                      />
                    )}
                  </Field>
                )}
                <div className="space-y-2">
                  <h3 className="text-sm font-semibold">{t("Ways to install")}</h3>
                  {e.choices.length === 0 && <p className="text-sm text-muted-foreground">{t("The publisher gave no package or address. Follow the source code link, then add the server by hand.")}</p>}
                  <ul className="space-y-2">
                    {e.choices.map((c) => (
                      <li key={c.index} className="rounded-lg border p-3 text-sm">
                        <p className="flex items-center gap-2">
                          <Badge tone="accent">{packageNames[c.kind] ?? c.kind}</Badge> <span className="ltr min-w-0 font-mono text-[13px] break-all">{c.source}</span>
                        </p>
                        {c.unsupported && <p className="mt-1.5 text-muted-foreground">{t("Not with one click: {why}", { why: c.unsupported })}</p>}
                      </li>
                    ))}
                  </ul>
                </div>
                <div className="space-y-2">
                  <h3 className="text-sm font-semibold">{t("Tools")}</h3>
                  {e.tools.length ? <p className="ltr font-mono text-[13px] rtl:text-right">{e.tools.join(", ")}</p> : <p className="text-sm text-muted-foreground">{t("The catalog does not list tools. They are read after installing.")}</p>}
                </div>
                <details>
                  <summary className="text-sm font-medium text-primary">{t("Everything the publisher wrote")}</summary>
                  <CodeBlock code={JSON.stringify(e.server, null, 2)} className="mt-2" />
                </details>
              </div>
            );
          }}
        </Loaded>
      </SheetContent>
    </Dialog>
  );
}
