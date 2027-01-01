import { ArrowLeftRight, Camera, CircleStop, Copy, Cpu, Disc3, Download, FolderInput, HardDrive, Info, MemoryStick, Monitor, Network, Pause, Pencil, Play, Plus, Power, RotateCcw, Save, Trash2, Undo2, Unplug, Wrench } from "lucide-react";
import { useState } from "react";
import { useNavigate } from "react-router";
import { Notice } from "@/components/common";
import { Card, CardHeader } from "@/components/ui/card";
import { mark, useI18n } from "@/lib/i18n";
import { type Target, useCatalog, useOp } from "@/lib/native";
import { downloadFile } from "@/lib/transfers";
import { Button } from "@/components/ui/button";
import { Dialog, SheetContent } from "@/components/ui/dialog";
import { Browser } from "./browser";
import { installAsks, installSent } from "./install";
import { type Act, ActButtons, type Ask, AskField as AskOne, type Col, LookView, OpFacts, OpTable, Parts, Shown, useActs } from "./ops";
import { FromServer, Meter, used } from "./shared";

type Any = any;
const vm = (r: Any) => ({ vm: r.id });
const store = { op: "esxi_list_datastores", list: "datastores", value: "name", label: (x: Any) => `${x.name} (${x.free_gb} GB)` };
const nets = { op: "esxi_list_networks", list: "networks", value: "name" };
const machines = { op: "esxi_list_vms", list: "machines", value: "name", params: { limit: 1000 } };
const disksOf = (r: Any) => ({ op: "esxi_vm_info", list: "disks", value: "label", params: vm(r) });
const nicsOf = (r: Any) => ({ op: "esxi_vm_info", list: "network_cards", value: "label", params: vm(r) });
const provisioning: Ask = { key: "provisioning", label: mark("Kind of disk"), kind: "pick", none: mark("Thin: grows with use"), options: [["thick", mark("Thick: takes its space at once")], ["thick_eager", mark("Thick and written with zeros")]] };
const datastore: Ask = { key: "datastore", label: mark("Datastore"), from: store, none: mark("The one with the most free space") };
const iso: Ask = { key: "path", label: mark("Installation image"), need: true, from: { op: "esxi_list_isos", list: "images", value: "path", params: { limit: 1000 } } };
const snapshot: Ask[] = [
  { key: "name", label: mark("Name"), need: true },
  { key: "notes", label: mark("Notes") },
  { key: "memory", label: mark("Keep the memory too"), hint: mark("A running machine then goes on from exactly this moment."), kind: "switch" },
  { key: "quiesce", label: mark("Bring files to rest first"), hint: mark("Needs VMware Tools in the machine."), kind: "switch" },
];

const vmFacts: Col[] = [
  { at: "state", label: mark("Status"), as: "state" },
  { at: "guest", label: mark("System") },
  { at: "ip", label: mark("IP address"), as: "ltr" },
  { at: "hostname", label: mark("Host name"), as: "ltr" },
  { at: "cpus", label: mark("Processors"), as: "number" },
  { at: "cores_per_socket", label: mark("Cores of each socket"), as: "number" },
  { at: "memory_mb", label: mark("Memory"), as: "mb" },
  { at: "storage_gb", label: mark("Space on datastores"), as: "gb" },
  { at: "firmware", label: mark("Firmware"), as: "ltr" },
  { at: "hardware_version", label: mark("Hardware version"), as: "ltr" },
  { at: "tools", label: mark("VMware Tools run"), as: "yes" },
  { at: "uptime_secs", label: mark("Running for"), as: "seconds" },
  { at: "disks_need_merging", label: mark("Disks need merging"), as: "yes" },
  { at: "file", label: mark("File"), as: "code" },
  { at: "notes", label: mark("Notes") },
];
const power: Act[] = [
  { label: mark("Start"), icon: Play, op: "esxi_start_vm", params: vm, when: (r) => r.state === "off" },
  { label: mark("Resume"), icon: Play, op: "esxi_resume_vm", params: vm, when: (r) => r.state === "suspended" },
  { label: mark("Shut down"), icon: Power, op: "esxi_stop_vm", params: vm, when: (r) => r.state === "on", text: mark("The system inside is asked to shut down. This needs VMware Tools."), asks: [{ key: "force", label: mark("Cut the power at once"), hint: mark("What was not saved is lost."), kind: "switch" }] },
  { label: mark("Restart"), icon: RotateCcw, op: "esxi_restart_vm", params: vm, when: (r) => r.state === "on", text: mark("The system inside is asked to restart. This needs VMware Tools."), asks: [{ key: "force", label: mark("Press the reset button"), hint: mark("What was not saved is lost."), kind: "switch" }] },
  { label: mark("Suspend"), icon: Pause, op: "esxi_suspend_vm", params: vm, when: (r) => r.state === "on", text: mark("The machine stops as it is and can go on later.") },
];
const care: Act[] = [
  { label: mark("Take a snapshot"), icon: Camera, op: "esxi_create_snapshot", params: vm, text: mark("A snapshot grows with every change and is not a backup."), asks: snapshot },
  { label: mark("Back up to a NAS"), icon: Save, op: "esxi_backup_vm", params: vm, admin: true, text: mark("The whole machine is copied to a folder on a Synology NAS. A running one is copied from a snapshot that is removed afterwards."), asks: [
    { key: "nas", label: "Synology NAS", need: true, from: { path: "/native/targets?manager=synology", value: "id", label: (x) => x.name } },
    { key: "folder", label: mark("Folder on the NAS"), need: true, placeholder: "/backup/machines", ltr: true },
  ] },
  { label: mark("Copy the machine"), icon: Copy, op: "esxi_clone_vm", params: vm, admin: true, when: (r) => r.state === "off", asks: [{ key: "new_name", label: mark("Name of the copy"), need: true, start: (r) => `${r.name}-copy` }, datastore, provisioning] },
];
const change: Act[] = [
  { label: mark("Rename or change notes"), icon: Pencil, op: "esxi_update_vm", params: vm, admin: true, asks: [{ key: "new_name", label: mark("Name"), start: (r) => r.name }, { key: "notes", label: mark("Notes"), start: (r) => r.notes ?? "" }] },
  { label: mark("Change processors"), icon: Cpu, op: "esxi_set_cpu", params: vm, admin: true, text: mark("Usually the machine has to be off."), asks: [{ key: "cpus", label: mark("Processors"), kind: "number", min: 1, max: 128, need: true, start: (r) => r.cpus }, { key: "cores_per_socket", label: mark("Cores of each socket"), kind: "number", min: 1, max: 64 }] },
  { label: mark("Change memory"), icon: MemoryStick, op: "esxi_set_ram", params: vm, admin: true, text: mark("Usually the machine has to be off."), asks: [{ key: "memory_mb", label: mark("Memory (MB)"), kind: "number", min: 128, need: true, start: (r) => r.memory_mb }] },
  { label: mark("Start with the host"), icon: Power, op: "esxi_set_autostart", params: vm, admin: true, asks: [{ key: "enabled", label: mark("Start this machine when the host starts"), kind: "switch", start: () => true }, { key: "delay_secs", label: mark("Wait after the machine before (seconds)"), kind: "number", min: 0, max: 3600 }] },
];
const disc: Act[] = [
  { label: mark("Insert an image"), icon: Disc3, op: "esxi_mount_iso", params: vm, asks: [iso] },
  { label: mark("Take the image out"), icon: Disc3, op: "esxi_unmount_iso", params: vm },
];
const gone: Act[] = [
  { label: mark("Take out of the list"), icon: Unplug, op: "esxi_unregister_vm", params: vm, admin: true, when: (r) => r.state === "off", text: mark("The machine disappears from the host. Its files stay on the datastore.") },
  { label: mark("Delete"), icon: Trash2, op: "esxi_delete_vm", params: vm, admin: true, danger: true, when: (r) => r.state === "off", text: mark("The machine, all its disks and its snapshots are deleted for good.") },
];
const hardware = (r: Any): Act[] => [
  { label: mark("Add a disk"), icon: HardDrive, op: "esxi_add_disk", params: vm, admin: true, asks: [{ key: "disk_gb", label: mark("Size (GB)"), kind: "number", min: 1, need: true }, provisioning] },
  { label: mark("Make a disk larger"), icon: HardDrive, op: "esxi_resize_disk", params: vm, admin: true, text: mark("A disk never gets smaller, and the system inside has to use the new space itself. Not possible with snapshots."), asks: [{ key: "disk", label: mark("Disk"), need: true, from: disksOf(r) }, { key: "disk_gb", label: mark("New size (GB)"), kind: "number", min: 1, need: true }] },
  { label: mark("Attach a disk file"), icon: HardDrive, op: "esxi_attach_disk", params: vm, admin: true, asks: [{ key: "path", label: mark("Disk file"), need: true, placeholder: "[datastore1] folder/disk.vmdk", ltr: true }] },
  { label: mark("Detach a disk"), icon: Unplug, op: "esxi_detach_disk", params: vm, admin: true, text: mark("Its file stays on the datastore."), asks: [{ key: "disk", label: mark("Disk"), need: true, from: disksOf(r) }] },
  { label: mark("Network cards"), icon: Network, op: "esxi_manage_nic", params: vm, admin: true, asks: [
    { key: "action", label: mark("What to do"), kind: "pick", need: true, options: [["add", mark("Add a card")], ["move", mark("Move a card to another network")], ["connect", mark("Connect a card")], ["disconnect", mark("Disconnect a card")], ["remove", mark("Remove a card")]] },
    { key: "nic", label: mark("Network card"), need: true, from: nicsOf(r), when: (v) => !!v.action && v.action !== "add" },
    { key: "network", label: mark("Network"), need: true, from: nets, when: (v) => v.action === "add" || v.action === "move" },
  ] },
];

/** Opens the screen of a machine, on a page of its own. */
function useScreen(target: Target): Act {
  const go = useNavigate();
  return { label: mark("Screen"), icon: Monitor, admin: true, when: (r) => r.state === "on", run: (r) => void go(`/esxi/${target.id}/screen/${encodeURIComponent(r.id)}`) };
}

/** One machine, with everything about it. */
function Machine({ target, row, onClose }: { target: Target; row: Any; onClose: () => void }) {
  const { t } = useI18n();
  const q = useOp("esxi_vm_info", target.id, vm(row));
  const every = (useCatalog().data?.refresh_secs ?? 15) * 1000;
  const now = { ...row, ...q.data };
  const use = useActs(target.id);
  const screen = useScreen(target);
  return (
    <Dialog open onOpenChange={(o) => !o && onClose()}>
      <SheetContent className="max-w-4xl" title={<span dir="auto">{row.name}</span>}>
        <div className="space-y-4">
          <div className="flex flex-wrap gap-2">
            <ActButtons use={use} row={now} acts={[screen, ...power, ...care]} />
          </div>
          <Parts
            parts={[
              [mark("Details"), <LookView key="d" target={target.id} row={row} look={{ op: "esxi_vm_info", params: vm, facts: vmFacts, tables: [
                { at: "disks", label: mark("Disks"), cols: [{ at: "label", label: mark("Name") }, { at: "size_gb", label: mark("Size"), as: "gb" }, { at: "thin", label: mark("Thin"), as: "yes" }, { at: "file", label: mark("File"), as: "code", wide: true }] },
                { at: "network_cards", label: mark("Network cards"), cols: [{ at: "label", label: mark("Name") }, { at: "network", label: mark("Network") }, { at: "connected", label: mark("Connected"), as: "yes" }, { at: "mac", label: mark("MAC address"), as: "code" }, { at: "kind", label: mark("Kind"), as: "ltr" }] },
                { at: "cd_drives", label: mark("CD drives"), cols: [{ at: "label", label: mark("Name") }, { at: "image", label: mark("Image"), as: "code" }, { at: "connected", label: mark("Connected"), as: "yes" }] },
              ] }} />],
              [mark("Load"), <Load key="l" target={target} row={row} every={every} />],
              [mark("Inside the system"), <LookView key="g" target={target.id} row={row} look={{ op: "esxi_vm_guest_info", params: vm, facts: [{ at: "system", label: mark("System") }, { at: "hostname", label: mark("Host name"), as: "ltr" }, { at: "ip", label: mark("IP address"), as: "ltr" }, { at: "tools", label: mark("VMware Tools run"), as: "yes" }, { at: "note", label: mark("Note") }], tables: [
                { at: "disks", label: mark("Disks"), cols: [{ at: "path", label: mark("Name"), as: "ltr" }, { at: "size_gb", label: mark("Size"), as: "gb" }, { at: "free_gb", label: mark("Free"), as: "gb" }] },
                { at: "networks", label: mark("Network cards"), cols: [{ at: "network", label: mark("Network") }, { at: "addresses", label: mark("Addresses"), as: "ltr" }, { at: "mac", label: mark("MAC address"), as: "code" }] },
              ] }} />],
              [mark("Change"), <div key="c" className="space-y-3"><div className="flex flex-wrap gap-2"><ActButtons use={use} row={now} acts={[...change, ...hardware(row), ...disc].map((a) => ({ ...a }))} /></div><div className="flex flex-wrap gap-2 border-t pt-3"><ActButtons use={use} row={now} acts={gone} /></div>{now.state !== "off" && <Notice>{t("A machine can be copied, taken out of the list or deleted only while it is off.")}</Notice>}</div>],
              [mark("Snapshots"), <Snapshots key="s" target={target} machine={row.id} />],
            ]}
          />
        </div>
        {use.dialogs}
      </SheetContent>
    </Dialog>
  );
}
const loads: [string, string, Col["as"]][] = [["cpu_percent", mark("Processor"), "percent"], ["memory_percent", mark("Memory"), "percent"], ["cpu_wait_ms", mark("Waiting for a processor (ms)"), "number"], ["disk_kbps", mark("Disk (KB per second)"), "number"], ["network_kbps", mark("Network (KB per second)"), "number"]];
function Load({ target, row, every }: { target: Target; row: Any; every: number }) {
  const { t } = useI18n();
  const q = useOp("esxi_vm_stats", target.id, vm(row), { every });
  return (
    <FromServer query={q}>
      {(d) => {
        const have = loads.filter(([k]) => d[k]);
        return have.length ? (
          <div className="grid gap-3 sm:grid-cols-2">
            {have.map(([k, label, as]) => (
              <Card key={k} className="space-y-2 p-3 text-sm">
                <p className="text-[13px] text-muted-foreground">{t(label)}</p>
                <Spark values={d[k].samples} />
                <div className="flex flex-wrap items-center gap-x-4 gap-y-1">
                  <span className="flex items-center gap-2">{t("Now")} <b>{Shown({ value: d[k].now, as, label: t(label) })}</b></span>
                  <span className="text-muted-foreground">{t("Average {a}, highest {b}", { a: d[k].average, b: d[k].highest })}</span>
                </div>
              </Card>
            ))}
          </div>
        ) : <p className="text-sm text-muted-foreground">{t("The host has no numbers for this machine, because it is off.")}</p>;
      }}
    </FromServer>
  );
}
function Spark({ values }: { values: number[] }) {
  if (!values || values.length < 2) return null;
  const top = Math.max(...values, 1);
  return (
    <svg viewBox="0 0 100 24" preserveAspectRatio="none" className="h-10 w-full" aria-hidden>
      <polyline fill="none" stroke="var(--series-1)" strokeWidth="1.5" vectorEffect="non-scaling-stroke" points={values.map((v, i) => `${(i / (values.length - 1)) * 100},${23 - (v / top) * 22}`).join(" ")} />
    </svg>
  );
}

export function Machines({ target }: { target: Target }) {
  const [open, setOpen] = useState<Any>(null);
  const screen = useScreen(target);
  const every = (useCatalog().data?.refresh_secs ?? 15) * 1000;
  return (
    <>
      <OpTable
        op="esxi_list_vms" target={target.id} list="machines" title={mark("Virtual machines")} search every={every} first={["name", 1]} empty={mark("There are no machines on this host yet.")}
        look={{ label: mark("Open"), icon: Info, read: true, run: setOpen }}
        acts={[screen, ...power, ...care, ...gone]}
        top={[
          { label: mark("Install a system"), icon: Plus, op: (v) => (v._from === "datastore" ? "esxi_deploy_os" : v._from === "disk" ? "esxi_deploy_image" : "esxi_provision_vm"), admin: true, text: mark("The hub creates the machine, installs the system without questions, and tests it at the end. This runs in the background."), asks: installAsks("machine"), shape: installSent },
          { label: mark("Empty machine"), icon: Plus, op: "esxi_create_vm", admin: true, text: mark("A machine without a system. You install one yourself from an image."), asks: [
            { key: "name", label: mark("Name"), need: true }, { key: "guest", label: mark("Kind of system"), kind: "pick", need: true, options: guests }, { key: "cpus", label: mark("Processors"), kind: "number", min: 1, max: 128, start: () => 2 }, { key: "memory_mb", label: mark("Memory (MB)"), kind: "number", min: 128, start: () => 4096 },
            { key: "disk_gb", label: mark("Disk (GB)"), kind: "number", min: 1, start: () => 40 }, provisioning, datastore, { key: "network", label: mark("Network"), from: nets }, { key: "firmware", label: mark("Firmware"), kind: "pick", options: [["efi", "EFI"], ["bios", "BIOS"]] }, { ...iso, key: "iso", need: false, none: mark("None") }, { key: "notes", label: mark("Notes") },
          ] },
          { label: mark("Add from files"), icon: FolderInput, op: "esxi_register_vm", admin: true, text: mark("For a machine whose files are on a datastore already."), asks: [{ key: "path", label: mark("The .vmx file"), need: true, placeholder: "[datastore1] folder/machine.vmx", ltr: true }, { key: "new_name", label: mark("Name to show") }] },
        ]}
        cols={[
          { at: "name", label: mark("Name") }, { at: "state", label: mark("Status"), as: "state" }, { at: "ip", label: mark("IP address"), as: "code" }, { at: "guest", label: mark("System") }, { at: "cpus", label: mark("Processors"), as: "number" }, { at: "cpu_mhz", label: mark("MHz in use"), as: "number" },
          { at: "memory_mb", label: mark("Memory"), as: "mb" }, { at: "memory_used_mb", label: mark("Memory in use"), as: "mb" }, { at: "storage_gb", label: mark("Space"), as: "gb" }, { at: "uptime_secs", label: mark("Running for"), as: "seconds" },
        ]}
      />
      {open && <Machine target={target} row={open} onClose={() => setOpen(null)} />}
    </>
  );
}
// Names that the vSphere API uses for kinds of systems.
const guests: [string, string][] = [["ubuntu64Guest", "Ubuntu"], ["debian10_64Guest", "Debian"], ["rhel8_64Guest", "Red Hat, Rocky, AlmaLinux"], ["other4xLinux64Guest", "Linux"], ["windows9Server64Guest", "Windows Server 2016"], ["windows2019srv_64Guest", "Windows Server 2019+"], ["windows9_64Guest", "Windows 10"], ["freebsd12_64Guest", "FreeBSD"], ["otherGuest64", "Other"]];

export function EsxiOverview({ target }: { target: Target }) {
  const { t } = useI18n();
  const every = (useCatalog().data?.refresh_secs ?? 15) * 1000;
  const q = useOp("esxi_resource_usage", target.id, {}, { every });
  const top = (title: string, list: Any[], unit: (x: Any) => string) => list?.length > 0 && (
    <div>
      <h3 className="mb-1 text-[13px] text-muted-foreground">{title}</h3>
      <ul className="space-y-1 text-sm">{list.map((x) => <li key={x.name} className="flex justify-between gap-3"><span dir="auto">{x.name}</span><span className="tabular-nums">{unit(x)}</span></li>)}</ul>
    </div>
  );
  return (
    <div className="space-y-4">
      <Card>
        <CardHeader title={t("Load")} className="pb-3" />
        <FromServer query={q}>
          {(d) => (
            <div className="grid gap-5 px-4 pb-4 sm:grid-cols-2">
              <div className="space-y-1"><p className="text-[13px] text-muted-foreground">{t("Processor")}</p><Meter label={t("Processor")} value={d.cpu?.percent} wide /></div>
              <div className="space-y-1"><p className="flex justify-between text-[13px] text-muted-foreground"><span>{t("Memory")}</span><span>{used(d.memory?.used, d.memory?.total)}</span></p><Meter label={t("Memory")} value={d.memory?.percent} wide /></div>
              {d.disks?.map((x: Any) => <div key={x.mount} className="space-y-1"><p className="flex justify-between gap-2 text-[13px] text-muted-foreground"><bdi>{x.mount}</bdi><span>{used(x.used, x.total)}</span></p><Meter label={x.mount} value={x.percent} wide /></div>)}
              <p className="self-end text-sm">{t("{a} of {b} machines are on", { a: d.machines?.on ?? 0, b: d.machines?.total ?? 0 })}</p>
              {top(t("Most processor"), d.machines?.most_cpu, (x) => `${x.cpu_mhz ?? "–"} MHz`)}
              {top(t("Most memory"), d.machines?.most_memory, (x) => `${x.memory_used_mb ?? "–"} MB`)}
            </div>
          )}
        </FromServer>
      </Card>
      <OpFacts op="esxi_host_status" target={target.id} title={mark("Health")} cols={[{ at: "status", label: mark("Status"), as: "state" }, { at: "maintenance", label: mark("Maintenance mode"), as: "yes" }, { at: "restart_needed", label: mark("Restart needed"), as: "yes" }, { at: "booted_at", label: mark("Started"), as: "time" }, { at: "messages", label: mark("Messages") }, { at: "sensor_problems", label: mark("Sensors with a problem") }, { at: "full_datastores", label: mark("Nearly full") }]} />
      <OpFacts op="esxi_host_info" target={target.id} title={mark("Host")} cols={[{ at: "os", label: mark("System"), as: "ltr" }, { at: "api_version", label: mark("API version"), as: "ltr" }, { at: "vendor", label: mark("Manufacturer"), as: "ltr" }, { at: "model", label: mark("Computer model"), as: "ltr" }, { at: "cpu_model", label: mark("Processor model"), as: "ltr" }, { at: "cpu_threads", label: mark("Logical processors"), as: "number" }, { at: "memory", label: mark("Installed RAM"), as: "bytes" }, { at: "license.name", label: mark("License"), as: "ltr" }]}>
        {(d) => {
          const not = Object.entries(d.rights ?? {}).filter(([, v]) => !v).map(([k]) => k);
          return not.length > 0 && <Notice tone="warning"><p>{t("The account may not do this on the host:")}</p><p className="ltr font-mono text-[13px]">{not.join(", ")}</p></Notice>;
        }}
      </OpFacts>
    </div>
  );
}

export const Hardware = ({ target }: { target: Target }) => (
  <Card className="p-4">
    <LookView target={target.id} row={null} look={{ op: "esxi_hardware_info", facts: [{ at: "vendor", label: mark("Manufacturer"), as: "ltr" }, { at: "model", label: mark("Computer model"), as: "ltr" }, { at: "serial", label: mark("Serial number"), as: "ltr" }, { at: "bios.version", label: mark("BIOS version"), as: "ltr" }, { at: "cpu.sockets", label: mark("Processor sockets"), as: "number" }, { at: "cpu.cores", label: mark("Physical cores"), as: "number" }, { at: "cpu.threads", label: mark("Logical processors"), as: "number" }, { at: "memory_gb", label: mark("Installed RAM"), as: "gb" }], tables: [
      { at: "sensor_problems", label: mark("Sensors with a problem"), cols: [{ at: "name", label: mark("Name") }, { at: "state", label: mark("Status"), as: "state" }] },
      { at: "temperatures", label: mark("Temperatures"), cols: [{ at: "name", label: mark("Name") }, { at: "value", label: mark("Value"), as: "number" }, { at: "unit", label: mark("Unit"), as: "ltr" }] },
      { at: "disks", label: mark("Disks"), cols: [{ at: "name", label: mark("Name"), as: "ltr" }, { at: "size_gb", label: mark("Size"), as: "gb" }, { at: "ssd", label: "SSD", as: "yes" }, { at: "state", label: mark("Status"), as: "state" }] },
      { at: "network_cards", label: mark("Network cards"), cols: [{ at: "name", label: mark("Name"), as: "ltr" }, { at: "up", label: mark("Connected"), as: "yes" }, { at: "mbit", label: "Mbit/s", as: "number" }, { at: "mac", label: mark("MAC address"), as: "code" }, { at: "driver", label: mark("Driver"), as: "ltr" }] },
      { at: "storage_adapters", label: mark("Storage adapters"), cols: [{ at: "name", label: mark("Name"), as: "ltr" }, { at: "model", label: mark("Model"), as: "ltr" }, { at: "driver", label: mark("Driver"), as: "ltr" }] },
    ] }} />
  </Card>
);

export function Storage({ target }: { target: Target }) {
  const [path, setPath] = useState("");
  return (
    <div className="space-y-4">
      <OpTable op="esxi_list_datastores" target={target.id} list="datastores" title={mark("Datastores")}
        cols={[{ at: "name", label: mark("Name") }, { at: "type", label: mark("Kind"), as: "ltr" }, { at: "percent", label: mark("Used"), as: "percent" }, { at: "free", label: mark("Free"), as: "bytes" }, { at: "size", label: mark("Size"), as: "bytes" }, { at: "could_grow_gb", label: mark("Thin disks can still grow by"), as: "gb" }, { at: "accessible", label: mark("Reachable"), as: "yes" }]}
        look={{ label: mark("Show its files"), icon: FolderInput, run: (r) => setPath(`[${r.name}]`) }}
        acts={[{ label: mark("What takes the space"), icon: Info, read: true, look: { op: "esxi_datastore_usage", params: (r) => ({ datastore: r.name }), facts: [{ at: "percent", label: mark("Used"), as: "percent" }, { at: "free_gb", label: mark("Free"), as: "gb" }, { at: "could_grow_gb", label: mark("Thin disks can still grow by"), as: "gb" }, { at: "promised_too_much", label: mark("More promised than there is"), as: "yes" }], tables: [{ at: "machines", label: mark("Virtual machines"), cols: [{ at: "name", label: mark("Name") }, { at: "used_gb", label: mark("Used"), as: "gb" }, { at: "could_grow_gb", label: mark("Can still grow by"), as: "gb" }] }] } }]} />
      {path && <Browser key={path} target={target} root={path} op="esxi_datastore_files" list="entries" folder={(x) => x.folder} modified="changed_at" />}
    </div>
  );
}
const portgroup: Ask[] = [{ key: "vlan", label: "VLAN", hint: mark("0 for none."), kind: "number", min: 0, max: 4095, start: (r) => r.vlan ?? "" }];
export const Networks = ({ target }: { target: Target }) => (
  <div className="space-y-4">
    <OpTable op="esxi_list_networks" target={target.id} list="networks" title={mark("Port groups")} first={["name", 1]}
      cols={[{ at: "name", label: mark("Name") }, { at: "switch", label: mark("Virtual switch"), as: "ltr" }, { at: "vlan", label: "VLAN", as: "text" }, { at: "machines", label: mark("Machines"), as: "number" }]}
      top={[{ label: mark("New port group"), icon: Plus, admin: true, op: "esxi_manage_portgroup", params: () => ({ action: "add" }), asks: [{ key: "name", label: mark("Name"), need: true }, { key: "switch", label: mark("Virtual switch"), need: true, from: { op: "esxi_list_switches", list: "switches", value: "name" } }, ...portgroup] }]}
      acts={[
        { label: mark("Change the VLAN"), icon: Pencil, admin: true, op: "esxi_manage_portgroup", params: (r) => ({ action: "change", name: r.name }), asks: portgroup },
        { label: mark("Remove"), icon: Trash2, admin: true, danger: true, op: "esxi_manage_portgroup", params: (r) => ({ action: "remove", name: r.name }), text: mark("Machines that use it lose this network.") },
      ]} />
    <OpTable op="esxi_list_switches" target={target.id} list="switches" id="name" title={mark("Virtual switches")} cols={[{ at: "name", label: mark("Name") }, { at: "network_cards", label: mark("Network cards"), as: "ltr" }, { at: "portgroups", label: mark("Port groups") }, { at: "mtu", label: "MTU", as: "text" }, { at: "free_ports", label: mark("Free ports"), as: "number" }]} />
  </div>
);

const snapCols: Col[] = [{ at: "name", label: mark("Snapshot") }, { at: "machine", label: mark("Virtual machine") }, { at: "created_at", label: mark("Created"), as: "time" }, { at: "current", label: mark("Current"), as: "yes" }, { at: "notes", label: mark("Notes") }];
/** Snapshots of every machine, or of one. */
export function Snapshots({ target, machine }: { target: Target; machine?: string }) {
  const snap = (r: Any) => ({ vm: r.vm, snapshot: r.id });
  return (
    <div className="space-y-4">
      <OpTable op="esxi_list_snapshots" target={target.id} params={machine ? { vm: machine } : undefined} list="machines" title={mark("Snapshots")} hint={mark("They are no backup: they are in the same place as the machine.")} cols={machine ? snapCols.filter((c) => c.at !== "machine") : snapCols}
        rows={(all) => all.flatMap((m) => (m.snapshots ?? []).map((s: Any) => ({ ...s, machine: m.name, vm: m.id })))}
        top={machine ? [] : [{ label: mark("Take a snapshot"), icon: Camera, op: "esxi_create_snapshot", asks: [{ key: "vm", label: mark("Virtual machine"), need: true, from: machines }, ...snapshot] }, { label: mark("Merge leftover disks"), icon: Wrench, admin: true, op: "esxi_consolidate_disks", asks: [{ key: "vm", label: mark("Virtual machine"), need: true, from: machines }] }]}
        acts={[
          { label: mark("Go back to it"), icon: Undo2, admin: true, danger: true, op: "esxi_restore_snapshot", params: snap, text: mark("Everything that changed on the machine since then is lost.") },
          { label: mark("Delete the snapshot"), icon: Trash2, admin: true, op: "esxi_delete_snapshot", params: snap, text: mark("The machine stays as it is now."), asks: [{ key: "children", label: mark("Also the snapshots below it"), kind: "switch" }] },
        ]} />
    </div>
  );
}
export const Isos = ({ target }: { target: Target }) => (
  <OpTable op="esxi_list_isos" target={target.id} list="images" id="path" title={mark("Images on the datastores")} hint={mark("The hub's own library is under OS Image Library.")} search first={["name", 1]}
    cols={[{ at: "name", label: mark("Name"), as: "ltr" }, { at: "path", label: mark("Path"), as: "code", wide: true }, { at: "size", label: mark("Size"), as: "bytes" }, { at: "changed_at", label: mark("Changed"), as: "time" }]}
    top={[{ label: mark("Copy from the library"), icon: ArrowLeftRight, admin: true, op: "esxi_upload_iso", asks: [{ key: "image", label: mark("Installation image"), need: true, from: { path: "/native/images", list: "images", value: "id", label: (x) => x.name } }, { key: "path", label: mark("Target"), need: true, placeholder: "[datastore1] iso/ubuntu.iso", ltr: true }] }]}
    acts={[
      { label: mark("Insert into a machine"), icon: Disc3, op: "esxi_mount_iso", params: (r) => ({ path: r.path }), asks: [{ key: "vm", label: mark("Virtual machine"), need: true, from: machines }] },
      { label: mark("Download"), icon: Download, run: (r) => void downloadFile(target, r.path, r.name, r.size ?? 0) },
    ]} />
);
export const Backups = ({ target }: { target: Target }) => {
  const { t } = useI18n();
  const use = useActs(target.id);
  const [where, setWhere] = useState<{ nas: string; folder: string } | null>(null);
  const place: Ask[] = [{ key: "nas", label: "Synology NAS", need: true, from: { path: "/native/targets?manager=synology", value: "id", label: (x) => x.name } }, { key: "folder", label: mark("Folder on the NAS"), need: true, placeholder: "/backup/machines", ltr: true }];
  const find: Act = { label: mark("Show the backups"), icon: FolderInput, asks: place, op: "esxi_list_backups" };
  return (
    <div className="space-y-4">
      <Card>
        <CardHeader title={t("Backups of machines")} hint={t("They are on a Synology NAS. Start one from the menu of a machine.")} className="pb-4">
          <ActButtons use={use} acts={[{ label: mark("Back up a machine"), icon: Save, admin: true, op: "esxi_backup_vm", asks: [{ key: "vm", label: mark("Virtual machine"), need: true, from: machines }, ...place] }]} />
        </CardHeader>
        <PlaceForm act={find} target={target} onPlace={setWhere} />
      </Card>
      {where && (
        <OpTable op="esxi_list_backups" target={target.id} params={where} list="backups" id="folder" name="machine" title={mark("Backups")} empty={mark("There is no backup in this folder.")}
          cols={[{ at: "machine", label: mark("Virtual machine") }, { at: "created_at", label: mark("Created"), as: "time" }, { at: "size_gb", label: mark("Size"), as: "gb" }, { at: "disks", label: mark("Disks"), as: "number" }, { at: "folder", label: mark("Folder"), as: "code", wide: true }]}
          acts={[{ label: mark("Restore"), icon: Undo2, admin: true, op: "esxi_restore_vm", params: (r) => ({ nas: where.nas, folder: r.folder }), text: mark("A new machine is made from the backup. It starts turned off, and the old one is not touched."), asks: [{ key: "new_name", label: mark("Name of the new machine"), need: true, start: (r) => `${r.machine}-restored` }, datastore, { key: "network", label: mark("Network"), from: nets }] }]} />
      )}
      {use.dialogs}
    </div>
  );
};
function PlaceForm({ act, target, onPlace }: { act: Act; target: Target; onPlace: (v: { nas: string; folder: string }) => void }) {
  const { t } = useI18n();
  const [v, setV] = useState<Any>({ nas: "", folder: "" });
  return (
    <form className="grid items-end gap-3 px-4 pb-4 sm:grid-cols-[14rem_1fr_auto]" onSubmit={(e) => (e.preventDefault(), onPlace({ nas: v.nas, folder: v.folder.trim() }))}>
      {act.asks!.map((a) => <AskOne key={a.key} ask={a} target={target.id} value={v[a.key]} onChange={(x) => setV({ ...v, [a.key]: x })} />)}
      <Button type="submit" variant="outline" disabled={!v.nas || !v.folder.trim()}>{t(act.label)}</Button>
    </form>
  );
}
export const HostLogs = ({ target }: { target: Target }) => {
  const { t } = useI18n();
  const q = useOp<Any>("esxi_host_logs", target.id);
  const [log, setLog] = useState("");
  return (
    <div className="space-y-4">
      <OpTable op="esxi_task_status" target={target.id} list="tasks" id="task_id" name="what" title={mark("Recent tasks of the host")} cols={[{ at: "what", label: mark("Work"), as: "ltr" }, { at: "on", label: mark("On") }, { at: "state", label: mark("Status"), as: "state" }, { at: "started_at", label: mark("Started"), as: "time" }, { at: "error", label: mark("Error") }]} />
      <Card>
        <CardHeader title={t("Logs of the host")} className="pb-3" />
        <FromServer query={q}>{(d) => <div className="flex flex-wrap gap-2 px-4 pb-4">{d.logs?.map((x: Any) => { const k = x.log ?? x.name ?? x; return <Button key={k} size="sm" variant={log === k ? "secondary" : "outline"} onClick={() => setLog(k)}><bdi>{k}</bdi></Button>; })}</div>}</FromServer>
        {log && <div className="px-4 pb-4"><LookView key={log} target={target.id} row={null} look={{ op: "esxi_host_logs", params: () => ({ log, limit: 300 }), lines: { at: "lines", text: "text" } }} /></div>}
      </Card>
    </div>
  );
};
export const hostPower: Act[] = [
  { label: mark("Start maintenance mode"), icon: Wrench, admin: true, op: "esxi_host_maintenance", params: () => ({ enter: true }), text: mark("Running machines have to be off first.") },
  { label: mark("End maintenance mode"), icon: Wrench, admin: true, op: "esxi_host_maintenance", params: () => ({ enter: false }) },
  { label: mark("Restart the host"), icon: RotateCcw, admin: true, danger: true, op: "esxi_host_reboot", text: mark("Every machine on it stops."), asks: [{ key: "force", label: mark("Also without maintenance mode"), kind: "switch" }] },
  { label: mark("Turn the host off"), icon: CircleStop, admin: true, danger: true, op: "esxi_host_shutdown", text: mark("Every machine on it stops. It does not start again by itself."), asks: [{ key: "force", label: mark("Also without maintenance mode"), kind: "switch" }] },
];
