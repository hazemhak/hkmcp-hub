import { CircleCheck, CircleX, FlaskConical, Play, Square } from "lucide-react";
import { useDeferredValue, useRef, useState } from "react";
import { CodeBlock, Empty, Field, Loaded, Notice, PageHeader, SearchInput } from "@/components/common";
import { SchemaForm, startValues } from "@/components/schema-form";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardHeader } from "@/components/ui/card";
import { Select, Tabs, TabsList, TabsTrigger } from "@/components/ui/controls";
import { Input } from "@/components/ui/input";
import { api, errorText, type Group, useApi } from "@/lib/api";
import { ms } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { cn } from "@/lib/utils";

type Kind = "tool" | "prompt" | "resource";
type Item = { kind: Kind; name: string; label: string; description?: string; schema: any; template?: boolean };
type Result = { ok: boolean; result?: any; error?: { code: number; message: string; data: unknown }; duration_ms: number };

function Content({ item }: { item: any }) {
  const { t } = useI18n();
  if (item.type === "text" || typeof item.text === "string") {
    let text = String(item.text);
    try {
      text = JSON.stringify(JSON.parse(text), null, 2);
    } catch {
      /* plain text */
    }
    return <CodeBlock code={text} />;
  }
  if (item.type === "image" && /^image\/(png|jpeg|gif|webp)$/.test(item.mimeType)) return <img src={`data:${item.mimeType};base64,${item.data}`} alt={t("Image from the tool")} className="max-h-96 rounded-lg border" />;
  if (item.type === "resource" && item.resource) return <Content item={item.resource} />;
  return <CodeBlock code={JSON.stringify(item, null, 2)} />;
}

function Runner({ group, item }: { group: string; item: Item }) {
  const { t } = useI18n();
  const [args, setArgs] = useState<Record<string, unknown>>(() => startValues(item.schema));
  const [uri, setUri] = useState(item.name);
  const [running, setRunning] = useState(false);
  const [result, setResult] = useState<Result | null>(null);
  const [failed, setFailed] = useState("");
  const [raw, setRaw] = useState(false);
  const abort = useRef<AbortController>(undefined);
  const run = async () => {
    abort.current = new AbortController();
    setRunning(true);
    setResult(null);
    setFailed("");
    try {
      setResult(await api("POST", `/playground/${group}/run`, { kind: item.kind, name: item.kind === "resource" ? uri : item.name, arguments: args }, abort.current.signal));
    } catch (e) {
      setFailed((e as Error).name === "AbortError" ? t("Cancelled") : errorText(e));
    }
    setRunning(false);
  };
  const missing = ((item.schema.required ?? []) as string[]).filter((k) => args[k] === undefined);
  const toolFailed = result?.result?.isError === true;
  const contents: any[] = result?.result?.content ?? result?.result?.contents ?? result?.result?.messages?.map((m: any) => m.content) ?? [];
  return (
    <div className="space-y-5">
      <Card>
        <div className="border-b p-4">
          <h2 className="ltr font-mono text-sm font-semibold break-all rtl:text-right">{item.label}</h2>
          {item.description && (
            <p className="mt-1 line-clamp-6 text-sm whitespace-pre-wrap text-muted-foreground rtl:text-right" dir="auto">
              {item.description}
            </p>
          )}
        </div>
        <form
          className="space-y-4 p-4"
          onSubmit={(e) => {
            e.preventDefault();
            void run();
          }}
        >
          {item.kind === "resource" ? (
            item.template ? <Field label={t("Address")} hint={t("Replace the parts in braces.")}>{(id) => <Input id={id} value={uri} className="ltr font-mono text-[13px]" onChange={(e) => setUri(e.target.value)} />}</Field> : null
          ) : (
            <SchemaForm schema={item.schema} value={args} onChange={setArgs} />
          )}
          <div className="flex items-center gap-2">
            <Button type="submit" disabled={running || missing.length > 0} busy={running}>
              {!running && <Play className="rtl:-scale-x-100" />} {t("Run")}
            </Button>
            {running && (
              <Button variant="outline" onClick={() => abort.current?.abort()}>
                <Square /> {t("Cancel")}
              </Button>
            )}
            {missing.length > 0 && <span className="text-[13px] text-muted-foreground">{t("Still needed: {names}", { names: missing.join(", ") })}</span>}
          </div>
        </form>
      </Card>
      {failed && <Notice tone="bad">{failed}</Notice>}
      {result && (
        <Card>
          <CardHeader title={t("Result")}>
            <Badge tone={result.ok && !toolFailed ? "good" : "bad"}>
              {result.ok && !toolFailed ? <CircleCheck /> : <CircleX />} {result.ok && !toolFailed ? t("Succeeded") : t("Failed")}
            </Badge>
            <span className="text-sm text-muted-foreground tabular-nums">{ms(result.duration_ms)}</span>
            <Button size="sm" variant="ghost" aria-pressed={raw} onClick={() => setRaw(!raw)}>
              {raw ? t("Readable") : t("Raw JSON")}
            </Button>
          </CardHeader>
          <div className="space-y-3 p-4">
            {!result.ok && !raw && <Notice tone="bad">{result.error!.message}</Notice>}
            {raw || (result.ok && !contents.length) ? <CodeBlock code={JSON.stringify(result.ok ? result.result : result.error, null, 2)} /> : contents.map((c, i) => <Content key={i} item={c} />)}
            {!raw && result.result?.structuredContent && (
              <>
                <p className="text-sm font-medium">{t("Structured result")}</p>
                <CodeBlock code={JSON.stringify(result.result.structuredContent, null, 2)} />
              </>
            )}
          </div>
        </Card>
      )}
    </div>
  );
}

export function Playground() {
  const { t } = useI18n();
  const groups = useApi<Group[]>("/groups");
  const [chosen, setGroup] = useState("");
  const group = chosen || groups.data?.find((g) => g.slug === "" && g.enabled)?.id || groups.data?.[0]?.id || "";
  const q = useApi<any>(group ? `/playground/${group}` : null);
  const [kind, setKind] = useState<Kind>("tool");
  const [text, setText] = useState("");
  const [name, setName] = useState<string | null>(null);
  const needle = useDeferredValue(text.toLowerCase());
  const items: Item[] = !q.data
    ? []
    : kind === "tool"
      ? q.data.tools.map((x: any) => ({ kind, name: x.name, label: x.name, description: x.description, schema: x.inputSchema ?? {} }))
      : kind === "prompt"
        ? q.data.prompts.map((x: any) => ({
            kind, name: x.name, label: x.name, description: x.description,
            schema: { properties: Object.fromEntries((x.arguments ?? []).map((a: any) => [a.name, { type: "string", description: a.description }])), required: (x.arguments ?? []).filter((a: any) => a.required).map((a: any) => a.name) },
          }))
        : [
            ...q.data.resources.map((x: any) => ({ kind, name: x.uri, label: x.uri, description: x.description ?? x.name, schema: {} })),
            ...q.data.templates.map((x: any) => ({ kind, name: x.uriTemplate, label: x.uriTemplate, description: x.description ?? x.name, schema: {}, template: true })),
          ];
  const list = items.filter((i) => `${i.label} ${i.description ?? ""}`.toLowerCase().includes(needle));
  const item = items.find((i) => i.name === name) ?? null;
  return (
    <>
      <PageHeader title={t("MCP Playground")} hint={t("Runs real requests through an endpoint, with your own permissions.")}>
        <Select
          className="w-56"
          aria-label={t("Endpoint")}
          value={group}
          onChange={(v) => {
            setGroup(v);
            setName(null);
          }}
          options={(groups.data ?? []).map((g) => ({ value: g.id, label: g.name }))}
        />
      </PageHeader>
      {groups.data?.length === 0 ? (
        <Notice tone="warning">{t("There is no endpoint you can use.")}</Notice>
      ) : (
        <div className="grid items-start gap-5 lg:grid-cols-[22rem_1fr]">
          <Card className="overflow-hidden">
            <Tabs
              value={kind}
              onValueChange={(v) => {
                setKind(v as Kind);
                setName(null);
                setText("");
              }}
            >
              <TabsList className="px-2">
                <TabsTrigger value="tool">{t("Tools")}</TabsTrigger>
                <TabsTrigger value="prompt">{t("Prompts")}</TabsTrigger>
                <TabsTrigger value="resource">{t("Resources")}</TabsTrigger>
              </TabsList>
            </Tabs>
            <div className="p-2">
              <SearchInput value={text} onChange={setText} placeholder={t("Find by name")} className="sm:w-full" />
            </div>
            <Loaded query={q}>
              {() => (
                <ul className="max-h-[60vh] overflow-y-auto px-2 pb-2">
                  {list.slice(0, 300).map((i) => (
                    <li key={i.name}>
                      <button
                        type="button"
                        aria-current={name === i.name}
                        onClick={() => setName(i.name)}
                        className={cn("w-full rounded-lg px-2.5 py-2 text-start outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring", name === i.name && "bg-accent text-accent-foreground")}
                      >
                        <span className="ltr block truncate font-mono text-[13px] rtl:text-right">{i.label}</span>
                        <span className="block truncate text-xs text-muted-foreground rtl:text-right" dir="auto">
                          {i.description}
                        </span>
                      </button>
                    </li>
                  ))}
                  {!list.length && <li className="px-3 py-8 text-center text-sm text-muted-foreground">{t("Nothing here")}</li>}
                </ul>
              )}
            </Loaded>
          </Card>
          {item ? (
            <Runner key={group + item.kind + item.name} group={group} item={item} />
          ) : (
            <Card>
              <Empty icon={FlaskConical} title={t("Pick something to try")} />
            </Card>
          )}
        </div>
      )}
    </>
  );
}
