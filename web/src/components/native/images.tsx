import { Download, Pencil, Plus, Trash2, Upload } from "lucide-react";
import { useState, useRef } from "react";
import { toast } from "sonner";
import { Field, Row, Time, useConfirm } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardHeader } from "@/components/ui/card";
import { Switch } from "@/components/ui/controls";
import { Dialog, DialogContent, SheetContent } from "@/components/ui/dialog";
import { Input, Textarea } from "@/components/ui/input";
import { api, csrfToken, useAction, useApi } from "@/lib/api";
import { bytes } from "@/lib/format";
import { useI18n } from "@/lib/i18n";
import { useSession } from "@/lib/session";
import { DataTable } from "./data-table";
import { installAsks } from "./install";
import { AskField, collect, Shown, startOf, type Values, Work } from "./ops";
import { FromServer, Meter } from "./shared";

type Image = { id: string; name: string; system: string | null; size: number; sha256: string; source: string; verified: boolean; added_at: number };
type System = { id: string; name: string; family: string; can_download: boolean; min_memory_mb: number; min_disk_gb: number; images: string[] };
type Library = { systems: System[]; images: Image[] };

function UploadDialog({ onClose, onDone }: { onClose: () => void; onDone: () => void }) {
  const { t } = useI18n();
  const [file, setFile] = useState<File | null>(null);
  const [name, setName] = useState("");
  const [sum, setSum] = useState("");
  const [part, setPart] = useState<number | null>(null);
  const sending = useRef<XMLHttpRequest>(null);
  const go = () => {
    const x = new XMLHttpRequest();
    sending.current = x;
    x.open("POST", `/api/v1/native/images?${new URLSearchParams({ name: name.trim(), sha256: sum.trim() })}`);
    x.setRequestHeader("x-csrf-token", csrfToken());
    x.setRequestHeader("content-type", "application/octet-stream");
    x.upload.onprogress = (e) => setPart((e.loaded / e.total) * 100);
    x.onload = () => {
      setPart(null);
      if (x.status < 300) return toast.success(t("The image is in the library")), onDone();
      let text = t("The transfer was interrupted");
      try {
        text = JSON.parse(x.responseText).error.message;
      } catch {
        /* not from the hub */
      }
      toast.error(text, { duration: 10_000 });
    };
    x.onerror = () => (setPart(null), toast.error(t("The transfer was interrupted")));
    setPart(0);
    x.send(file);
  };
  return (
    <Dialog open onOpenChange={(o) => !o && (sending.current?.abort(), onClose())}>
      <DialogContent title={t("Add an image of your own")} description={t("An .iso file of an operating system. It is stored in the hub's data folder.")} onInteractOutside={(e) => e.preventDefault()} footer={<Button busy={part !== null} disabled={!file || !name.trim()} onClick={go}>{t("Upload")}</Button>}>
        <div className="space-y-4">
          <Field label={t("File")} required>{(id) => <Input id={id} type="file" accept=".iso" className="py-1.5" onChange={(e) => { const f = e.target.files?.[0] ?? null; setFile(f); if (f && !name) setName(f.name.replace(/\.iso$/i, "")); }} />}</Field>
          <Field label={t("Name")} required>{(id) => <Input id={id} value={name} maxLength={80} onChange={(e) => setName(e.target.value)} />}</Field>
          <Field label={t("SHA-256 checksum from the maker")} hint={t("The hub compares it with the file. Empty means that nobody checks it.")}>{(id) => <Input id={id} className="ltr font-mono text-[13px]" value={sum} onChange={(e) => setSum(e.target.value)} />}</Field>
          {part !== null && <Meter label={t("Progress")} value={part} wide />}
        </div>
      </DialogContent>
    </Dialog>
  );
}

export function ImageLibrary() {
  const { t } = useI18n();
  const { can } = useSession();
  const confirm = useConfirm();
  const { run, busy } = useAction();
  const [adding, setAdding] = useState(false);
  const q = useApi<Library>("/native/images", { every: 15_000 });
  const fetchIt = (x: System) => run(() => api("POST", `/native/images/${x.id}/download`), t("The download runs in the background now"));
  const remove = async (x: Image) => {
    if (await confirm({ title: t("Remove {name}?", { name: x.name }), text: t("The file is deleted from the hub. Copies on datastores stay."), action: t("Remove"), danger: true })) if (await run(async () => (await api("DELETE", `/native/images/${x.id}`), true), t("{name} was removed", { name: x.name }))) void q.refetch();
  };
  return (
    <div className="space-y-4">
      <Card>
        <CardHeader title={t("Images in the hub")} hint={t("They are used for automatic installations on every host.")} className="pb-3">
          {can("admin") && <Button size="sm" onClick={() => setAdding(true)}><Upload /> {t("Add an image of your own")}</Button>}
        </CardHeader>
        <FromServer query={q}>
          {(d) => (
            <DataTable rows={d.images} id={(x) => x.id} first={["name", 1]} empty={t("No image is here yet. The hub also fetches one by itself when an installation needs it.")} columns={[
              { key: "name", label: t("Name"), sort: (x) => x.name, cell: (x) => <div className="min-w-40"><bdi className="font-medium">{x.name}</bdi><span className="ltr block max-w-60 truncate font-mono text-xs text-muted-foreground" title={x.sha256}>{x.sha256}</span></div> },
              { key: "size", label: t("Size"), sort: (x) => x.size, cell: (x) => <span className="whitespace-nowrap">{bytes(x.size)}</span> },
              { key: "ok", label: t("Checksum"), cell: (x) => <Badge tone={x.verified ? "good" : "neutral"}>{x.verified ? t("Same as the maker's") : t("Not compared")}</Badge> },
              { key: "from", label: t("From"), cell: (x) => <span className="block max-w-56 truncate" title={x.source}><bdi>{x.source}</bdi></span> },
              { key: "at", label: t("Added"), sort: (x) => x.added_at, cell: (x) => <Time at={x.added_at} /> },
              { key: "do", label: t("Actions"), quiet: true, cell: (x) => can("admin") && <Button size="icon-sm" variant="ghost" aria-label={t("Remove {name}", { name: x.name })} onClick={() => void remove(x)}><Trash2 /></Button> },
            ]} />
          )}
        </FromServer>
      </Card>
      <Card>
        <CardHeader title={t("Systems that install themselves")} hint={t("For Windows you add an image from Microsoft yourself, and you need a license for it.")} className="pb-3" />
        <FromServer query={q}>
          {(d) => (
            <DataTable rows={d.systems} id={(x) => x.id} columns={[
              { key: "name", label: t("System"), sort: (x) => x.name, cell: (x) => <bdi className="font-medium">{x.name}</bdi> },
              { key: "ram", label: t("Memory at least"), sort: (x) => x.min_memory_mb, cell: (x) => <Shown label="" as="mb" value={x.min_memory_mb} /> },
              { key: "disk", label: t("Disk at least"), sort: (x) => x.min_disk_gb, cell: (x) => <Shown label="" as="gb" value={x.min_disk_gb} /> },
              { key: "have", label: t("Status"), cell: (x) => (x.images.length ? <Badge tone="good">{t("In the hub")}</Badge> : x.can_download ? t("Can be downloaded") : t("Needs your own image")) },
              { key: "do", label: t("Actions"), quiet: true, cell: (x) => can("admin") && x.can_download && !x.images.length && <Button size="sm" variant="ghost" disabled={busy} onClick={() => void fetchIt(x)}><Download /> {t("Download")}</Button> },
            ]} />
          )}
        </FromServer>
      </Card>
      <Work kind="esxi_image" />
      {adding && <UploadDialog onClose={() => setAdding(false)} onDone={() => (setAdding(false), void q.refetch())} />}
    </div>
  );
}

type Profile = { id: string; name: string; config: Values; has_product_key: boolean };
const asks = installAsks("profile");
function ProfileDialog({ profile, onClose, onDone }: { profile?: Profile; onClose: () => void; onDone: () => void }) {
  const { t } = useI18n();
  const { run, busy } = useAction();
  const [name, setName] = useState(profile?.name ?? "");
  const [v, setV] = useState<Values>(() => ({ ...startOf(asks, {}), ...profile?.config }));
  const [script, setScript] = useState<string>(profile?.config.script ?? "");
  const [key, setKey] = useState("");
  const [drop, setDrop] = useState(false);
  const save = async () => {
    const body = { name, config: { ...collect(asks, v), script, product_key: key.trim() }, remove_product_key: drop };
    if (await run(async () => (await api(profile ? "PUT" : "POST", profile ? `/native/profiles/${profile.id}` : "/native/profiles", body), true), t("Profile saved"))) onDone();
  };
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <SheetContent title={profile ? t("Change {name}", { name: profile.name }) : t("New profile")} description={t("Values for new machines. What is empty here is asked or chosen for each machine.")} onInteractOutside={(e) => e.preventDefault()} footer={<Button busy={busy} disabled={!name.trim()} onClick={save}>{t("Save")}</Button>}>
        <form className="space-y-4" autoComplete="off" onSubmit={(e) => e.preventDefault()}>
          <Field label={t("Name")} required>{(id) => <Input id={id} value={name} maxLength={80} onChange={(e) => setName(e.target.value)} />}</Field>
          {asks.map((a) => <AskField key={a.key} ask={a} target={null} value={v[a.key]} onChange={(x) => setV({ ...v, [a.key]: x })} />)}
          <Field label={t("Script to run at the end")} hint={t("It runs once, as administrator of the new machine: Bash on Linux, PowerShell on Windows. Only administrators of the hub can write it.")}>{(id) => <Textarea id={id} rows={6} className="ltr font-mono text-[13px]" spellCheck={false} value={script} onChange={(e) => setScript(e.target.value)} />}</Field>
          <Field label={t("Windows product key")} hint={profile?.has_product_key ? t("One is stored. Leave empty to keep it.") : t("Stored encrypted and never shown again.")}>{(id) => <Input id={id} className="ltr font-mono" value={key} onChange={(e) => setKey(e.target.value)} />}</Field>
          {profile?.has_product_key && <Row label={t("Delete the stored key")}>{(id) => <Switch id={id} checked={drop} onCheckedChange={setDrop} />}</Row>}
        </form>
      </SheetContent>
    </Dialog>
  );
}
export function Profiles() {
  const { t } = useI18n();
  const confirm = useConfirm();
  const { run } = useAction();
  const q = useApi<Profile[]>("/native/profiles");
  const [open, setOpen] = useState<Profile | "new" | null>(null);
  const done = () => (setOpen(null), void q.refetch());
  const remove = async (x: Profile) => {
    if (await confirm({ title: t("Remove {name}?", { name: x.name }), text: t("Machines made with it stay as they are."), action: t("Remove"), danger: true })) if (await run(async () => (await api("DELETE", `/native/profiles/${x.id}`), true), t("{name} was removed", { name: x.name }))) void q.refetch();
  };
  return (
    <Card>
      <CardHeader title={t("Deployment profiles")} hint={t("Sets of values for new machines. AI apps can use them by name, and cannot change them.")} className="pb-3">
        <Button size="sm" onClick={() => setOpen("new")}><Plus /> {t("New profile")}</Button>
      </CardHeader>
      <FromServer query={q}>
        {(all) => (
          <DataTable rows={all} id={(x) => x.id} first={["name", 1]} onPick={setOpen} empty={t("There are no profiles yet")} columns={[
            { key: "name", label: t("Name"), sort: (x) => x.name, cell: (x) => <bdi className="font-medium">{x.name}</bdi> },
            { key: "image", label: t("System"), cell: (x) => <bdi>{x.config.image ?? "–"}</bdi> },
            { key: "size", label: t("Size"), cell: (x) => <bdi className="whitespace-nowrap">{[x.config.cpus && `${x.config.cpus} CPU`, x.config.memory_mb && bytes(x.config.memory_mb * 1024 * 1024), x.config.disk_gb && `${x.config.disk_gb} GB`].filter(Boolean).join(" · ") || "–"}</bdi> },
            { key: "packages", label: t("Packages"), cell: (x) => <bdi>{x.config.packages?.join(", ") || "–"}</bdi> },
            { key: "do", label: t("Actions"), quiet: true, cell: (x) => <div className="flex justify-end gap-1"><Button size="icon-sm" variant="ghost" aria-label={t("Change {name}", { name: x.name })} onClick={() => setOpen(x)}><Pencil /></Button><Button size="icon-sm" variant="ghost" aria-label={t("Remove {name}", { name: x.name })} onClick={() => void remove(x)}><Trash2 /></Button></div> },
          ]} />
        )}
      </FromServer>
      {open && <ProfileDialog profile={open === "new" ? undefined : open} onClose={() => setOpen(null)} onDone={done} />}
    </Card>
  );
}
