import { type FormEvent, useState } from "react";
import { api, type Group, type UserRow, useAction, useApi } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useSession } from "@/lib/session";
import { Field, Row } from "./common";
import { Button } from "./ui/button";
import { Checkbox, Select, Switch } from "./ui/controls";
import { Dialog, DialogContent } from "./ui/dialog";
import { Input } from "./ui/input";

export function NewKey({ group, onClose, onCreated }: { group?: string; onClose: () => void; onCreated: (token: string) => void }) {
  const { t } = useI18n();
  const { can, user } = useSession();
  const { run, busy } = useAction();
  const groups = useApi<Group[]>("/groups").data ?? [];
  const users = useApi<UserRow[]>(can("admin") ? "/users" : null).data ?? [];
  const [name, setName] = useState("");
  const [picked, setPicked] = useState<string[]>(group ? [group] : []);
  const [readOnly, setReadOnly] = useState(false);
  const [days, setDays] = useState("90");
  const [rate, setRate] = useState("");
  const [owner, setOwner] = useState(user.id);
  const submit = async (e: FormEvent) => {
    e.preventDefault();
    e.stopPropagation();
    const r = await run(() => api("POST", "/keys", { name, groups: picked, read_only: readOnly, rate_limit_per_min: Number(rate) || 0, expires_in_days: Number(days) || null, user_id: owner }));
    if (r) onCreated(r.token);
  };
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent title={t("Create an API key")}>
        <form onSubmit={submit} className="space-y-4">
          <Field label={t("Name")} hint={t("Say where it is used, so you know what stops when you revoke it.")}>
            {(id) => <Input id={id} required maxLength={80} autoFocus value={name} placeholder={t("Laptop, Claude Code")} onChange={(e) => setName(e.target.value)} />}
          </Field>
          {can("admin") && users.length > 1 && <Field label={t("Belongs to")} hint={t("The key can never do more than its user.")}>{(id) => <Select id={id} value={owner} onChange={setOwner} options={users.map((u) => ({ value: u.id, label: u.username }))} />}</Field>}
          <fieldset className="space-y-2">
            <legend className="text-sm font-medium">{t("Endpoints")}</legend>
            <p className="text-[13px] text-muted-foreground">{t("Without a choice it works for every endpoint its user may use.")}</p>
            {groups.map((g) => (
              <label key={g.id} className="flex cursor-pointer items-center gap-2.5 text-sm">
                <Checkbox checked={picked.includes(g.id)} onCheckedChange={(v) => setPicked(v ? [...picked, g.id] : picked.filter((x) => x !== g.id))} /> {g.name}
                <span className="ltr font-mono text-xs text-muted-foreground">/{g.slug}</span>
              </label>
            ))}
          </fieldset>
          <Row label={t("Read-only")} hint={t("Only tools that an administrator confirmed as read-only")}>
            {(id) => <Switch id={id} checked={readOnly} onCheckedChange={setReadOnly} />}
          </Row>
          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <Field label={t("Expires")}>
              {(id) => (
                <Select
                  id={id}
                  value={days}
                  onChange={setDays}
                  options={[
                    ...[7, 30, 90, 365].map((d) => ({ value: String(d), label: t("after {n} days", { n: d }) })),
                    { value: "0", label: t("never") },
                  ]}
                />
              )}
            </Field>
            <Field label={t("Requests per minute")}>{(id) => <Input id={id} type="number" min={0} value={rate} placeholder={t("No limit")} onChange={(e) => setRate(e.target.value)} />}</Field>
          </div>
          <Button type="submit" className="w-full" busy={busy}>
            {t("Create key")}
          </Button>
        </form>
      </DialogContent>
    </Dialog>
  );
}
