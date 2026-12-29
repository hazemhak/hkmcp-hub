import { useMutation } from "@tanstack/react-query";
import { Play, Square, TerminalSquare } from "lucide-react";
import { useRef, useState } from "react";
import { CodeBlock, Field, Notice, useConfirm } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardHeader } from "@/components/ui/card";
import { Switch } from "@/components/ui/controls";
import { Input, Textarea } from "@/components/ui/input";
import { ApiError, api, useApi } from "@/lib/api";
import { ms } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { idName, type Job, type Preset, type Target } from "@/lib/native";
import { useSession } from "@/lib/session";
import { Jobs } from "./connections";
import { Problem } from "./shared";

type Result = { exit_code: number | null; stdout: string; stderr: string; duration_ms: number; truncated: boolean; timed_out: boolean; job_id?: string };

function Output({ r }: { r: Result }) {
  const { t } = useI18n();
  return (
    <div className="space-y-3 border-t p-4">
      <p className="flex flex-wrap items-center gap-2 text-sm">
        <Badge tone={r.timed_out ? "bad" : r.exit_code === 0 ? "good" : "warning"}>{r.timed_out ? t("Took too long and was stopped") : t("Exit code {n}", { n: r.exit_code ?? "–" })}</Badge>
        <span className="text-muted-foreground">{ms(r.duration_ms)}</span>
        {r.truncated && <span className="text-muted-foreground">{t("The output was longer than the limit and is cut.")}</span>}
      </p>
      {r.stdout && <CodeBlock code={r.stdout} />}
      {r.stderr && (
        <div>
          <p className="mb-1 text-[13px] font-medium">{t("Error output")}</p>
          <CodeBlock code={r.stderr} />
        </div>
      )}
      {!r.stdout && !r.stderr && <p className="text-sm text-muted-foreground">{t("No output")}</p>}
    </div>
  );
}

/** Runs one request that can be stopped. Leaving it stops the command on the server too. */
function useCommand(target: Target) {
  const { t } = useI18n();
  const confirm = useConfirm();
  const stop = useRef<AbortController>(null);
  const m = useMutation<Result | null, ApiError, { op: string; params: Record<string, unknown>; show: string }>({
    mutationFn: async ({ op, params, show }) => {
      const go = (yes: boolean) => {
        stop.current = new AbortController();
        return api<Result>("POST", "/native/run", { op, params: { [idName[target.manager]]: target.id, ...params }, confirm: yes }, stop.current.signal);
      };
      try {
        return await go(false);
      } catch (e) {
        if (!(e instanceof ApiError && e.code === "confirm_required")) throw e;
        if (!(await confirm({ title: t("Run this on {name}?", { name: target.name }), text: <pre className="ltr max-h-48 overflow-auto rounded bg-muted p-2 font-mono text-[13px] whitespace-pre-wrap">{show}</pre>, action: t("Run"), danger: true }))) return null;
        return await go(true);
      }
    },
  });
  return { ...m, stop: () => stop.current?.abort() };
}

function PresetForm({ target, preset }: { target: Target; preset: Preset }) {
  const { t } = useI18n();
  const [values, setValues] = useState<Record<string, string>>({});
  const c = useCommand(target);
  return (
    <li>
      <form
        className="flex flex-wrap items-end gap-3 px-4 py-3"
        onSubmit={(e) => {
          e.preventDefault();
          c.mutate({ op: `${target.manager}_run_preset`, params: { preset: preset.name, ...(preset.arguments.length && { arguments: values }) }, show: preset.command });
        }}
      >
        <div className="min-w-0 flex-1 basis-48">
          <p className="text-sm font-medium" dir="auto">
            {preset.name}
          </p>
          <p className="text-[13px] text-muted-foreground" dir="auto">
            {preset.description}
          </p>
        </div>
        {preset.arguments.map((a) => (
          <Field key={a} label={<span className="ltr font-mono text-[13px]">{a}</span>}>
            {(id) => <Input id={id} required value={values[a] ?? ""} className="ltr h-8 w-40" onChange={(e) => setValues({ ...values, [a]: e.target.value })} />}
          </Field>
        ))}
        {c.isPending ? (
          <Button size="sm" variant="outline" onClick={c.stop}>
            <Square /> {t("Stop")}
          </Button>
        ) : (
          <Button size="sm" type="submit" variant="outline">
            <Play /> {t("Run")}
          </Button>
        )}
      </form>
      {c.error && c.error.name !== "AbortError" && (
        <div className="px-4 pb-3">
          <Problem error={c.error} />
        </div>
      )}
      {c.data && <Output r={c.data} />}
    </li>
  );
}

export function Commands({ target }: { target: Target }) {
  const { t } = useI18n();
  const { can } = useSession();
  const win = target.manager === "windows";
  const [code, setCode] = useState("");
  const [dir, setDir] = useState("");
  const [timeout, setTimeout_] = useState("");
  const [sudo, setSudo] = useState(false);
  const [background, setBackground] = useState(false);
  const c = useCommand(target);
  const presets = useApi<Preset[]>(`/native/presets?manager=${target.manager}`).data ?? [];
  const jobs = useApi<{ jobs: Job[] }>(`/native/connections?manager=${target.manager}`, { every: 5000 }).data?.jobs.filter((j) => j.target_id === target.id) ?? [];
  const canSudo = !win && target.config.elevation !== "none";
  const run = () =>
    c.mutate({
      op: background ? `${target.manager}_job_start` : win ? "windows_powershell" : "ssh_execute",
      params: { command: code, ...(dir.trim() && { directory: dir.trim() }), ...(timeout && { timeout_secs: Number(timeout) }), ...(sudo && canSudo && !background && { sudo: true }) },
      show: code,
    });
  return (
    <div className="space-y-4">
      <Card>
        <CardHeader title={win ? t("Run PowerShell") : t("Run a command")} hint={win ? t("Runs without a window and cannot ask questions. Every run starts clean.") : t("Runs without a terminal and cannot ask questions.")} />
        <form
          className="space-y-3 p-4"
          onSubmit={(e) => {
            e.preventDefault();
            run();
          }}
        >
          {!can("admin") && <Notice>{t("Your role can only run what the permissions of this machine allow. Anything else waits for an administrator.")}</Notice>}
          <Textarea
            value={code}
            rows={4}
            aria-label={win ? t("PowerShell code") : t("Command")}
            placeholder={win ? "Get-Process | Sort-Object CPU -Descending | Select-Object -First 5" : "uname -a"}
            spellCheck={false}
            className="ltr font-mono text-[13px]"
            onChange={(e) => setCode(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && (e.ctrlKey || e.metaKey) && code.trim() && !c.isPending) run();
            }}
          />
          <div className="flex flex-wrap items-center gap-3">
            <Input value={dir} aria-label={t("Working directory")} placeholder={t("Working directory")} className="ltr h-8 w-56 font-mono text-[13px]" onChange={(e) => setDir(e.target.value)} />
            <Input type="number" min={1} max={background ? 86400 : 3600} value={timeout} aria-label={t("Stop after (seconds)")} placeholder={t("Stop after (seconds)")} className="h-8 w-44" onChange={(e) => setTimeout_(e.target.value)} />
            {canSudo && !background && (
              <label className="flex items-center gap-2 text-sm">
                <Switch checked={sudo} onCheckedChange={setSudo} /> {t("With sudo")}
              </label>
            )}
            <label className="flex items-center gap-2 text-sm">
              <Switch checked={background} onCheckedChange={setBackground} /> {t("In the background")}
            </label>
            <div className="ms-auto flex gap-2">
              {c.isPending && (
                <Button variant="outline" onClick={c.stop}>
                  <Square /> {t("Stop")}
                </Button>
              )}
              <Button type="submit" busy={c.isPending} disabled={!code.trim()}>
                {!c.isPending && <TerminalSquare />} {t("Run")}
              </Button>
            </div>
          </div>
          {c.error && c.error.name !== "AbortError" && <Problem error={c.error} />}
          {c.error?.name === "AbortError" && <p className="text-sm text-muted-foreground">{t("Stopped.")}</p>}
        </form>
        {c.data && !c.data.job_id && <Output r={c.data} />}
      </Card>
      {presets.length > 0 && (
        <Card>
          <CardHeader title={t("Prepared commands")} hint={t("Written by an administrator in the Settings tab.")} className="pb-2" />
          <ul className="divide-y border-t">
            {presets.map((p) => (
              <PresetForm key={p.id} target={target} preset={p} />
            ))}
          </ul>
        </Card>
      )}
      <Jobs manager={target.manager} jobs={jobs} hideEmpty />
    </div>
  );
}
