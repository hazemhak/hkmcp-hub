import { Archive, Camera, Copy, FileText, FolderPlus, Image as ImageIcon, Info, Link2, MoveRight, Package as PackageIcon, Pause, Pencil, Play, Plus, Power, RotateCcw, Save, Search, Square, SquarePen, Trash2, Unlink, UserRound } from "lucide-react";
import { useState } from "react";
import { CopyButton, Notice, SearchInput, Time } from "@/components/common";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardHeader } from "@/components/ui/card";
import { Dialog, DialogContent, SheetContent } from "@/components/ui/dialog";
import { Textarea } from "@/components/ui/input";
import { bytes } from "@/lib/format";
import { mark, useI18n } from "@/lib/i18n";
import { type Target, useCatalog, useOp } from "@/lib/native";
import { downloadFile } from "@/lib/transfers";
import { useSession } from "@/lib/session";
import { Browser } from "./browser";
import { type Act, ActButtons, type Ask, type Col, LookView, OpFacts, OpTable, Shown, useActs } from "./ops";
import { FromServer, Meter, used } from "./shared";

type Any = any;
export type Feature = "system" | "storage" | "files" | "docker" | "projects" | "backup" | "snapshots" | "certificates" | "network" | "reverse_proxy" | "packages" | "users" | "surveillance" | "drive" | "photos" | "downloads";
/** What the NAS said it can do. Before the first connection nothing is known, so nothing is hidden. */
export const has = (x: Target, f: Feature) => x.facts?.features?.[f] !== false;
/** Says what the account, or a switch of this device, keeps from working. */
const Alerts = ({ all }: { all: Any[] }) =>
  all.length > 0 && (
    <Notice tone={all.some((x) => x.level === "critical") ? "bad" : "warning"}>
      {all.map((x, i) => <p key={i}><bdi className="font-medium">{x.name}</bdi>: <bdi>{x.text}</bdi></p>)}
    </Notice>
  );

export function SynologyOverview({ target }: { target: Target }) {
  const { t } = useI18n();
  const every = (useCatalog().data?.refresh_secs ?? 15) * 1000;
  const q = useOp("synology_system_status", target.id, {}, { every });
  const bar = (label: string, percent: number | null | undefined, right?: string) => <div className="space-y-1"><p className="flex justify-between gap-2 text-[13px] text-muted-foreground"><bdi>{label}</bdi><span>{right}</span></p><Meter label={label} value={percent} wide /></div>;
  return (
    <div className="space-y-4">
      <Card>
        <CardHeader title={t("Load")} className="pb-3" />
        <FromServer query={q}>
          {(d) => (
            <div className="space-y-4 px-4 pb-4">
              <Alerts all={d.alerts ?? []} />
              <div className="grid gap-5 sm:grid-cols-2">
                {d.cpu && bar(t("Processor"), d.cpu.percent, d.cpu.load?.join(" · "))}
                {d.memory && bar(t("Memory"), d.memory.percent, used(d.memory.used, d.memory.total))}
                {d.disks?.map((x: Any) => <div key={x.mount}>{bar(x.mount, x.percent, used(x.used, x.total))}</div>)}
              </div>
              <div className="flex flex-wrap gap-x-8 gap-y-2 text-sm">
                {d.temperature != null && <span className="flex gap-2">{t("Temperature")} <Shown label="" as="celsius" value={d.temperature} /></span>}
                {d.network?.map((n: Any) => <span key={n.name} className="tabular-nums"><bdi className="text-muted-foreground">{n.name}</bdi> ↓ <bdi>{bytes(n.received_per_second ?? 0)}</bdi> ↑ <bdi>{bytes(n.sent_per_second ?? 0)}</bdi> {t("per second")}</span>)}
              </div>
            </div>
          )}
        </FromServer>
      </Card>
      <OpFacts op="synology_system_info" target={target.id} title={mark("Device")} cols={[{ at: "model", label: mark("Model"), as: "ltr" }, { at: "os", label: mark("System"), as: "ltr" }, { at: "serial", label: mark("Serial number"), as: "ltr" }, { at: "cpu_model", label: mark("Processor model"), as: "ltr" }, { at: "cpu_cores", label: mark("Physical cores") }, { at: "memory", label: mark("Installed RAM"), as: "bytes" }, { at: "uptime_seconds", label: mark("Running for"), as: "seconds" }, { at: "time", label: mark("Time on the device"), as: "ltr" }, { at: "ntp_server", label: mark("Time server"), as: "ltr" }, { at: "administrator", label: mark("The account is an administrator"), as: "yes" }]} />
    </div>
  );
}

const access: Ask[] = [{ key: "name", label: mark("Account or group"), need: true }, { key: "kind", label: mark("Kind"), kind: "pick", need: true, start: () => "users", options: [["users", mark("Account")], ["groups", mark("Group")]] }, { key: "access", label: mark("May"), kind: "pick", need: true, options: [["write", mark("Read and write")], ["read", mark("Only read")], ["deny", mark("Nothing")], ["none", mark("As its groups")]] }];
export const SynologyStorage = ({ target }: { target: Target }) => (
  <div className="space-y-4">
    <OpTable op="synology_list_volumes" target={target.id} list="volumes" title={mark("Volumes")} cols={[{ at: "name", label: mark("Name"), as: "ltr" }, { at: "state", label: mark("Status"), as: "state" }, { at: "percent", label: mark("Used"), as: "percent" }, { at: "available", label: mark("Free"), as: "bytes" }, { at: "total", label: mark("Size"), as: "bytes" }, { at: "file_system", label: mark("File system"), as: "ltr" }]} />
    <OpTable op="synology_list_disks" target={target.id} list="disks" title={mark("Disks")} cols={[{ at: "name", label: mark("Name"), as: "ltr" }, { at: "state", label: mark("Status"), as: "state" }, { at: "smart", label: "S.M.A.R.T.", as: "state" }, { at: "temperature", label: mark("Temperature"), as: "celsius" }, { at: "size", label: mark("Size"), as: "bytes" }, { at: "model", label: mark("Model"), as: "ltr" }, { at: "bad_sectors", label: mark("Bad sectors"), as: "number" }, { at: "remaining_life", label: mark("Life left (%)"), as: "number" }]}
      look={{ label: mark("S.M.A.R.T. values"), icon: Info, read: true, look: { op: "synology_smart_status", params: (r) => ({ disk: r.id }), title: (r) => r.name, more: (d) => <Smart values={d.values} /> } }}>
      {() => <Health target={target} />}
    </OpTable>
    <OpTable op="synology_storage_pools" target={target.id} list="pools" name="id" title={mark("Storage pools")} cols={[{ at: "id", label: mark("Name"), as: "ltr" }, { at: "state", label: mark("Status"), as: "state" }, { at: "raid", label: "RAID", as: "ltr" }, { at: "disks", label: mark("Disks"), as: "ltr" }, { at: "total", label: mark("Size"), as: "bytes" }, { at: "progress", label: mark("Progress") }]} />
    <OpTable op="synology_list_shared_folders" target={target.id} list="folders" id="name" title={mark("Shared folders")} search first={["name", 1]} cols={[{ at: "name", label: mark("Name"), as: "ltr" }, { at: "description", label: mark("Description") }, { at: "volume", label: mark("Volume"), as: "ltr" }, { at: "encrypted", label: mark("Encrypted"), as: "yes" }, { at: "recycle_bin", label: mark("Recycle bin"), as: "yes" }]}
      acts={[
        { label: mark("Who may use it"), icon: UserRound, read: true, look: { op: "synology_folder_permissions", params: (r) => ({ share: r.name, limit: 1000 }), tables: [{ at: "permissions", label: mark("Accounts"), cols: [{ at: "name", label: mark("Name") }, { at: "access", label: mark("May"), as: "ltr" }, { at: "from_groups", label: mark("From its groups"), as: "ltr" }, { at: "administrator", label: mark("Administrator"), as: "yes" }] }] } },
        { label: mark("Change who may use it"), icon: UserRound, admin: true, op: "synology_set_folder_permission", params: (r) => ({ share: r.name }), asks: access },
        { label: mark("How large it is"), icon: Info, look: { op: "synology_folder_size", params: (r) => ({ path: r.path }), facts: [{ at: "path", label: mark("Folder"), as: "code" }, { at: "size", label: mark("Size"), as: "bytes" }, { at: "files", label: mark("Files"), as: "number" }, { at: "folders", label: mark("Folders"), as: "number" }, { at: "complete", label: mark("Counted completely"), as: "yes" }] } },
        ...(has(target, "snapshots") ? [{ label: mark("Snapshots"), icon: Camera, read: true, look: { op: "synology_list_snapshots", params: (r: Any) => ({ share: r.name }), facts: [{ at: "total", label: mark("Snapshots"), as: "number" }] as Col[], tables: [{ at: "snapshots", label: mark("Snapshots"), cols: [{ at: "time", label: mark("Created") }, { at: "desc", label: mark("Description") }, { at: "lock", label: mark("Locked"), as: "yes" as const }] }] } }] : []),
      ]} />
  </div>
);
function Health({ target }: { target: Target }) {
  const q = useOp("synology_disk_health", target.id);
  return q.data?.problems?.length ? <div className="px-4 pb-3"><Alerts all={q.data.problems} /></div> : null;
}
/** The tables of values differ between kinds of disks, so their own names stay. */
function Smart({ values }: { values: Any }) {
  const { t } = useI18n();
  const rows: Any[] = Array.isArray(values) ? values : (Object.values(values ?? {}).find((v) => Array.isArray(v) && v.length) as Any[] | undefined) ?? [];
  if (!rows.length || typeof rows[0] !== "object") return <p className="text-sm text-muted-foreground">{t("The disk gives no values.")}</p>;
  const keys = [...new Set(rows.flatMap((r) => Object.keys(r)))].slice(0, 7);
  return <div className="overflow-x-auto rounded-lg border"><table className="ltr w-full text-sm" dir="ltr"><thead><tr>{keys.map((k) => <th key={k} className="px-3 py-2 text-left text-xs text-muted-foreground">{k}</th>)}</tr></thead><tbody>{rows.map((r, i) => <tr key={i} className="border-t">{keys.map((k) => <td key={k} className="px-3 py-1.5">{String(r[k] ?? "")}</td>)}</tr>)}</tbody></table></div>;
}

function TextEditor({ target, path, onClose }: { target: Target; path: string; onClose: () => void }) {
  const { t } = useI18n();
  const { can } = useSession();
  const use = useActs(target.id);
  const q = useOp<Any>("synology_read_file", target.id, { path });
  const [draft, setDraft] = useState<string | null>(null);
  const save: Act = { label: mark("Save"), icon: Save, op: "synology_write_file", params: () => ({ path, content: draft ?? "", overwrite: true }), text: mark("The file on the NAS is replaced."), done: mark("Saved") };
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <SheetContent className="max-w-4xl" title={<span className="ltr font-mono text-sm break-all">{path}</span>} footer={can("operator") && draft !== null && <ActButtons use={use} acts={[save]} />}>
        <FromServer query={q}>{(d) => <Textarea aria-label={t("Text of the file")} rows={28} className="ltr font-mono text-[13px]" spellCheck={false} value={draft ?? d.content} onChange={(e) => setDraft(e.target.value)} />}</FromServer>
        {use.dialogs}
      </SheetContent>
    </Dialog>
  );
}
const path = (r: Any) => ({ path: r.path });
const to: Ask = { key: "to", label: mark("Target folder"), need: true, ltr: true, placeholder: "/backup" };
const overwrite: Ask = { key: "overwrite", label: mark("Replace files of the same name"), kind: "switch" };
const isDir = (r: Any) => r.type === "folder";
const inShare = (r: Any) => String(r.path).lastIndexOf("/") > 0;
export function SynologyFiles({ target }: { target: Target }) {
  const { t } = useI18n();
  const [edit, setEdit] = useState("");
  const [find, setFind] = useState<{ path: string } | null>(null);
  const link: Act = { label: mark("Share with a link"), icon: Link2, op: "synology_create_share_link", params: path, text: mark("Everybody with the link can open it without an account."), asks: [{ key: "expires_days", label: mark("Ends after (days)"), kind: "number", min: 1, max: 3650, start: () => 7 }, { key: "password", label: mark("Password for the link"), kind: "password" }], after: (r) => <div className="space-y-2"><div className="flex items-center gap-2"><code className="ltr min-w-0 flex-1 rounded bg-muted px-2 py-1.5 text-[13px] break-all">{r.url}</code><CopyButton text={r.url} /></div>{r.expires && <p className="text-sm text-muted-foreground">{t("It ends on {date}.", { date: r.expires })}</p>}</div> };
  return (
    <div className="space-y-4">
      <Browser target={target} root="/" op="synology_list_files" list="entries" folder={isDir} modified="modified_at"
        top={(p) => [
          { label: mark("Find"), icon: Search, run: () => setFind({ path: p }), when: () => p !== "/" },
          { label: mark("New folder"), icon: FolderPlus, op: "synology_create_folder", when: () => p !== "/", asks: [{ key: "_name", label: mark("Name"), need: true }], shape: (v, e) => ({ ...v, path: `${p}/${e._name.trim()}` }) },
          { label: mark("New text file"), icon: FileText, op: "synology_write_file", when: () => p !== "/", asks: [{ key: "_name", label: mark("Name"), need: true }, { key: "content", label: mark("Text"), kind: "area", need: true }], shape: (v, e) => ({ ...v, path: `${p}/${e._name.trim()}` }) },
        ]}
        acts={[
          { label: mark("Open as text"), icon: SquarePen, when: (r) => !isDir(r), run: (r) => setEdit(r.path) },
          { label: mark("Details"), icon: Info, look: { op: "synology_file_info", params: path, facts: [{ at: "path", label: mark("Path"), as: "code" }, { at: "type", label: mark("Kind"), as: "ltr" }, { at: "size", label: mark("Size"), as: "bytes" }, { at: "owner", label: mark("Owner"), as: "ltr" }, { at: "group", label: mark("Group"), as: "ltr" }, { at: "permissions", label: mark("Permissions"), as: "ltr" }, { at: "modified_at", label: mark("Changed"), as: "time" }, { at: "created_at", label: mark("Created"), as: "time" }] } },
          { label: mark("How large it is"), icon: Info, when: isDir, look: { op: "synology_folder_size", params: path, facts: [{ at: "size", label: mark("Size"), as: "bytes" }, { at: "files", label: mark("Files"), as: "number" }, { at: "folders", label: mark("Folders"), as: "number" }] } },
          { label: mark("Rename"), icon: Pencil, when: inShare, op: "synology_rename_file", params: path, asks: [{ key: "name", label: mark("New name"), need: true, start: (r) => r.name }] },
          { label: mark("Copy"), icon: Copy, when: inShare, op: "synology_copy_file", params: path, asks: [to, overwrite] },
          { label: mark("Move"), icon: MoveRight, when: inShare, op: "synology_move_file", params: path, asks: [to, overwrite] },
          { label: mark("Pack into an archive"), icon: Archive, when: inShare, op: "synology_compress", params: (r) => ({ paths: [r.path] }), asks: [{ key: "to", label: mark("Archive"), need: true, ltr: true, start: (r) => `${r.path}.zip` }, overwrite] },
          { label: mark("Unpack"), icon: Archive, when: (r) => /\.(zip|7z|tar|gz|tgz|rar)$/i.test(r.name), op: "synology_extract", params: path, asks: [{ ...to, start: (r) => r.path.slice(0, r.path.lastIndexOf("/")) }, overwrite] },
          { ...link, when: inShare },
          { label: mark("Delete"), icon: Trash2, admin: true, danger: true, when: inShare, op: "synology_delete_file", params: (r) => ({ path: r.path, ...(isDir(r) && { recursive: true }) }), text: mark("Without a recycle bin it is gone for good, and so is everything in a folder.") },
        ]} />
      <OpTable op="synology_list_share_links" target={target.id} list="links" id="link_id" name="path" title={mark("Links that open files without an account")} cols={[{ at: "path", label: mark("File"), as: "code" }, { at: "url", label: mark("Link"), as: "link" }, { at: "expires", label: mark("Ends"), as: "ltr" }, { at: "password", label: mark("Password"), as: "yes" }, { at: "owner", label: mark("Owner"), as: "ltr" }]}
        acts={[{ label: mark("End the link"), icon: Unlink, op: "synology_revoke_share_link", params: (r) => ({ link_id: r.link_id }), text: mark("Nobody can open the file with it any more.") }]} />
      {edit && <TextEditor target={target} path={edit} onClose={() => setEdit("")} />}
      {find && <FindFiles target={target} path={find.path} onClose={() => setFind(null)} />}
    </div>
  );
}
function FindFiles({ target, path, onClose }: { target: Target; path: string; onClose: () => void }) {
  const { t } = useI18n();
  const [text, setText] = useState("");
  const [name, setName] = useState("");
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <DialogContent className="max-w-3xl" title={t("Find files in {path}", { path })}>
        <form className="mb-4 flex gap-2" onSubmit={(e) => (e.preventDefault(), setName(text.trim()))}><SearchInput value={text} onChange={setText} placeholder={t("Part of the name, or a pattern with * and ?")} className="sm:w-full" /><Button type="submit" disabled={!text.trim()}>{t("Find")}</Button></form>
        {name && <OpTable op="synology_search_files" target={target.id} params={{ path, name }} list="files" id="path" cols={[{ at: "name", label: mark("Name"), as: "ltr" }, { at: "path", label: mark("Path"), as: "code" }, { at: "size", label: mark("Size"), as: "bytes" }]} acts={[{ label: mark("Download"), when: (r) => !isDir(r), run: (r) => void downloadFile(target, r.path, r.name, r.size ?? 0) }]} />}
      </DialogContent>
    </Dialog>
  );
}

const user = (r: Any) => ({ user: r.name });
const manage = (action: string) => (r: Any) => ({ user: r.name, action });
const group: Ask = { key: "group", label: mark("Group"), need: true, from: { op: "synology_list_groups", list: "groups", value: "name" } };
export const SynologyUsers = ({ target }: { target: Target }) => {
  const { t } = useI18n();
  return (
    <div className="space-y-4">
      <OpTable op="synology_list_users" target={target.id} list="users" id="name" title={mark("Accounts")} search first={["name", 1]} cols={[{ at: "name", label: mark("Name"), as: "ltr" }, { at: "enabled", label: mark("Enabled"), as: "yes" }, { at: "description", label: mark("Description") }, { at: "email", label: mark("E-mail"), as: "ltr" }, { at: "two_factor", label: mark("2-factor authentication"), as: "yes" }]}
        top={[{ label: mark("New account"), icon: Plus, admin: true, op: "synology_create_user", asks: [{ key: "user", label: mark("Name"), need: true, ltr: true }, { key: "credential", label: mark("Password"), from: { path: "/native/credentials", value: "name" }, none: mark("Made by the hub"), hint: mark("The hub keeps a password that it makes under Settings, Credentials.") }, { key: "description", label: mark("Description") }, { key: "email", label: mark("E-mail"), ltr: true }, { key: "groups", label: mark("Groups besides users"), kind: "list" }], after: (r) => <p className="text-sm">{t("The password is stored as: {name}", { name: r.password_stored_as ?? "–" })}</p> }]}
        acts={[
          { label: mark("Turn on"), icon: Power, admin: true, op: "synology_manage_user", params: manage("enable"), when: (r) => r.enabled === false },
          { label: mark("Turn off"), icon: Power, admin: true, op: "synology_manage_user", params: manage("disable"), when: (r) => r.enabled !== false, text: mark("Nobody can sign in with this account until it is turned on again.") },
          { label: mark("Change details"), icon: Pencil, admin: true, op: "synology_manage_user", params: manage("update"), asks: [{ key: "description", label: mark("Description"), start: (r) => r.description ?? "" }, { key: "email", label: mark("E-mail"), ltr: true, start: (r) => r.email ?? "" }] },
          { label: mark("Put into a group"), icon: UserRound, admin: true, op: "synology_manage_user", params: manage("join_group"), asks: [group] },
          { label: mark("Take out of a group"), icon: UserRound, admin: true, op: "synology_manage_user", params: manage("leave_group"), asks: [group] },
          { label: mark("Delete"), icon: Trash2, admin: true, danger: true, op: "synology_manage_user", params: (r) => ({ ...user(r), action: "delete" }), text: mark("The account is deleted for good.") },
        ]} />
      <OpTable op="synology_list_groups" target={target.id} list="groups" id="name" title={mark("Groups")} cols={[{ at: "name", label: mark("Name"), as: "ltr" }, { at: "description", label: mark("Description") }]} look={{ label: mark("Members"), icon: UserRound, read: true, look: { op: "synology_list_groups", params: (r) => ({ group: r.name }), tables: [{ at: "members", label: mark("Members"), cols: [{ at: "name", label: mark("Name"), as: "ltr" }, { at: "description", label: mark("Description") }] }] } }} />
    </div>
  );
};
export const SynologyPackages = ({ target }: { target: Target }) => (
  <OpTable op="synology_list_packages" target={target.id} list="packages" title={mark("Installed packages")} search first={["name", 1]} cols={[{ at: "name", label: mark("Name"), as: "ltr" }, { at: "state", label: mark("Status"), as: "state" }, { at: "version", label: mark("Version"), as: "ltr" }, { at: "update", label: mark("Update"), as: "ltr" }, { at: "description", label: mark("Description"), wide: true }]}
    acts={[
      { label: mark("Start"), icon: Play, op: "synology_start_package", params: (r) => ({ package: r.id }), when: (r) => r.state !== "running" },
      { label: mark("Stop"), icon: Square, op: "synology_stop_package", params: (r) => ({ package: r.id }), when: (r) => r.state === "running" && r.can_stop !== false, text: mark("What depends on it stops working.") },
      { label: mark("Update"), icon: PackageIcon, admin: true, op: "synology_update_package", params: (r) => ({ package: r.id }), when: (r) => !!r.update, text: mark("The newest version from Synology's Package Center is installed. This runs in the background.") },
    ]} />
);

const box = (r: Any) => ({ container: r.name });
const proj = (r: Any) => ({ project: r.name });
const compose: Ask = { key: "compose", label: mark("Compose file"), kind: "area", need: true, max: 18, placeholder: "services:\n  web:\n    image: nginx:1.29", hint: mark("The hub checks it first. Containers with the rights of the NAS itself are refused unless the device allows them.") };
function Compose({ target, project, onClose }: { target: Target; project: Any; onClose: () => void }) {
  const { t } = useI18n();
  const use = useActs(target.id, () => project.name);
  const q = useOp<Any>("synology_project_status", target.id, { project: project.name, with_file: true });
  const [draft, setDraft] = useState<string | null>(null);
  const masked = (q.data?.compose ?? "").includes("[redacted]");
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <SheetContent className="max-w-4xl" title={<bdi>{project.name}</bdi>} footer={draft !== null && <ActButtons use={use} acts={[{ label: mark("Save and build again"), icon: Save, admin: true, op: "synology_update_compose", params: () => ({ project: project.name, compose: draft }), text: mark("The containers of the project are made again from the new file.") }]} />}>
        <FromServer query={q}>
          {(d) => (
            <div className="space-y-3">
              {masked && <Notice tone="warning">{t("Values that look like secrets are shown as [redacted]. Write them again before you save, or the hub refuses the file.")}</Notice>}
              <Textarea aria-label={t("Compose file")} rows={26} className="ltr font-mono text-[13px]" spellCheck={false} value={draft ?? d.compose ?? ""} onChange={(e) => setDraft(e.target.value)} />
            </div>
          )}
        </FromServer>
        {use.dialogs}
      </SheetContent>
    </Dialog>
  );
}
export function SynologyContainers({ target }: { target: Target }) {
  const [file, setFile] = useState<Any>(null);
  return (
    <div className="space-y-4">
      <OpTable op="synology_list_containers" target={target.id} list="containers" id="name" title={mark("Containers")} search first={["name", 1]}
        cols={[{ at: "name", label: mark("Name"), as: "ltr" }, { at: "state", label: mark("Status"), as: "state" }, { at: "image", label: mark("Image"), as: "code" }, { at: "project", label: mark("Project"), as: "ltr" }, { at: "health", label: mark("Health"), as: "ltr" }, { at: "started_at", label: mark("Started"), as: "time" }]}
        look={{ label: mark("Details"), icon: Info, read: true, look: { op: "synology_container_info", params: box, facts: [{ at: "state", label: mark("Status"), as: "state" }, { at: "image", label: mark("Image"), as: "code" }, { at: "details.restart", label: mark("Restart rule"), as: "ltr" }, { at: "details.network_mode", label: mark("Network"), as: "ltr" }, { at: "details.command", label: mark("Command"), as: "code" }, { at: "details.working_directory", label: mark("Working directory"), as: "code" }, { at: "details.privileged", label: mark("Rights of the NAS itself"), as: "yes" }, { at: "details.ports", label: mark("Ports"), as: "code" }, { at: "details.environment_names", label: mark("Environment (only the names)"), as: "code" }], tables: [{ at: "details.folders", label: mark("Folders"), cols: [{ at: "from", label: mark("On the NAS"), as: "code" }, { at: "to", label: mark("In the container"), as: "code" }, { at: "writable", label: mark("Writable"), as: "yes" }] }, { at: "details.networks", label: mark("Networks"), cols: [{ at: "name", label: mark("Name"), as: "ltr" }, { at: "ip", label: mark("IP address"), as: "code" }] }] } }}
        acts={[
          { label: mark("Logs"), icon: FileText, look: { op: "synology_container_logs", params: (r) => ({ ...box(r), limit: 500 }), lines: { at: "lines", text: "text", time: "time" } } },
          { label: mark("Start"), icon: Play, op: "synology_start_container", params: box, when: (r) => !r.running },
          { label: mark("Restart"), icon: RotateCcw, op: "synology_restart_container", params: box, when: (r) => r.running, text: mark("The container stops and starts again.") },
          { label: mark("Stop"), icon: Square, op: "synology_stop_container", params: box, when: (r) => r.running, text: mark("What the container does stops.") },
        ]} />
      <OpTable op="synology_container_stats" target={target.id} list="containers" id="name" title={mark("Use of processor and memory")} first={["memory", -1]} cols={[{ at: "name", label: mark("Name"), as: "ltr" }, { at: "cpu_percent", label: mark("Processor"), as: "percent" }, { at: "memory_percent", label: mark("Memory (%)"), as: "percent" }, { at: "memory", label: mark("Memory"), as: "bytes" }]} />
      {has(target, "projects") && (
        <OpTable op="synology_list_projects" target={target.id} list="projects" title={mark("Compose projects")} first={["name", 1]} cols={[{ at: "name", label: mark("Name"), as: "ltr" }, { at: "state", label: mark("Status"), as: "state" }, { at: "containers", label: mark("Containers"), as: "number" }, { at: "path", label: mark("Folder"), as: "code" }, { at: "changed_at", label: mark("Changed"), as: "time" }]}
          top={[{ label: mark("New project"), icon: Plus, admin: true, op: "synology_deploy_compose", asks: [{ key: "name", label: mark("Name"), need: true, ltr: true }, { key: "path", label: mark("Folder"), need: true, ltr: true, placeholder: "/docker/app", hint: mark("It is made when it does not exist.") }, compose] }]}
          acts={[
            { label: mark("Compose file"), icon: SquarePen, run: setFile, admin: true },
            { label: mark("Start"), icon: Play, op: "synology_start_project", params: proj },
            { label: mark("Restart"), icon: RotateCcw, op: "synology_restart_project", params: proj, text: mark("Its containers stop and start again.") },
            { label: mark("Stop"), icon: Square, op: "synology_stop_project", params: proj, text: mark("Its containers stop.") },
          ]} />
      )}
      <OpTable op="synology_list_images" target={target.id} list="images" name="repository" title={mark("Images")} search cols={[{ at: "repository", label: mark("Name"), as: "ltr" }, { at: "tags", label: mark("Tags"), as: "ltr" }, { at: "size", label: mark("Size"), as: "bytes" }, { at: "created_at", label: mark("Created"), as: "time" }, { at: "newer_available", label: mark("Newer version"), as: "yes" }]}
        top={[{ label: mark("Download an image"), icon: Plus, admin: true, op: "synology_pull_image", asks: [{ key: "image", label: mark("Image with its tag"), need: true, ltr: true, placeholder: "nginx:1.29" }] }]} />
      <OpTable op="synology_list_networks" target={target.id} list="networks" id="name" title={mark("Networks of the containers")} cols={[{ at: "name", label: mark("Name"), as: "ltr" }, { at: "driver", label: mark("Kind"), as: "ltr" }, { at: "subnet", label: mark("Address range"), as: "code" }, { at: "gateway", label: mark("Gateway"), as: "code" }, { at: "containers", label: mark("Containers"), as: "ltr" }]} />
      {file && <Compose target={target} project={file} onClose={() => setFile(null)} />}
    </div>
  );
}
const job = (r: Any) => ({ task: String(r.id) });
export const SynologyBackup = ({ target }: { target: Target }) => (
  <div className="space-y-4">
    <OpTable op="synology_list_backup_tasks" target={target.id} list="tasks" title={mark("Hyper Backup tasks")} empty={mark("There are no backup tasks on this NAS.")} cols={[{ at: "name", label: mark("Name") }, { at: "state", label: mark("Status"), as: "state" }, { at: "last_result", label: mark("Last result"), as: "state" }, { at: "last_time", label: mark("Last run"), as: "ltr" }, { at: "next_time", label: mark("Next run"), as: "ltr" }, { at: "target_type", label: mark("Target"), as: "ltr" }, { at: "progress", label: mark("Progress") }]}
      acts={[
        { label: mark("Back up now"), icon: Play, op: "synology_start_backup", params: job },
        { label: mark("Versions"), icon: Info, read: true, look: { op: "synology_backup_history", params: job, more: (d) => <Smart values={d.versions} /> } },
        { label: mark("Target"), icon: Info, read: true, look: { op: "synology_backup_destination", params: job, more: (d) => <Smart values={Object.entries(d.destination ?? {}).filter(([, v]) => v !== null && typeof v !== "object").map(([setting, value]) => ({ setting, value }))} /> } },
      ]} />
    {has(target, "snapshots") && <OpTable op="synology_snapshot_status" target={target.id} list="folders" id="share" name="share" title={mark("Snapshots of shared folders")} cols={[{ at: "share", label: mark("Shared folder"), as: "ltr" }, { at: "snapshots", label: mark("Snapshots"), as: "number" }, { at: "newest", label: mark("Newest") }, { at: "error", label: mark("Error") }]} />}
  </div>
);

const proxy = (add: boolean): Ask[] => [
  { key: "description", label: mark("Name of the rule"), need: add, start: (r) => r.description ?? "" },
  { key: "source_protocol", label: mark("People come with"), kind: "pick", need: true, options: [["https", "https"], ["http", "http"]], start: (r) => r.source?.protocol ?? "https" },
  { key: "source_host", label: mark("Host name that people use"), ltr: true, need: add, placeholder: "app.example.com", start: (r) => r.source?.host ?? "" },
  { key: "source_port", label: mark("Port that people use"), kind: "number", min: 1, max: 65535, start: (r) => r.source?.port ?? 443 },
  { key: "target_protocol", label: mark("The service answers with"), kind: "pick", need: true, options: [["http", "http"], ["https", "https"]], start: (r) => r.target?.protocol ?? "http" },
  { key: "target_host", label: mark("Host that answers"), ltr: true, need: add, hint: mark("localhost is the NAS."), start: (r) => r.target?.host ?? "localhost" },
  { key: "target_port", label: mark("Port that answers"), kind: "number", min: 1, max: 65535, need: add, start: (r) => r.target?.port ?? "" },
  { key: "hsts", label: mark("Browsers should only use https (HSTS)"), kind: "switch", start: (r) => r.hsts ?? false },
  { key: "websocket", label: mark("Pass WebSocket connections on"), kind: "switch", start: (r) => r.websocket ?? false },
];
export const SynologyNetwork = ({ target }: { target: Target }) => (
  <div className="space-y-4">
    {has(target, "network") && <>
      <OpTable op="synology_network_interfaces" target={target.id} list="interfaces" id="ifname" name="ifname" title={mark("Network interfaces")} cols={[{ at: "ifname", label: mark("Name"), as: "ltr" }, { at: "status", label: mark("Status"), as: "state" }, { at: "ip", label: mark("IP address"), as: "code" }, { at: "mask", label: mark("Mask"), as: "code" }, { at: "speed", label: "Mbit/s" }, { at: "use_dhcp", label: "DHCP", as: "yes" }]} />
      <OpFacts op="synology_network_settings" target={target.id} title={mark("Network settings")} cols={[{ at: "server_name", label: mark("Host name"), as: "ltr" }, { at: "gateway", label: mark("Gateway"), as: "ltr" }, { at: "v6gateway", label: mark("IPv6 gateway"), as: "ltr" }, { at: "dns_primary", label: mark("Name server"), as: "ltr" }, { at: "dns_secondary", label: mark("Second name server"), as: "ltr" }]} />
    </>}
    {has(target, "reverse_proxy") && <OpTable op="synology_list_reverse_proxies" target={target.id} list="rules" name="description" title={mark("Reverse proxy")} search cols={[{ at: "description", label: mark("Name") }, { at: "source.protocol", label: mark("With"), as: "ltr" }, { at: "source.host", label: mark("People open"), as: "code" }, { at: "source.port", label: mark("Port") }, { at: "target.host", label: mark("Goes to"), as: "code" }, { at: "target.port", label: mark("Its port") }, { at: "websocket", label: "WebSocket", as: "yes" }, { at: "hsts", label: "HSTS", as: "yes" }]}
      top={[{ label: mark("New rule"), icon: Plus, admin: true, op: "synology_create_reverse_proxy", asks: proxy(true) }]}
      acts={[{ label: mark("Change"), icon: Pencil, admin: true, op: "synology_update_reverse_proxy", params: (r) => ({ rule: r.id }), asks: proxy(false) }, { label: mark("Remove"), icon: Trash2, admin: true, danger: true, op: "synology_delete_reverse_proxy", params: (r) => ({ rule: r.id }), text: mark("The address stops working.") }]} />}
    {has(target, "certificates") && <>
      <OpTable op="synology_list_certificates" target={target.id} list="certificates" title={mark("Certificates")} first={["days_left", 1]} cols={[{ at: "name", label: mark("Name"), as: "ltr" }, { at: "description", label: mark("Description") }, { at: "days_left", label: mark("Days left") }, { at: "ends_at", label: mark("Ends"), as: "time" }, { at: "issuer", label: mark("Issuer"), as: "ltr" }, { at: "default", label: mark("Default"), as: "yes" }, { at: "renews_itself", label: mark("Renews itself"), as: "yes" }]} />
      <OpTable op="synology_certificate_assignments" target={target.id} list="services" name="service" id="service" title={mark("Which service uses which certificate")} cols={[{ at: "service", label: mark("Service"), as: "ltr" }, { at: "certificate", label: mark("Certificate"), as: "ltr" }]} />
    </>}
  </div>
);

const MediaOff = ({ target }: { target: Target }) => {
  const { t } = useI18n();
  return target.config.media ? null : <Notice>{t("Pictures from cameras and photos are off for this device. An administrator can turn them on under Edit.")}</Notice>;
};
export const SynologyCameras = ({ target }: { target: Target }) => {
  const rec: Col[] = [{ at: "camera", label: mark("Camera") }, { at: "from", label: mark("From"), as: "time" }, { at: "until", label: mark("Until"), as: "time" }, { at: "size_mb", label: mark("Size"), as: "mb" }, { at: "motion", label: mark("Started by motion"), as: "yes" }, { at: "locked", label: mark("Locked"), as: "yes" }];
  return (
    <div className="space-y-4">
      <MediaOff target={target} />
      <OpTable op="synology_list_cameras" target={target.id} list="cameras" title={mark("Cameras")} first={["name", 1]} cols={[{ at: "name", label: mark("Name") }, { at: "state", label: mark("Status"), as: "state" }, { at: "recording", label: mark("Recording"), as: "yes" }, { at: "vendor", label: mark("Manufacturer"), as: "ltr" }, { at: "model", label: mark("Model"), as: "ltr" }]}
        acts={target.config.media ? [{ label: mark("What it sees now"), icon: Camera, look: { op: "synology_camera_snapshot", params: (r) => ({ camera: String(r.id) }) } }] : []} />
      <OpTable op="synology_list_recordings" target={target.id} list="recordings" id="recording_id" name="camera" title={mark("Recordings")} cols={rec} />
      <OpTable op="synology_camera_events" target={target.id} list="events" id="_" name="text" title={mark("Events")} search cols={[{ at: "text", label: mark("Event"), wide: true }, { at: "time", label: mark("Time"), as: "time" }, { at: "who", label: mark("Who"), as: "ltr" }]} />
      <OpFacts op="synology_surveillance_storage" target={target.id} title="Surveillance Station" cols={[{ at: "cameras", label: mark("Cameras"), as: "number" }, { at: "licenses", label: mark("Licenses"), as: "number" }, { at: "camera_limit", label: mark("Most cameras possible"), as: "number" }]} />
    </div>
  );
};
export function SynologyDrive({ target }: { target: Target }) {
  const { t } = useI18n();
  const [text, setText] = useState("");
  const [find, setFind] = useState("");
  const own = (r: Any) => ({ path: r.id ? `id:${r.id}` : r.path });
  const acts: Act[] = [
    { label: mark("Older versions"), icon: RotateCcw, when: (r) => r.type !== "folder", look: { op: "synology_drive_versions", params: own, more: (d) => <Smart values={d.versions} /> } },
    { label: mark("How it is shared"), icon: Link2, look: { op: "synology_drive_share_links", params: own, facts: [{ at: "link", label: mark("Link"), as: "link" }], tables: [{ at: "shared_with", label: mark("Shared with"), cols: [{ at: "name", label: mark("Name") }, { at: "role", label: mark("May"), as: "ltr" }] }] } },
  ];
  return (
    <div className="space-y-4">
      <form className="flex max-w-xl gap-2" onSubmit={(e) => (e.preventDefault(), setFind(text.trim()))}><SearchInput value={text} onChange={setText} placeholder={t("Search in Synology Drive")} className="sm:w-full" /><Button type="submit" variant="outline">{t("Find")}</Button></form>
      {find ? <OpTable op="synology_drive_search" target={target.id} params={{ text: find }} list="files" title={mark("Found")} cols={[{ at: "name", label: mark("Name") }, { at: "path", label: mark("Path"), as: "code" }, { at: "size", label: mark("Size"), as: "bytes" }, { at: "modified_at", label: mark("Changed"), as: "time" }]} acts={acts} />
        : <><Browser target={target} root="/mydrive" op="synology_drive_list_files" list="files" folder={isDir} modified="modified_at" noUpload noDownload acts={acts} /><Browser target={target} root="/team-folders" op="synology_drive_list_files" list="files" folder={isDir} modified="modified_at" noUpload noDownload acts={acts} /></>}
      <OpTable op="synology_drive_share_links" target={target.id} list="files" title={mark("Shared by this account")} cols={[{ at: "name", label: mark("Name") }, { at: "path", label: mark("Path"), as: "code" }]} />
    </div>
  );
}
export function SynologyPhotos({ target }: { target: Target }) {
  const { t } = useI18n();
  const [space, setSpace] = useState("personal");
  const [album, setAlbum] = useState<Any>(null);
  const [text, setText] = useState("");
  const [find, setFind] = useState("");
  const [show, setShow] = useState<Any>(null);
  const q = useOp<Any>(find ? "synology_photos_search" : "synology_photos_list", target.id, { space, limit: 60, ...(find ? { text: find } : album && { album_id: album.album_id }) });
  return (
    <div className="space-y-4">
      <MediaOff target={target} />
      <div className="flex flex-wrap gap-2">
        {([["personal", t("Personal space")], ["shared", t("Shared space")]] as const).map(([k, l]) => <Button key={k} size="sm" variant={space === k ? "secondary" : "ghost"} aria-pressed={space === k} onClick={() => (setSpace(k), setAlbum(null))}>{l}</Button>)}
        <form className="ms-auto flex gap-2" onSubmit={(e) => (e.preventDefault(), setFind(text.trim()))}><SearchInput value={text} onChange={setText} placeholder={t("Search photos")} /><Button type="submit" variant="outline">{t("Find")}</Button></form>
      </div>
      <Card>
        <CardHeader title={find ? t("Found") : album ? album.name : t("Newest photos")} className="pb-3">{album && <Button size="sm" variant="outline" onClick={() => setAlbum(null)}>{t("All photos")}</Button>}</CardHeader>
        <FromServer query={q}>
          {(d) => d.photos?.length ? (
            <ul className="grid grid-cols-2 gap-3 px-4 pb-4 sm:grid-cols-4 lg:grid-cols-6">
              {d.photos.map((p: Any) => <li key={p.photo_id}><button type="button" className="block w-full overflow-hidden rounded-lg border text-start text-xs outline-none hover:border-ring focus-visible:ring-2 focus-visible:ring-ring" onClick={() => setShow(p)}>{target.config.media ? <Thumb target={target} photo={p} space={space} /> : <span className="grid aspect-square place-items-center bg-muted"><ImageIcon className="size-6 text-muted-foreground" /></span>}<span className="block truncate px-2 pt-1.5"><bdi>{p.name}</bdi></span><span className="block px-2 pb-1.5 text-muted-foreground"><Time at={p.taken_at} /></span></button></li>)}
            </ul>
          ) : <p className="px-4 pb-4 text-sm text-muted-foreground">{t("Nothing to show")}</p>}
        </FromServer>
      </Card>
      {space === "personal" && <OpTable op="synology_photos_albums" target={target.id} list="albums" id="album_id" title={mark("Albums")} cols={[{ at: "name", label: mark("Name") }, { at: "photos", label: mark("Photos"), as: "number" }, { at: "shared", label: mark("Shared"), as: "yes" }]} look={{ label: mark("Open"), run: (r) => (setAlbum(r), setFind("")) }} />}
      {show && <Dialog open onOpenChange={(o) => !o && setShow(null)}><DialogContent className="max-w-3xl" title={<bdi>{show.name}</bdi>}><div className="space-y-4">{target.config.media && <Thumb target={target} photo={show} space={space} size="xl" />}<LookView target={target.id} row={show} look={{ op: "synology_photos_metadata", params: () => ({ photo_id: show.photo_id, space }), facts: [{ at: "name", label: mark("Name"), as: "ltr" }, { at: "taken_at", label: mark("Taken"), as: "time" }, { at: "size", label: mark("Size"), as: "bytes" }, { at: "camera", label: mark("Camera"), as: "ltr" }, { at: "place", label: mark("Place") }, { at: "description", label: mark("Description") }, { at: "tags", label: mark("Tags") }] }} /></div></DialogContent></Dialog>}
    </div>
  );
}
function Thumb({ target, photo, space, size = "sm" }: { target: Target; photo: Any; space: string; size?: "sm" | "xl" }) {
  const q = useOp<Any>("synology_photos_thumbnail", target.id, { photo_id: photo.photo_id, space, size });
  const i = q.data?._image;
  return i ? <img alt={photo.name} className={size === "sm" ? "aspect-square w-full object-cover" : "max-h-[60vh] w-full rounded-lg object-contain"} src={`data:${i.mime};base64,${i.data}`} /> : <span className="grid aspect-square place-items-center bg-muted"><ImageIcon className="size-6 text-muted-foreground" /></span>;
}
const dl = (r: Any) => ({ download_id: r.download_id });
export const SynologyDownloads = ({ target }: { target: Target }) => (
  <OpTable op="synology_download_list" target={target.id} list="downloads" id="download_id" title="Download Station" every={10_000} search cols={[{ at: "name", label: mark("Name") }, { at: "state", label: mark("Status"), as: "state" }, { at: "percent", label: mark("Progress"), as: "percent" }, { at: "size", label: mark("Size"), as: "bytes" }, { at: "bytes_per_second", label: mark("Speed"), as: "speed" }, { at: "folder", label: mark("Folder"), as: "code" }]}
    top={[{ label: mark("New download"), icon: Plus, op: "synology_download_add", asks: [{ key: "url", label: mark("Address or magnet link"), need: true, ltr: true }, { key: "to", label: mark("Target folder"), ltr: true, hint: mark("Empty means the default one of Download Station.") }] }]}
    acts={[{ label: mark("Pause"), icon: Pause, op: "synology_download_pause", params: dl, when: (r) => r.state !== "paused" && r.state !== "finished" }, { label: mark("Go on"), icon: Play, op: "synology_download_resume", params: dl, when: (r) => r.state === "paused" }, { label: mark("Remove from the list"), icon: Trash2, op: "synology_download_remove", params: dl, text: mark("Finished files stay.") }]} />
);
export const SynologyLogs = ({ target }: { target: Target }) => (
  <div className="space-y-4">
    <OpTable op="synology_connected_users" target={target.id} list="connections" id="_" name="user" title={mark("Who is connected")} cols={[{ at: "user", label: mark("User"), as: "ltr" }, { at: "from", label: mark("From"), as: "code" }, { at: "type", label: mark("Kind"), as: "ltr" }, { at: "since", label: mark("Since"), as: "ltr" }]} />
    <OpTable op="synology_notifications" target={target.id} list="notifications" id="_" name="title" title={mark("Notifications")} cols={[{ at: "title", label: mark("Text"), wide: true }, { at: "msg", label: mark("Details"), wide: true }, { at: "time", label: mark("Time"), as: "time" }, { at: "level", label: mark("Level"), as: "state" }]} />
    <OpTable op="synology_system_logs" target={target.id} list="entries" id="_" name="text" title={mark("System log")} search cols={[{ at: "text", label: mark("Text"), wide: true }, { at: "time", label: mark("Time"), as: "ltr" }, { at: "level", label: mark("Level"), as: "state" }, { at: "who", label: mark("Who"), as: "ltr" }]} />
  </div>
);
const names: Record<string, string> = { system: mark("System"), storage: mark("Storage"), files: "File Station", docker: mark("Containers"), projects: mark("Compose projects"), backup: "Hyper Backup", snapshots: mark("Snapshots"), certificates: mark("Certificates"), network: mark("Network"), reverse_proxy: mark("Reverse proxy"), packages: mark("Packages"), users: mark("Users and groups"), surveillance: "Surveillance Station", drive: "Synology Drive", photos: "Synology Photos", downloads: "Download Station", virtual_machines: "Virtual Machine Manager", web_station: "Web Station", vpn: "VPN Server", log_center: "Log Center", active_insight: "Active Insight", cloud_sync: "Cloud Sync", office: "Synology Office", note_station: "Note Station", ai: mark("Synology AI services") };
const apps: [string, string][] = [["cloud_sync", "cloud_sync"], ["vpn", "vpn"], ["web_station", "web_station"], ["log_center", "log_center"], ["active_insight", "active_insight"], ["note_station", "note_station"], ["virtual_machines", "virtual_machines"]];
/** What the device said it can do, and the button that asks again. */
export function Capabilities({ target }: { target: Target }) {
  const { t } = useI18n();
  const use = useActs(target.id);
  const f: Record<string, boolean> = target.facts?.features ?? {};
  const list = (on: boolean) => Object.keys(f).filter((k) => f[k] === on);
  return (
    <div className="space-y-4">
      <Card>
        <CardHeader title={t("What this NAS can do")} hint={t("The hub asks the device for its list of functions, and shows only pages that it has.")} className="pb-4">
          <ActButtons use={use} acts={[{ label: mark("Refresh capabilities"), icon: RotateCcw, op: "synology_discover_capabilities", done: mark("The list is new") }]} />
        </CardHeader>
        <div className="space-y-4 px-4 pb-4 text-sm">
          {target.facts?.apis && <p>{t("{n} functions in all, asked", { n: target.facts.apis })} <Time at={target.facts.apis_at} /></p>}
          <div className="flex flex-wrap gap-2">{list(true).map((k) => <Badge key={k} tone="good">{names[k] ? t(names[k]) : k}</Badge>)}</div>
          {list(false).length > 0 && <div className="space-y-2"><p className="text-[13px] text-muted-foreground">{t("Not on this device")}</p><div className="flex flex-wrap gap-2">{list(false).map((k) => <Badge key={k}>{names[k] ? t(names[k]) : k}</Badge>)}</div></div>}
          <p className="text-[13px] text-muted-foreground">{target.config.experimental ? t("Functions without a public guide from Synology are on. They work with the versions that were known when this was built, and can stop after an update of DSM.") : t("Functions without a public guide from Synology are off for this device. An administrator can turn them on under Edit.")}</p>
        </div>
      </Card>
      {target.config.experimental && apps.filter(([, k]) => f[k]).length > 0 && (
        <Card>
          <CardHeader title={t("Other apps on it")} hint={t("The hub can only read their state.")} className="pb-3" />
          <div className="flex flex-wrap gap-2 px-4 pb-4"><ActButtons use={use} acts={apps.filter(([, k]) => f[k]).map(([app, k]) => ({ label: names[k]!, read: true, look: { op: "synology_app_status", params: () => ({ app }), title: () => names[k]!, more: (d: Any) => <pre className="ltr overflow-auto rounded-lg border bg-muted/60 p-3 font-mono text-[12.5px]">{JSON.stringify(d.answer, null, 2)}</pre> } }))} /></div>
        </Card>
      )}
      {use.dialogs}
    </div>
  );
}
export const nasPower: Act[] = [
  { label: mark("Restart the NAS"), icon: RotateCcw, admin: true, danger: true, op: "synology_reboot", text: mark("Everything that runs on it stops for some minutes.") },
  { label: mark("Turn the NAS off"), icon: Power, admin: true, danger: true, op: "synology_shutdown", text: mark("Somebody has to press its button to start it again.") },
];
