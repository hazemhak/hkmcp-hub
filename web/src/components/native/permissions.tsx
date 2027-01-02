import { useState } from "react";
import { Field, ListEditor } from "@/components/common";
import { Button } from "@/components/ui/button";
import { Dialog, SheetContent } from "@/components/ui/dialog";
import { api, useAction, useApi } from "@/lib/api";
import { useI18n } from "@/lib/i18n";
import { folderExample, type Group, type Rule, type Target } from "@/lib/native";
import { FullControl } from "./full-control";
import { RuleEditor } from "./rule-editor";

export function PermissionsDialog({ target, onClose }: { target: Target; onClose: () => void }) {
  const { t } = useI18n();
  const { run, busy } = useAction();
  const groups = useApi<Group[]>(`/native/groups?manager=${target.manager}`).data ?? [];
  const [rule, setRule] = useState<Rule>(target.rule);
  const [paths, setPaths] = useState(target.config.allowed_paths);
  const win = target.manager === "windows";
  const [full, setFull] = useState(target.config.full_control);
  const save = async () => {
    const r = await run(async () => {
      const saved = await api("POST", `/native/targets/${target.id}/permissions`, { rule, allowed_paths: paths.map((p) => p.trim()).filter(Boolean) });
      if (win && full !== target.config.full_control) await api("POST", `/native/targets/${target.id}/full-control`, { on: full, understood: full });
      return saved;
    }, t("Permissions saved"));
    if (r) onClose();
  };
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <SheetContent
        title={t("Permissions of {name}", { name: target.name })}
        description={t("What AI apps and people with the Operator role may do. The hub checks this on every call.")}
        footer={
          <>
            <Button variant="outline" onClick={onClose}>
              {t("Cancel")}
            </Button>
            <Button busy={busy} onClick={save}>
              {t("Save")}
            </Button>
          </>
        }
      >
        <div className="space-y-5">
          {target.manager === "ssh" && <FullControl target={target} />}
          <Field label={t("Allowed folders")} hint={t("The file tools stay inside these folders. With the Administrator profile an empty list means every folder; otherwise it means none.")}>
            {(id) => <ListEditor id={id} value={paths} placeholder={folderExample[target.manager]} addLabel={t("Add a folder")} onChange={setPaths} />}
          </Field>
          <RuleEditor manager={target.manager} kind="target" value={rule} onChange={setRule} inherited={groups.find((g) => g.id === target.group_id)?.rule.profile ?? null} full={win ? { name: target.name, on: full, set: setFull } : undefined} />
        </div>
      </SheetContent>
    </Dialog>
  );
}
