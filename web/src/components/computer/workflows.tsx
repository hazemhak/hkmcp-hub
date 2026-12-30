import { Pencil, Play, Plus, Trash2, Workflow as Icon } from "lucide-react";
import { useState } from "react";
import { CodeBlock, Empty, Field, Notice, Time, useConfirm } from "@/components/common";
import { FromServer } from "@/components/native/shared";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardHeader } from "@/components/ui/card";
import { Select } from "@/components/ui/controls";
import { Dialog, DialogContent } from "@/components/ui/dialog";
import { Input, Textarea } from "@/components/ui/input";
import { api, errorText, useAction, useApi } from "@/lib/api";
import type { Computer, Workflow } from "@/lib/computer";
import { number } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useSession } from "@/lib/session";

const example = [
  { action: "open_app", name: "notepad" },
  { action: "type", text: "{{text}}" },
];

export function Workflows({ computers }: { computers: Computer[] }) {
  const { t } = useI18n();
  const { can } = useSession();
  const confirm = useConfirm();
  const { run } = useAction();
  const q = useApi<Workflow[]>("/computers/workflows");
  const [edit, setEdit] = useState<Partial<Workflow> | null>(null);
  const [start, setStart] = useState<Workflow | null>(null);
  const remove = async (w: Workflow) => {
    if (await confirm({ title: t("Remove {name}?", { name: w.name }), text: t("AI apps can no longer run it."), action: t("Remove"), danger: true })) await run(() => api("DELETE", `/computers/workflows/${w.id}`), t("{name} was removed", { name: w.name }));
  };
  return (
    <Card>
      <CardHeader title={t("Saved workflows")} hint={t("Lists of actions that run as one, without the AI thinking in between. AI apps can save and run them too.")}>
        {can("admin") && (
          <Button size="sm" onClick={() => setEdit({ actions: example })}>
            <Plus /> {t("New workflow")}
          </Button>
        )}
      </CardHeader>
      <FromServer query={q}>
        {(all) =>
          all.length ? (
            <ul className="mt-3 divide-y border-t">
              {all.map((w) => (
                <li key={w.id} className="flex flex-wrap items-center gap-x-4 gap-y-2 px-4 py-3">
                  <div className="min-w-0 flex-1 basis-64 text-sm">
                    <p className="flex flex-wrap items-center gap-2 font-medium">
                      <span dir="auto">{w.name}</span> <Badge>{t("{n} actions", { n: number(w.actions.length) })}</Badge>
                    </p>
                    {w.description && (
                      <p className="text-muted-foreground" dir="auto">
                        {w.description}
                      </p>
                    )}
                    <p className="text-[13px] text-muted-foreground">
                      {t("Run {n} times", { n: number(w.runs) })} · {t("last")} <Time at={w.last_run_at} />
                    </p>
                  </div>
                  {can("admin") && (
                    <div className="flex gap-1">
                      <Button size="sm" variant="outline" onClick={() => setStart(w)}>
                        <Play className="rtl:rotate-180" /> {t("Run")}
                      </Button>
                      <Button size="icon-sm" variant="ghost" aria-label={t("Edit {name}", { name: w.name })} onClick={() => setEdit(w)}>
                        <Pencil />
                      </Button>
                      <Button size="icon-sm" variant="ghost" aria-label={t("Remove {name}", { name: w.name })} onClick={() => void remove(w)}>
                        <Trash2 />
                      </Button>
                    </div>
                  )}
                </li>
              ))}
            </ul>
          ) : (
            <Empty icon={Icon} title={t("No workflows yet")}>
              <p>{t("Write one here, or ask an AI app to save what it has just done.")}</p>
            </Empty>
          )
        }
      </FromServer>
      {edit && <Editor workflow={edit} onClose={() => setEdit(null)} />}
      {start && <Runner workflow={start} computers={computers.filter((c) => c.online)} onClose={() => setStart(null)} />}
    </Card>
  );
}

function Editor({ workflow: w, onClose }: { workflow: Partial<Workflow>; onClose: () => void }) {
  const { t } = useI18n();
  const [name, setName] = useState(w.name ?? "");
  const [description, setDescription] = useState(w.description ?? "");
  const [text, setText] = useState(() => JSON.stringify(w.actions, null, 2));
  const [error, setError] = useState("");
  const { run, busy } = useAction();
  const save = async () => {
    let actions: unknown;
    try {
      actions = JSON.parse(text);
    } catch (e) {
      setError(errorText(e));
      return;
    }
    setError("");
    if (await run(() => api("POST", "/computers/workflows", { id: w.id, name, description, actions }).catch((e) => (setError(errorText(e)), Promise.reject(e))), t("Saved"))) onClose();
  };
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent
        className="max-w-2xl"
        title={w.id ? t("Change the workflow") : t("New workflow")}
        footer={
          <Button busy={busy} disabled={!name.trim()} onClick={save}>
            {t("Save")}
          </Button>
        }
      >
        <div className="space-y-4">
          <Field label={t("Name")} required>
            {(id) => <Input id={id} dir="auto" maxLength={80} value={name} onChange={(e) => setName(e.target.value)} />}
          </Field>
          <Field label={t("Description")} hint={t("AI apps read it to choose the right workflow.")}>
            {(id) => <Input id={id} dir="auto" maxLength={500} value={description} onChange={(e) => setDescription(e.target.value)} />}
          </Field>
          <Field label={t("Actions")} hint={t("A JSON list, as computer_execute takes it. Words in double braces, like {example}, are filled in when it runs.", { example: "{{text}}" })}>
            {(id) => <Textarea id={id} spellCheck={false} className="ltr min-h-72 font-mono text-[13px]" value={text} onChange={(e) => setText(e.target.value)} />}
          </Field>
          {error && (
            <Notice tone="bad">
              <span dir="auto">{error}</span>
            </Notice>
          )}
        </div>
      </DialogContent>
    </Dialog>
  );
}

function Runner({ workflow: w, computers, onClose }: { workflow: Workflow; computers: Computer[]; onClose: () => void }) {
  const { t } = useI18n();
  const [id, setId] = useState(computers[0]?.id ?? "");
  const [inputs, setInputs] = useState<Record<string, string>>({});
  const [result, setResult] = useState<{ ok: boolean; error?: string } | null>(null);
  const { run, busy } = useAction();
  const start = async () => {
    setResult(null);
    const r = await run(() => api("POST", `/computers/${id}/execute`, { workflow: w.name, inputs: Object.fromEntries(w.inputs.map((k) => [k, inputs[k] ?? ""])) }));
    if (r) setResult(r);
  };
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent
        title={t("Run {name}", { name: w.name })}
        description={t("Closing this page ends the work.")}
        footer={
          <Button busy={busy} disabled={!id} onClick={start}>
            <Play className="rtl:rotate-180" /> {t("Run")}
          </Button>
        }
      >
        <div className="space-y-4">
          {computers.length ? (
            <Field label={t("Computer")}>{(f) => <Select id={f} value={id} onChange={setId} options={computers.map((c) => ({ value: c.id, label: c.name }))} />}</Field>
          ) : (
            <Notice tone="warning">{t("No computer is connected.")}</Notice>
          )}
          {w.inputs.map((k) => (
            <Field key={k} label={<span className="ltr font-mono">{k}</span>}>
              {(f) => <Input id={f} dir="auto" value={inputs[k] ?? ""} onChange={(e) => setInputs({ ...inputs, [k]: e.target.value })} />}
            </Field>
          ))}
          {result && (
            <>
              <Badge tone={result.ok ? "good" : "bad"}>{result.ok ? t("Done") : t("Failed")}</Badge>
              <CodeBlock code={JSON.stringify(result, null, 2)} />
            </>
          )}
        </div>
      </DialogContent>
    </Dialog>
  );
}
