import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useState } from "react";
import { toast } from "sonner";
import { ApiError, api, errorText, useApi } from "./api";
import { mark, translate as t } from "./i18n";

/** The services whose devices the hub looks after itself. */
export type Manager = "ssh" | "windows" | "esxi" | "synology";
/** Services with operations. `infrastructure` has no devices of its own; it works with those of the others. */
export type Service = Manager | "infrastructure";
/** Who asked for an approval or did something. Computer use agents have pages of their own. */
export type Owner = Service | "computer";
export type Profile = "monitoring" | "operator" | "administrator" | "custom";
export type Rule = { profile: Profile | null; ops: string[]; deny: string[]; approve: string[]; auto: string[] };
export const noRule: Rule = { profile: null, ops: [], deny: [], approve: [], auto: [] };
export type Op = {
  name: string;
  manager: Service;
  category: string;
  level: "monitoring" | "operator" | "administrator";
  read: boolean;
  approval: "no" | "overwrite" | "yes" | "always";
  risk: "low" | "medium" | "high";
  help: string;
  target: string | null;
  many: boolean;
  params: string[];
  grouped: { tool: string; action: string }[];
};
export type Catalog = { ops: Op[]; categories: string[]; local: boolean; hub_os: string; refresh_secs: number; max_transfer_mb: number; enabled: Record<Service, boolean>; grouped: Record<Owner, string[]>; single: Record<Owner, string[]> };
export type LinkState = "disconnected" | "connecting" | "connected" | "failed";
export type Link = {
  id: string;
  name: string;
  state: LinkState;
  since: number;
  code: string | null;
  error: string | null;
  latency_ms: number | null;
  reconnects: number;
  active_operations: number;
  jobs: number;
  last_used_at: number;
  powershell_sessions?: number;
  sample?: Sample | null;
};
export type Sample = { at: number; values: Status };
export type Disk = { mount: string; device?: string; label?: string; format?: string; total: number; used: number; available: number; percent: number };
export type Status = {
  cpu?: { percent: number | null; load?: number[]; threads?: number };
  memory?: { total: number; used: number | null; available: number | null; percent: number | null; swap_total?: number; swap_used?: number };
  disks?: Disk[];
  uptime?: { seconds: number; booted_at: number };
  user?: string | null;
  reboot?: { pending: boolean; reasons?: string[] };
};
export type TargetConfig = {
  os: string;
  connect_timeout_secs: number | null;
  command_timeout_secs: number | null;
  keepalive_secs: number | null;
  idle_minutes: number | null;
  max_parallel: number | null;
  reconnect: boolean;
  monitor: boolean;
  default_dir: string;
  allowed_paths: string[];
  allowed_services: string[];
  allowed_apps: string[];
  full_control: boolean;
  screens: boolean;
  allowed_tasks: string[];
  event_logs: string[];
  elevation: "none" | "sudo" | "sudo_password";
  shell: "auto" | "powershell" | "pwsh";
  /** Synology: functions without a public guide. */
  experimental: boolean;
  /** Synology: pictures from cameras and photos. */
  media: boolean;
  /** Synology: containers with the rights of the NAS itself. */
  privileged_containers: boolean;
  /** Synology: how long the list of functions is kept. */
  capability_hours: number | null;
};
export type Auth = "password" | "key" | "agent";
export type Target = {
  id: string;
  manager: Manager;
  name: string;
  description: string;
  local: boolean;
  host: string;
  port: number;
  username: string;
  auth: Auth;
  group_id: string | null;
  group: string | null;
  tags: string[];
  config: TargetConfig;
  rule: Rule;
  profile: Profile;
  enabled: boolean;
  /** Whether AI apps may know about it and use it. */
  mcp_enabled: boolean;
  facts: Record<string, any> | null;
  limits: string[];
  connection: Link | null;
  sample: Sample | null;
  created_at: number;
  last_connected_at: number | null;
  fingerprint: string | null;
  credential_id?: string | null;
  credential?: string | null;
  credential_shared?: boolean | null;
  trusted_by?: string | null;
  trusted_at?: number | null;
  seen_fingerprint?: string | null;
  seen_at?: number | null;
};
export type Group = { id: string; manager: Manager; name: string; rule: Rule; servers: number };
export type Credential = { id: string; name: string; kind: "password" | "key"; fingerprint: string | null; shared: boolean; created_at: number; updated_at: number; used_by: { name: string; manager: Manager }[] };
export type Preset = { id: string; manager: Manager; name: string; description: string; command: string; approval: boolean; arguments: string[] };
export type Entry = {
  id: number;
  ts: number;
  manager: Owner;
  target_id: string | null;
  target: string;
  user: string;
  client: string;
  op: string;
  params: string;
  duration_ms: number;
  exit_code: number | null;
  approval: string;
  ok: boolean;
  error: string | null;
};
export type Approval = {
  id: string;
  created_at: number;
  expires_at: number;
  manager: Owner;
  target: string;
  op: string;
  user: string;
  client: string;
  risk: "low" | "medium" | "high";
  state: string;
  decided_by: string | null;
  decided_at: number | null;
  used_at: number | null;
  params?: any;
  help?: string | null;
};
export type Job = { job_id: string; manager: Manager; target_id: string; target: string; client: string; user: string; label: string; state: string; started_at: number; ended_at: number | null; exit_code: number | null; error: string | null; output_bytes: number };

export type Terminal = { id: string; target_id: string; target: string; name: string; keep: boolean; watched: boolean; created_at: number; ended_at: number | null; exit_code: number | null; error: string | null };

export const base: Record<Owner, string> = { ssh: "/ssh", windows: "/windows", esxi: "/esxi", synology: "/synology", infrastructure: "/infrastructure", computer: "/computers/live" };
/** The tab of a service that lists its devices. */
export const listTab: Record<Manager, string> = { ssh: "servers", windows: "computers", esxi: "hosts", synology: "devices" };
export const managerNames: Record<Owner, string> = {
  ssh: mark("SSH Manager"),
  windows: mark("Windows Manager"),
  esxi: "VMware ESXi",
  synology: "Synology NAS",
  infrastructure: mark("Infrastructure"),
  computer: mark("Computer Use Manager"),
};
/** What an allowed folder looks like. */
export const folderExample: Record<Manager, string> = { ssh: "/srv/data", windows: "D:\\Shared", esxi: "[datastore1] iso", synology: "/shared/public" };
const idNames: Record<Manager, string> = { ssh: "server_id", windows: "computer_id", esxi: "device_id", synology: "device_id" };
export const idName = idNames;
const idOf = (op: string) => idNames[op.slice(0, op.indexOf("_")) as Manager];
/** Services that the hub reaches over their own web interface instead of SSH. */
export const web = (m: Manager) => m === "esxi" || m === "synology";
export const profiles: Record<Profile, string> = { monitoring: mark("Monitoring"), operator: mark("Operator"), administrator: mark("Administrator"), custom: mark("Custom") };
export const categoryNames: Record<string, string> = {
  connection: mark("Connection"),
  monitoring: mark("Monitoring"),
  commands: mark("Commands"),
  files: mark("Files"),
  services: mark("Services"),
  processes: mark("Processes"),
  applications: mark("Applications"),
  updates: mark("Updates"),
  power: mark("Power Management"),
  tasks: mark("Scheduled Tasks"),
  events: mark("Event Logs"),
  machines: mark("Virtual machines"),
  storage: mark("Storage"),
  network: mark("Network"),
  snapshots: mark("Snapshots"),
  images: mark("Installation images"),
  deployment: mark("Automatic installation"),
  backup: mark("Backup"),
  users: mark("Users and groups"),
  containers: mark("Containers"),
  cameras: mark("Cameras"),
  drive: "Synology Drive",
  photos: "Synology Photos",
  downloads: "Download Station",
  workflows: mark("Work across devices"),
};
export const authNames: Record<Auth, string> = { password: mark("Password"), key: mark("SSH private key"), agent: mark("SSH agent of the hub's computer") };
export const osNames: [string, string][] = [
  ["ubuntu", "Ubuntu"],
  ["debian", "Debian"],
  ["raspberrypi", "Raspberry Pi OS"],
  ["synology", "Synology DSM"],
  ["fedora", "Fedora"],
  ["rhel", "Red Hat Enterprise Linux"],
  ["alpine", "Alpine Linux"],
  ["arch", "Arch Linux"],
  ["darwin", "macOS"],
];
/** What went wrong, in a few words. The hub's own message says the rest. */
const problems: Record<string, string> = {
  auth_failed: mark("Authentication failed"),
  refused: mark("Connection refused"),
  timeout: mark("Connection timeout"),
  bad_key: mark("Invalid private key"),
  credential: mark("Credential problem"),
  unreachable: mark("Host unreachable"),
  dns: mark("Host name not found"),
  network: mark("Network error"),
  host_key_changed: mark("Fingerprint changed"),
  host_key_unknown: mark("New: check its fingerprint"),
  permission_denied: mark("Permission denied"),
  not_ssh: mark("No SSH server answered"),
  no_powershell: mark("PowerShell not found"),
  blocked: mark("Blocked by the antivirus"),
  policy: mark("Scripts are not allowed"),
  no_sftp: mark("File transfer is off"),
  sudo_failed: mark("sudo did not work"),
  unsupported: mark("Not supported on this system"),
  algorithms: mark("No common encryption method"),
  agent: mark("SSH agent problem"),
  otp_required: mark("A code is needed"),
  access_off: mark("AI access is off"),
  not_found: mark("Not found"),
  no_space: mark("Not enough space"),
  not_esxi: mark("No ESXi host answered"),
  not_synology: mark("No Synology NAS answered"),
};
export const problemText = (code: string | null | undefined) => (code && problems[code] ? t(problems[code]) : t("It did not work"));

export const useCatalog = () => useApi<Catalog>("/native/catalog");
export const useTargets = (m: Manager) => useApi<Target[]>(`/native/targets?manager=${m}`);

/** Reads something from a server. An empty `target` is for operations that are not about one device. Nothing is asked again behind the user's back unless `every` is set. */
export function useOp<T = any>(op: string, target: string | null, params: Record<string, unknown> = {}, options: { every?: number; manual?: boolean; keep?: boolean } = {}) {
  const key = target ? { [idOf(op)]: target, ...params } : params;
  return useQuery<T, ApiError>({
    queryKey: ["op", op, key],
    queryFn: ({ signal }) => api<T>("POST", "/native/run", { op, params: key }, signal),
    enabled: target !== null && !options.manual,
    refetchInterval: options.every,
    staleTime: 10_000,
    retry: false,
    refetchOnWindowFocus: false,
    placeholderData: options.keep ? (old) => old : undefined,
  });
}

export type AskConfirm = (a: { title: string; text?: React.ReactNode; action: string; danger?: boolean }) => Promise<boolean>;
/** Runs a change on a server. Asks first when the hub wants a confirmation, and shows what will be sent. */
export function useRun(confirm: AskConfirm) {
  const qc = useQueryClient();
  const [busy, setBusy] = useState("");
  const run = useCallback(
    async <T = any,>(op: string, target: string | null, params: Record<string, unknown>, ask: { title: string; text?: React.ReactNode; action: string }, done?: string): Promise<T | undefined> => {
      const all = target ? { [idOf(op)]: target, ...params } : params;
      const go = (yes: boolean) => api<T>("POST", "/native/run", { op, params: all, confirm: yes });
      setBusy(op + JSON.stringify(params));
      try {
        let r: T;
        try {
          r = await go(false);
        } catch (e) {
          if (!(e instanceof ApiError && e.code === "confirm_required")) throw e;
          if (!(await confirm({ ...ask, danger: true }))) return undefined;
          r = await go(true);
        }
        if (done) toast.success(done);
        void qc.invalidateQueries({ predicate: (q) => q.queryKey[0] === "op" || (String(q.queryKey[0]).startsWith("/native") && q.queryKey[0] !== "/native/status") });
        return r;
      } catch (e) {
        toast.error(errorText(e), { duration: 10_000 });
        return undefined;
      } finally {
        setBusy("");
      }
    },
    [qc, confirm],
  );
  return { run, busy };
}

const names = (list: string[], op: Op) => list.includes(op.name) || list.includes(`category:${op.category}`);
const rank = { monitoring: 0, operator: 1, administrator: 2 };
/** Whether a profile includes an operation. The hub decides; this only draws the switches. */
export const includes = (p: Profile, ops: string[], op: Op) => (p === "custom" ? names(ops, op) : rank[op.level] <= rank[p]);
export const inRule = names;
