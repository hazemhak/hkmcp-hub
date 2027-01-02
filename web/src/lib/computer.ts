import { useApi } from "./api";
import { mark } from "./i18n";

export type Mood = "ready" | "working" | "waiting" | "paused" | "stopped" | "manual" | "locked";
export type Permission = "view" | "input" | "apps" | "clipboard" | "browser" | "unlock";
export type PictureProfile = "ultra_fast" | "balanced" | "high_quality" | "low_bandwidth" | "custom";
export type Picture = { max_side: number; quality: number; fps: number; adaptive: boolean };
export type Rules = {
  permissions: Record<Permission, boolean>;
  allowed_apps: string[];
  blocked_apps: string[];
  allow_shells: boolean;
  pause_on_user: boolean;
  user_quiet_ms: number;
  indicator: boolean;
  profile: PictureProfile;
  picture: Picture;
  approval: "never" | "sensitive" | "always";
  sensitive: string[];
  unlock_approval: boolean;
  relock_secs: number;
};
export type Monitor = { index: number; name: string; x: number; y: number; width: number; height: number; scale: number; primary: boolean };
export type Info = { name: string; agent_version: string; os: string; arch: string; user: string; elevated: boolean; monitors: Monitor[]; permissions: Record<Permission, boolean>; hotkey: boolean; updates: boolean; features: string[]; unlock: "off" | "ready" | "refused" | "unsupported" };
export type Status = { mood: Mood; app: string; title: string; cpu: number; memory_used: number; memory_total: number; agent_cpu: number; agent_memory: number; task: string | null };
/** An account that somebody set up at the computer for signing in from here. Only operators get them. */
export type Account = { id: string; name: string; signed_in: boolean; front: boolean; refused: boolean };
export type Computer = {
  id: string;
  name: string;
  enabled: boolean;
  revoked: boolean;
  /** Whether AI apps may know about it and use it. */
  mcp_enabled: boolean;
  rules: Rules;
  info: Info;
  online: boolean;
  created_by: string;
  created_at: number;
  last_seen_at: number | null;
  status?: Status;
  latency_ms?: number | null;
  connected_at?: number;
  address?: string | null;
  manual_by?: string | null;
  newer?: string | null;
  /** The part of the agent that is there before anybody signs in. */
  service?: { version: string; updates: boolean; accounts?: Account[] };
};
export type Computers = { enabled: boolean; computers: Computer[]; actions: string[]; agent_version: string | null; signed: boolean };
export type Workflow = { id: string; name: string; description: string; actions: unknown[]; inputs: string[]; created_by: string; updated_at: number; runs: number; last_run_at: number | null };

export const useComputers = () => useApi<Computers>("/computers", { every: 3000 });

export const moods: Record<Mood | "signed_out" | "offline" | "off" | "revoked", { label: string; tone: "good" | "neutral" | "warning" | "bad" | "accent"; dot: string }> = {
  ready: { label: mark("Ready"), tone: "good", dot: "bg-[var(--good-mark)]" },
  working: { label: mark("AI is working"), tone: "accent", dot: "bg-[var(--series-1)] animate-pulse" },
  waiting: { label: mark("Somebody is using it"), tone: "warning", dot: "bg-[var(--warning-mark)]" },
  paused: { label: mark("Paused"), tone: "warning", dot: "bg-[var(--warning-mark)]" },
  stopped: { label: mark("Emergency stop"), tone: "bad", dot: "bg-[var(--critical-mark)]" },
  manual: { label: mark("Manual control"), tone: "accent", dot: "bg-[var(--series-1)]" },
  locked: { label: mark("Locked by Windows"), tone: "warning", dot: "bg-[var(--warning-mark)]" },
  signed_out: { label: mark("Nobody is signed in"), tone: "warning", dot: "bg-[var(--warning-mark)]" },
  offline: { label: mark("Offline"), tone: "neutral", dot: "bg-muted-foreground/50" },
  off: { label: mark("Off"), tone: "neutral", dot: "bg-muted-foreground/50" },
  revoked: { label: mark("Access taken away"), tone: "bad", dot: "bg-[var(--critical-mark)]" },
};
export const moodOf = (c: Computer) => (c.revoked ? "revoked" : !c.enabled ? "off" : !c.online ? (c.service ? "signed_out" : "offline") : (c.status?.mood ?? "ready"));

/** Whether it can be unlocked from here: allowed on both sides, and set up at the computer. */
export const canUnlock = (c: Computer) => c.rules.permissions.unlock && c.info.permissions.unlock && c.info.unlock === "ready";
/** The accounts that can be signed in from here now: nobody is signed in, or the screen is locked for somebody else. */
export const canSignIn = (c: Computer) => {
  const all = c.rules.permissions.unlock ? (c.service?.accounts ?? []).filter((a) => !a.refused) : [];
  const mood = moodOf(c);
  return mood === "signed_out" ? all : mood === "locked" ? all.filter((a) => !(a.front && canUnlock(c))) : [];
};
/** `person` of `COMPUTER\\person`. */
export const shortName = (a: Account) => a.name.split("\\").pop()!;
export const canLock = (c: Computer) => c.info.features.includes("lock");

export const permissions: { key: Permission; label: string; hint: string }[] = [
  { key: "view", label: mark("Look at the screen"), hint: mark("Screenshots, live view, and reading windows and their elements.") },
  { key: "input", label: mark("Mouse and keyboard"), hint: mark("Clicking, typing, and changing elements. Also manual control from the dashboard.") },
  { key: "apps", label: mark("Programs"), hint: mark("Starting, closing and moving programs.") },
  { key: "clipboard", label: mark("Clipboard"), hint: mark("Reading and changing what was copied.") },
  { key: "browser", label: mark("Chrome and Edge"), hint: mark("Direct control of web pages in a browser window of its own.") },
];
export const pictureProfiles: { key: PictureProfile; label: string; hint: string }[] = [
  { key: "ultra_fast", label: mark("Ultra Fast"), hint: mark("Up to 1280 pixels, 30 pictures a second") },
  { key: "balanced", label: mark("Balanced"), hint: mark("Up to 1600 pixels, 15 pictures a second") },
  { key: "high_quality", label: mark("High Quality"), hint: mark("Full size, 15 pictures a second") },
  { key: "low_bandwidth", label: mark("Low Bandwidth"), hint: mark("Up to 960 pixels, 5 pictures a second") },
  { key: "custom", label: mark("Custom"), hint: mark("Your own values") },
];
