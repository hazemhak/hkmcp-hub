import { mark } from "@/lib/i18n";
import type { Ask, Values } from "./ops";

const store = { op: "esxi_list_datastores", list: "datastores", value: "name", label: (x: any) => `${x.name} (${x.free_gb} GB)` };
const nets = { op: "esxi_list_networks", list: "networks", value: "name" };
const passwords = { path: "/native/credentials", value: "name" };

/** Systems the hub can fetch or has, and the images that somebody added. */
const installable = (d: any) => [...d.systems.filter((x: any) => x.can_download || x.images.length), ...d.images.filter((x: any) => !x.system)];

/** What an automatic installation can be told. A profile keeps the part that fits several machines. */
export function installAsks(kind: "machine" | "profile" | "anywhere"): Ask[] {
  const profile = kind === "profile";
  const host = kind === "machine";
  const all: (Ask | false)[] = [
    !profile && { key: "name", label: mark("Name of the machine"), need: true },
    kind === "anywhere" && { key: "host", label: mark("ESXi host"), from: { path: "/native/targets?manager=esxi", value: "id", label: (x) => x.name }, none: mark("The one with the most free memory") },
    !profile && { key: "_from", label: mark("Where the system comes from"), kind: "pick", need: true, start: () => "library", options: [["library", mark("Library of the hub")], ["nas", mark("An image on a Synology NAS")], ...(host ? ([["datastore", mark("An image on a datastore")], ["disk", mark("A prepared virtual disk")]] as [string, string][]) : [])] },
    { key: "image", label: mark("System"), need: !profile, hint: mark("The hub downloads the official image if it does not have it yet, and checks its checksum."), from: { path: "/native/images", rows: installable, value: "id", label: (x) => x.name }, none: mark("Chosen for each machine"), when: (v) => profile || v._from === "library" },
    !profile && { key: "nas", label: "Synology NAS", need: true, from: { path: "/native/targets?manager=synology", value: "id", label: (x) => x.name }, when: (v) => v._from === "nas" },
    !profile && { key: "_path", label: mark("Path of the image"), need: true, ltr: true, placeholder: "/iso/ubuntu.iso", when: (v) => v._from === "nas" },
    !profile && { key: "_iso", label: mark("Installation image"), need: true, from: { op: "esxi_list_isos", list: "images", value: "path", params: { limit: 1000 } }, when: (v) => v._from === "datastore" },
    !profile && { key: "_disk", label: mark("The .vmdk file"), need: true, ltr: true, placeholder: "[datastore1] images/ubuntu.vmdk", when: (v) => v._from === "disk" },
    !profile && { key: "os", label: mark("Which system it is"), hint: mark("Needed for Windows, and when the image does not say it."), from: { path: "/native/images", list: "systems", value: "id", label: (x) => x.name }, none: mark("Read from the image"), when: (v) => v._from !== "library" },
    !profile && { key: "profile", label: mark("Profile"), hint: mark("What you enter here replaces its values."), from: { path: "/native/profiles", value: "name" }, none: mark("None") },
    { key: "cpus", label: mark("Processors"), kind: "number", min: 1, max: 128, start: profile ? undefined : () => 2 },
    { key: "memory_mb", label: mark("Memory (MB)"), kind: "number", min: 128, start: profile ? undefined : () => 4096 },
    { key: "disk_gb", label: mark("Disk (GB)"), kind: "number", min: 1, start: profile ? undefined : () => 40 },
    { key: "provisioning", label: mark("Kind of disk"), kind: "pick", none: mark("Thin: grows with use"), options: [["thick", mark("Thick: takes its space at once")], ["thick_eager", mark("Thick and written with zeros")]] },
    host ? { key: "datastore", label: mark("Datastore"), from: store, none: mark("The one with the most free space") } : { key: "datastore", label: mark("Datastore") },
    host ? { key: "network", label: mark("Network"), from: nets } : { key: "network", label: mark("Network") },
    { key: "firmware", label: mark("Firmware"), kind: "pick", options: [["efi", "EFI"], ["bios", "BIOS"]] },
    !profile && { key: "hostname", label: mark("Host name"), ltr: true },
    { key: "username", label: mark("Account to create"), ltr: true },
    { key: "credential", label: mark("Its password"), hint: mark("Store one under Settings, Credentials. Without one the hub makes a password and stores it there."), from: passwords, none: mark("Made by the hub") },
    { key: "ssh_keys", label: mark("Public SSH keys that may sign in"), kind: "list", placeholder: "ssh-ed25519 AAAA…" },
    !profile && { key: "ip", label: mark("Fixed address"), hint: mark("With its prefix, such as 192.168.1.25/24. Empty means DHCP."), ltr: true },
    { key: "gateway", label: mark("Gateway"), ltr: true },
    { key: "dns", label: mark("Name servers"), kind: "list", placeholder: "192.168.1.1" },
    { key: "timezone", label: mark("Time zone"), ltr: true, placeholder: "Europe/Berlin" },
    { key: "keyboard", label: mark("Keyboard layout"), ltr: true, placeholder: "us" },
    { key: "packages", label: mark("Packages to install"), hint: mark("docker also brings Docker Compose."), kind: "list", placeholder: "docker" },
    { key: "edition", label: mark("Number of the Windows edition"), hint: mark("Only for Windows. An image holds several, such as Standard and Datacenter."), kind: "number", min: 1, max: 20 },
    { key: "autostart", label: mark("Start with the host"), kind: "switch" },
    { key: "register", label: mark("Add it to the SSH Manager or the Windows Manager"), hint: mark("AI access stays off there until you turn it on."), kind: "switch" },
  ];
  return all.filter((x): x is Ask => !!x);
}
/** Puts the chosen source into the field that its operation reads. */
export function installSent(v: Values, r: Values): Values {
  if (r._from === "nas") return { ...v, image: r._path.trim() };
  if (r._from === "datastore") return { ...v, image: r._iso };
  if (r._from === "disk") return { ...v, path: r._disk.trim() };
  return v;
}
