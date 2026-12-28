import { useState } from "react";
import { useI18n } from "@/lib/i18n";
import { Field, Notice } from "./common";
import { Select, Switch } from "./ui/controls";
import { Input, Textarea } from "./ui/input";

type Schema = { type?: string | string[]; enum?: unknown[]; description?: string; title?: string; default?: unknown; properties?: Record<string, Schema>; required?: string[] };
const typeOf = (s: Schema) => (Array.isArray(s.type) ? s.type.find((x) => x !== "null") : s.type);

function JsonBox({ id, value, onChange }: { id?: string; value: unknown; onChange: (v: unknown) => void }) {
  const { t } = useI18n();
  const [text, setText] = useState(value === undefined ? "" : JSON.stringify(value, null, 2));
  const [bad, setBad] = useState(false);
  return (
    <>
      <Textarea
        id={id}
        value={text}
        rows={3}
        aria-invalid={bad}
        className="ltr font-mono text-[13px]"
        onChange={(e) => {
          setText(e.target.value);
          try {
            onChange(e.target.value.trim() ? JSON.parse(e.target.value) : undefined);
            setBad(false);
          } catch {
            setBad(true);
          }
        }}
      />
      {bad && <p className="text-[13px] text-destructive">{t("This is not valid JSON yet")}</p>}
    </>
  );
}

/** Inputs for a tool's arguments. Anything without a simple input is edited as JSON. */
export function SchemaForm({ schema, value, onChange }: { schema: Schema; value: Record<string, unknown>; onChange: (v: Record<string, unknown>) => void }) {
  const { t } = useI18n();
  const props = Object.entries(schema.properties ?? {});
  const set = (k: string, v: unknown) => {
    const n = { ...value };
    if (v === undefined) delete n[k];
    else n[k] = v;
    onChange(n);
  };
  if (!props.length) return <Notice>{t("This needs no input.")}</Notice>;
  return (
    <div className="space-y-4">
      {props.map(([k, s]) => {
        const v = value[k];
        const type = typeOf(s);
        return (
          <Field key={k} label={<span className="ltr font-mono text-[13px]">{k}</span>} hint={s.description && <span dir="auto">{s.description}</span>} required={schema.required?.includes(k)}>
            {(id) => {
              if (s.enum)
                return (
                  <Select
                    id={id}
                    value={v === undefined ? "" : JSON.stringify(v)}
                    onChange={(x) => set(k, x ? JSON.parse(x) : undefined)}
                    options={[{ value: "", label: t("Not set") }, ...s.enum.map((x) => ({ value: JSON.stringify(x), label: String(x) }))]}
                  />
                );
              if (type === "boolean") return <Switch id={id} checked={v === true} onCheckedChange={(x) => set(k, x)} className="block" />;
              if (type === "number" || type === "integer")
                return <Input id={id} type="number" step={type === "integer" ? 1 : "any"} value={v === undefined ? "" : String(v)} onChange={(e) => set(k, e.target.value === "" ? undefined : Number(e.target.value))} />;
              if (type === "string") return <Textarea id={id} rows={1} className="min-h-9" value={(v as string) ?? ""} onChange={(e) => set(k, e.target.value === "" && !schema.required?.includes(k) ? undefined : e.target.value)} />;
              return <JsonBox id={id} value={v} onChange={(x) => set(k, x)} />;
            }}
          </Field>
        );
      })}
    </div>
  );
}

export function startValues(schema: Schema): Record<string, unknown> {
  return Object.fromEntries(
    Object.entries(schema.properties ?? {})
      .map(([k, s]) => [k, s.default ?? (schema.required?.includes(k) && typeOf(s) === "boolean" ? false : undefined)])
      .filter(([, v]) => v !== undefined),
  );
}
