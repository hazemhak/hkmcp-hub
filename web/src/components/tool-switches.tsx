import { ShieldCheck, Wrench } from "lucide-react";
import { Fragment, useState } from "react";
import { Link } from "react-router";
import { api, type ToolRow, useAction } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { useSession } from "@/lib/session";
import { CodeBlock, Empty, useConfirm } from "./common";
import { Badge } from "./ui/badge";
import { Button } from "./ui/button";
import { Card } from "./ui/card";
import { Checkbox, Switch, Tip } from "./ui/controls";
import { Table, Td, Th } from "./ui/table";

const PAGE = 100;
const keyOf = (x: ToolRow) => `${x.server_id}/${x.name}`;

/** Tools with their on/off switch and the administrator's read-only confirmation. */
export function ToolSwitches({ tools, empty, showServer }: { tools: ToolRow[]; empty: string; showServer?: boolean }) {
  const { t } = useI18n();
  const { can } = useSession();
  const confirm = useConfirm();
  const { run, busy } = useAction();
  const [open, setOpen] = useState<string | null>(null);
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [shown, setShown] = useState(PAGE);
  const chosen = tools.filter((x) => picked.has(keyOf(x)));

  const change = async (list: ToolRow[], what: { enabled?: boolean; read_only?: boolean }) => {
    if (what.read_only && !(await confirm({
      title: t("Confirm {n} tools as read-only?", { n: list.length }),
      text: t("Read-only keys, users and endpoints will be able to use them. The hub cannot check this for you: a tool's own description may be wrong. If the tool changes later, the confirmation is removed."),
      action: t("They only read"),
    })))
      return;
    if (await run(() => api("PATCH", "/tools", { tools: list.map((x) => ({ server_id: x.server_id, name: x.name })), ...what }))) setPicked(new Set());
  };
  if (!tools.length)
    return (
      <Card>
        <Empty icon={Wrench} title={empty} />
      </Card>
    );
  return (
    <Card>
      {can("operator") && chosen.length > 0 && (
        <div className="flex flex-wrap items-center gap-2 border-b bg-accent px-4 py-2 text-sm">
          <span className="me-auto font-medium">{t("{n} selected", { n: chosen.length })}</span>
          <Button size="sm" variant="outline" disabled={busy} onClick={() => change(chosen, { enabled: true })}>
            {t("Turn on")}
          </Button>
          <Button size="sm" variant="outline" disabled={busy} onClick={() => change(chosen, { enabled: false })}>
            {t("Turn off")}
          </Button>
          {can("admin") && (
            <>
              <Button size="sm" variant="outline" disabled={busy} onClick={() => change(chosen, { read_only: true })}>
                <ShieldCheck /> {t("Confirm read-only")}
              </Button>
              <Button size="sm" variant="outline" disabled={busy} onClick={() => change(chosen, { read_only: false })}>
                {t("Not read-only")}
              </Button>
            </>
          )}
        </div>
      )}
      <Table>
        <thead>
          <tr>
            {can("operator") && (
              <Th className="w-8 pe-0">
                <Checkbox
                  aria-label={t("Select all")}
                  checked={chosen.length === tools.length ? true : chosen.length ? "indeterminate" : false}
                  onCheckedChange={(v) => setPicked(v ? new Set(tools.map(keyOf)) : new Set())}
                />
              </Th>
            )}
            <Th>{t("Tool")}</Th>
            {showServer && <Th className="max-md:hidden">{t("Server")}</Th>}
            <Th>
              <Tip text={t("Read-only access is limited to tools an administrator confirmed here")}>
                <span className="underline decoration-dotted underline-offset-4">{t("Read-only")}</span>
              </Tip>
            </Th>
            <Th className="text-end">{t("On")}</Th>
          </tr>
        </thead>
        <tbody>
          {tools.slice(0, shown).map((x) => {
            const key = keyOf(x);
            return (
              <Fragment key={key}>
                <tr className="hover:bg-muted/40">
                  {can("operator") && (
                    <Td className="pe-0">
                      <Checkbox
                        aria-label={t("Select {name}", { name: x.name })}
                        checked={picked.has(key)}
                        onCheckedChange={(v) => {
                          const n = new Set(picked);
                          if (v) n.add(key);
                          else n.delete(key);
                          setPicked(n);
                        }}
                      />
                    </Td>
                  )}
                  <Td className="max-w-0 w-full">
                    <button type="button" className="block w-full text-start outline-none focus-visible:underline" aria-expanded={open === key} onClick={() => setOpen(open === key ? null : key)}>
                      <span className="ltr block font-mono text-[13px] font-medium rtl:text-right">{x.name}</span>
                      <span className="block truncate text-[13px] text-muted-foreground rtl:text-right" dir="auto">
                        {x.description}
                      </span>
                    </button>
                  </Td>
                  {showServer && (
                    <Td className="whitespace-nowrap max-md:hidden">
                      <Link to={`/servers/${x.server_id}`} className="underline-offset-4 hover:underline">
                        {x.server}
                      </Link>
                    </Td>
                  )}
                  <Td>
                    {x.read_only ? (
                      <Badge tone="good">
                        <ShieldCheck /> {t("Confirmed")}
                      </Badge>
                    ) : x.annotations?.readOnlyHint ? (
                      <Tip text={t("The server says so. Nobody has confirmed it.")}>
                        <Badge>{t("Claimed")}</Badge>
                      </Tip>
                    ) : (
                      <span className="text-muted-foreground">–</span>
                    )}
                  </Td>
                  <Td className="text-end">
                    <Switch checked={x.enabled} disabled={!can("operator") || busy} aria-label={t("{name}: on or off", { name: x.name })} onCheckedChange={(enabled) => change([x], { enabled })} />
                  </Td>
                </tr>
                {open === key && (
                  <tr>
                    <td colSpan={5} className="space-y-3 border-t bg-muted/30 px-4 py-3 text-sm">
                      <p className="whitespace-pre-wrap rtl:text-right" dir="auto">
                        {x.description ?? t("No description")}
                      </p>
                      <p className="font-medium">{t("Input")}</p>
                      <CodeBlock code={JSON.stringify(x.input_schema, null, 2)} className="max-w-4xl" />
                      {can("admin") && (
                        <Button size="sm" variant="outline" disabled={busy} onClick={() => change([x], { read_only: !x.read_only })}>
                          <ShieldCheck /> {x.read_only ? t("Not read-only") : t("Confirm read-only")}
                        </Button>
                      )}
                    </td>
                  </tr>
                )}
              </Fragment>
            );
          })}
        </tbody>
      </Table>
      {tools.length > shown && (
        <div className="border-t p-3 text-center">
          <Button variant="outline" size="sm" onClick={() => setShown(shown + PAGE)}>
            {t("Show {n} more", { n: Math.min(PAGE, tools.length - shown) })}
          </Button>
        </div>
      )}
    </Card>
  );
}
