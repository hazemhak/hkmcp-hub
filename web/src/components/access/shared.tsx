import { useQuery } from "@tanstack/react-query";
import { Download, ExternalLink, Globe, RotateCw, ShieldAlert } from "lucide-react";
import { type ReactNode, useEffect, useState } from "react";
import { Link } from "react-router";
import { CopyButton, Loaded, Notice, useConfirm } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardHeader } from "@/components/ui/card";
import { api, useAction, useApi } from "@/lib/api";
import { translate as t } from "@/lib/i18n";

export type Program = "tailscale" | "cloudflared";
export type Unit = "tailscale" | "tunnel" | "other_tunnel";
export type Job = { id: string; program: Program; action: "install" | "update" | "uninstall"; lines: string[]; done: boolean; error: string | null };
export type Undo = { id: string; expires_at: number };
export type ServiceState = { exists: boolean; state: string; detail: string; enabled: boolean };
/** What the hub says to both pages. */
export type Common = {
  unsupported: "docker" | "system" | "distribution" | null;
  helper: boolean;
  job: Job | null;
  undo: Undo | null;
  undone: { at: number; error: string | null } | null;
  two_factor: boolean;
  public_url: string;
  address_list: boolean;
  blocked: string | null;
  host: string;
  program: { installed: boolean; package: string | null; latest: string | null; service: ServiceState };
};

export const names: Record<Program, string> = { tailscale: "Tailscale", cloudflared: "cloudflared" };
export const running = (d?: Common) => !!d?.job && !d.job.done;

export function Out({ href, children }: { href: string; children: ReactNode }) {
  return (
    <a href={href} target="_blank" rel="noreferrer" className="inline-flex items-center gap-1.5 text-primary underline-offset-4 hover:underline">
      {children} <ExternalLink className="size-3.5" />
    </a>
  );
}

/** Rows of a name and a value. */
export function Facts({ items }: { items: [string, ReactNode][] }) {
  return (
    <dl className="space-y-2.5 p-4 text-sm">
      {items
        .filter(([, v]) => v != null && v !== "" && v !== false)
        .map(([k, v]) => (
          <div key={k} className="flex justify-between gap-6">
            <dt className="shrink-0 text-muted-foreground">{k}</dt>
            <dd className="min-w-0 text-end break-words">{v}</dd>
          </div>
        ))}
    </dl>
  );
}

/** What is wrong with this computer or its last installation, above everything else on the page. */
export function Trouble({ d, program }: { d: Common; program: Program }) {
  const job = d.job?.program === program ? d.job : null;
  const [seen, setSeen] = useState("");
  return (
    <>
      {!d.unsupported && !d.helper && (
        <Notice tone="warning">
          <p>{t("The part of the hub that installs and controls programs is missing. It comes with the .deb package. Download the package of this version once and install it on the server; your data stays.")}</p>
        </Notice>
      )}
      {d.undo && <UndoBar undo={d.undo} />}
      {!d.undo && d.undone && seen !== String(d.undone.at) && (
        <Notice tone={d.undone.error ? "bad" : "warning"}>
          <p>{d.undone.error ? t("The last change could not be undone: {error}", { error: d.undone.error }) : t("Nobody confirmed the last change, so it was undone.")}</p>
          <Button size="sm" variant="outline" onClick={() => setSeen(String(d.undone!.at))}>{t("Close")}</Button>
        </Notice>
      )}
      {job && (!job.done || (job.error && seen !== job.id)) && (
        <Card>
          <CardHeader
            title={
              job.error
                ? t("{name}: this did not work", { name: names[program] })
                : job.action === "uninstall"
                  ? t("Uninstalling {name}", { name: names[program] })
                  : job.action === "update"
                    ? t("Updating {name}", { name: names[program] })
                    : t("Installing {name}", { name: names[program] })
            }
          >
            {job.done && (
              <Button size="sm" variant="outline" onClick={() => setSeen(job.id)}>
                {t("Close")}
              </Button>
            )}
          </CardHeader>
          <div className="space-y-3 p-4">
            {job.error && <Notice tone="bad">{job.error}</Notice>}
            {job.lines.length > 0 && <Lines text={job.lines.join("\n")} />}
          </div>
        </Card>
      )}
    </>
  );
}

function Lines({ text }: { text: string }) {
  return (
    <pre
      ref={(e) => {
        if (e) e.scrollTop = e.scrollHeight;
      }}
      tabIndex={0}
      className="ltr max-h-80 overflow-auto rounded-lg border bg-muted/60 p-3 font-mono text-[12.5px] leading-relaxed break-all whitespace-pre-wrap outline-none focus-visible:ring-2 focus-visible:ring-ring"
    >
      {text}
    </pre>
  );
}

function UndoBar({ undo }: { undo: Undo }) {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const i = setInterval(() => setNow(Date.now()), 500);
    return () => clearInterval(i);
  }, []);
  const { run, busy } = useAction();
  const n = Math.max(0, Math.ceil((undo.expires_at - now) / 1000));
  const send = (keep: boolean) => run(() => api("POST", "/access/undo", { id: undo.id, keep }), keep ? t("Saved") : t("Undone"));
  return (
    <Notice tone="warning">
      <p>{t("Can you still reach the hub and your devices? Without an answer the change is undone in {n} seconds.", { n })}</p>
      <div className="flex flex-wrap gap-2 pt-1">
        <Button size="sm" busy={busy} onClick={() => send(true)}>{t("Keep the change")}</Button>
        <Button size="sm" variant="outline" disabled={busy} onClick={() => send(false)}>{t("Undo now")}</Button>
      </div>
    </Notice>
  );
}

export function InstallCard({ d, program, guide, children }: { d: Common; program: Program; guide: string; children: ReactNode }) {
  const { run, busy } = useAction();
  const name = names[program];
  // There the hub cannot see whether the program is installed.
  const blind = d.unsupported === "docker" || d.unsupported === "system";
  return (
    <Card>
      <CardHeader title={blind ? t("Use {name} with this hub", { name }) : t("{name} is not installed", { name })} />
      <div className="space-y-4 p-4 text-sm">
        <div className="max-w-[70ch] space-y-2 text-muted-foreground">{children}</div>
        {d.unsupported === "docker" ? (
          <Notice>{t("The hub runs in Docker, so this page cannot control {name}. Install it on the server itself and use its own settings. Then enter the https address that leads to the hub under Settings, Network, as the public address.", { name })}</Notice>
        ) : d.unsupported === "system" ? (
          <Notice>{t("This page can control {name} on Linux only. On this computer, install it yourself and use its own settings. Then enter the https address that leads to the hub under Settings, Network, as the public address.", { name })}</Notice>
        ) : d.unsupported ? (
          <Notice>{t("The hub can install {name} on Ubuntu only. On this computer, install it yourself.", { name })}</Notice>
        ) : (
          <p className="text-muted-foreground">{t("The hub adds the maker's own package source for Ubuntu and installs {name} from there.", { name })}</p>
        )}
        <div className="flex flex-wrap items-center gap-4">
          {!d.unsupported && (
            <Button busy={busy || running(d)} disabled={!d.helper} onClick={() => run(() => api("POST", "/access/install", { program, what: "install" }))}>
              <Download /> {t("Install {name}", { name })}
            </Button>
          )}
          <Out href={guide}>{t("Instructions of the maker")}</Out>
        </div>
      </div>
    </Card>
  );
}

/** Version, service, update and uninstall. */
export function ProgramCard({ d, program, unit, keep, onUninstall }: { d: Common; program: Program; unit: Unit | null; keep?: boolean; onUninstall?: ReactNode }) {
  const { run, busy } = useAction();
  const confirm = useConfirm();
  const { package: version, latest, service } = d.program;
  const act = (what: string, forget = false) => run(() => api("POST", "/access/install", { program, what, forget }));
  const control = async (action: "start" | "stop" | "restart") => {
    if (action === "stop" && !(await confirm({ title: t("Stop this service?"), text: t("It also stays off after the computer restarts. Whoever is connected through it loses the connection."), action: t("Stop"), danger: true }))) return;
    await run(() => api("POST", "/access/service", { unit, action }));
  };
  const uninstall = async (forget: boolean) => {
    const text = forget ? t("Its settings go too, and this computer is signed out.") : t("Its settings and the sign-in stay on this computer.");
    if (await confirm({ title: t("Uninstall {name}?", { name: names[program] }), text, action: t("Uninstall"), danger: true })) await act("uninstall", forget);
  };
  const off = busy || running(d) || !d.helper;
  return (
    <Card>
      <CardHeader title={t("Program")}>{latest ? <Badge tone="warning">{t("Update available")}</Badge> : null}</CardHeader>
      <Facts
        items={[
          [t("Version"), version && <span className="ltr">{version}</span>],
          [t("New version"), latest && <span className="ltr">{latest}</span>],
          [t("Service"), unit && service.exists && (service.state === "active" ? <Badge tone="good">{t("Running")}</Badge> : <Badge tone="bad">{t("Stopped")}</Badge>)],
        ]}
      />
      {version ? (
        <div className="flex flex-wrap gap-2 px-4 pb-4">
          {latest && <Button size="sm" disabled={off} onClick={() => act("update")}><Download /> {t("Update now")}</Button>}
          {unit && service.exists && (service.state === "active" ? (
            <>
              <Button size="sm" variant="outline" disabled={off} onClick={() => control("restart")}><RotateCw /> {t("Restart")}</Button>
              <Button size="sm" variant="outline" disabled={off} onClick={() => control("stop")}>{t("Stop")}</Button>
            </>
          ) : (
            <Button size="sm" variant="outline" disabled={off} onClick={() => control("start")}>{t("Start")}</Button>
          ))}
          {onUninstall ?? (
            <>
              <Button size="sm" variant="outline" disabled={off} onClick={() => uninstall(!keep)}>{t("Uninstall")}</Button>
              {keep && <Button size="sm" variant="outline" disabled={off} onClick={() => uninstall(true)}>{t("Uninstall and forget everything")}</Button>}
            </>
          )}
        </div>
      ) : (
        <Notice className="m-4 mt-0">{t("This program was not installed as a package, so the hub cannot update or remove it.")}</Notice>
      )}
    </Card>
  );
}

export function LogCard({ unit }: { unit: Unit }) {
  const q = useApi<{ text: string }>(`/access/log?unit=${unit}`);
  return (
    <Card>
      <CardHeader title={t("Log")}>
        {q.data && <CopyButton text={q.data.text} label={t("Copy")} />}
        <Button size="sm" variant="outline" busy={q.isFetching} onClick={() => q.refetch()}>
          <RotateCw /> {t("Refresh")}
        </Button>
      </CardHeader>
      <div className="p-4">
        <Loaded query={q}>{(v) => (v.text ? <Lines text={v.text} /> : <p className="text-sm text-muted-foreground">{t("The log is empty")}</p>)}</Loaded>
      </div>
    </Card>
  );
}

/** Asks before everyone on the internet can open the hub. */
export function usePublicWarning(d: Common) {
  const confirm = useConfirm();
  return () =>
    confirm({
      title: t("Open the hub to the internet?"),
      text: (
        <div className="space-y-2">
          <p>{t("Everyone who knows the address can then see the sign-in page. Only people with a password, and AI apps with a key or a sign-in, get further.")}</p>
          {!d.two_factor && <p className="font-medium text-foreground">{t("Your account has no two-factor sign-in yet. Turn it on in your account first, or right after this.")}</p>}
          {d.address_list && <p>{t("The list of allowed addresses in Settings also counts for these visitors.")}</p>}
        </div>
      ),
      action: t("Open to the internet"),
      danger: true,
    });
}

/** An https address of the hub: shows it, proves that it works, and offers it as the hub's public address. */
export function SecureAddress({ url, d, open, ready = true }: { url: string; d: Common; open: boolean; ready?: boolean }) {
  const { run, busy } = useAction();
  const confirm = useConfirm();
  const q = useQuery({
    queryKey: ["access-check", url, open],
    queryFn: () => api<{ ok: boolean; error: string | null }>("POST", "/access/check", { url }).catch((e: Error) => ({ ok: false, error: e.message })),
    enabled: ready,
    staleTime: 300_000,
    refetchOnWindowFocus: false,
  });
  const result = q.data;
  const checking = q.isFetching;
  const use = async () => {
    const text = d.public_url
      ? t("The hub then gives out {url} instead of {old}. AI apps that signed in through the old address may have to be connected again.", { url, old: d.public_url })
      : t("The hub then gives out {url} to AI apps. Apps that signed in through another address may have to be connected again.", { url });
    if (await confirm({ title: t("Use this as the public address?"), text, action: t("Use it") })) await run(() => api("PUT", "/access/public-url", { url }), t("Saved"));
  };
  return (
    <div className="space-y-3">
      <div className="flex flex-wrap items-center gap-2">
        <a href={url} target="_blank" rel="noreferrer" className="ltr font-mono text-sm break-all text-primary underline-offset-4 hover:underline">{url}</a>
        <CopyButton text={url} />
        {d.public_url === url && <Badge tone="accent">{t("Public address of the hub")}</Badge>}
        {checking ? <Badge>{t("Checking")}</Badge> : result?.ok ? <Badge tone="good">{t("Works")}</Badge> : result ? <Badge tone="warning">{t("Does not answer yet")}</Badge> : null}
      </div>
      {result?.error && !checking && (
        <Notice tone="warning">
          <p className="ltr">{result.error}</p>
          <p>{t("A new address can need a few minutes until everyone finds it.")}</p>
        </Notice>
      )}
      <div className="flex flex-wrap gap-2">
        <Button size="sm" variant="outline" busy={checking} onClick={() => q.refetch()}><RotateCw /> {t("Check now")}</Button>
        {open && d.public_url !== url && <Button size="sm" variant={result?.ok ? "default" : "outline"} busy={busy} disabled={!result?.ok} onClick={use}><Globe /> {t("Use as the hub's public address")}</Button>}
      </div>
      {open && !d.two_factor && (
        <Notice tone="warning">
          <p>{t("Everyone on the internet can open the sign-in page. Protect your account with two-factor sign-in.")}</p>
          <Link to="/account" className="inline-flex items-center gap-1.5 font-medium underline underline-offset-4"><ShieldAlert className="size-4" /> {t("Turn on two-factor sign-in")}</Link>
        </Notice>
      )}
    </div>
  );
}

