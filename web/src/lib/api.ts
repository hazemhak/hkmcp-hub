import { QueryClient, useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useState } from "react";
import { toast } from "sonner";
import { translate as t } from "./i18n";

export type Role = "admin" | "operator" | "viewer";
export type User = { id: string; username: string; role: Role; totp_enabled: boolean };
export type AuthState = {
  needs_setup: boolean;
  user: User | null;
  csrf: string | null;
  server_name: string;
  language: "en" | "ar";
  theme: "system" | "light" | "dark";
  version?: string;
  load_icons?: boolean;
};

export class ApiError extends Error {
  constructor(
    public status: number,
    public code: string,
    message: string,
    /** What else the hub said about the error. */
    public data?: Record<string, any>,
  ) {
    super(message);
  }
}

let csrf = "";
export const setCsrf = (v: string | null) => {
  csrf = v ?? "";
};
export const csrfToken = () => csrf;

export async function api<T = any>(method: string, path: string, body?: unknown, signal?: AbortSignal): Promise<T> {
  let r: Response;
  const raw = body instanceof Blob;
  try {
    r = await fetch(`/api/v1${path}`, {
      method,
      signal,
      credentials: "same-origin",
      headers: { ...(body !== undefined && !raw && { "content-type": "application/json" }), ...(method !== "GET" && csrf && { "x-csrf-token": csrf }) },
      body: body === undefined ? undefined : raw ? body : JSON.stringify(body),
    });
  } catch (e) {
    if ((e as Error).name === "AbortError") throw e;
    throw new ApiError(0, "offline", t("The hub does not answer. Check that it is running."));
  }
  const v = await r.json().catch(() => null);
  if (!r.ok) {
    if (r.status === 401 && path !== "/auth/login") queryClient.invalidateQueries({ queryKey: ["/auth/state"] });
    throw new ApiError(r.status, v?.error?.code ?? "error", v?.error?.message ?? `${r.status} ${r.statusText}`, v?.error);
  }
  return v as T;
}

export const queryClient: QueryClient = new QueryClient({
  defaultOptions: { queries: { retry: (n, e) => n < 2 && !(e instanceof ApiError && e.status >= 400 && e.status < 500), staleTime: 5_000, refetchOnWindowFocus: true } },
});

/** Reads an API path. The path itself is the cache key. */
export function useApi<T = any>(path: string | null, options: { every?: number; keep?: boolean } = {}) {
  return useQuery<T, ApiError>({
    queryKey: [path?.split("?")[0], path],
    queryFn: ({ signal }) => api<T>("GET", path!, undefined, signal),
    enabled: path !== null,
    refetchInterval: options.every,
    placeholderData: options.keep ? (old) => old : undefined,
  });
}

export function errorText(e: unknown) {
  return e instanceof Error ? e.message : String(e);
}

/** Runs a change, shows its error, and refreshes what is on screen. */
export function useAction() {
  const qc = useQueryClient();
  const [busy, setBusy] = useState(false);
  const run = useCallback(
    async <T,>(work: () => Promise<T>, success?: string): Promise<T | undefined> => {
      setBusy(true);
      try {
        const r = await work();
        if (success) toast.success(success);
        void qc.invalidateQueries();
        return r;
      } catch (e) {
        toast.error(errorText(e));
        return undefined;
      } finally {
        setBusy(false);
      }
    },
    [qc],
  );
  return { busy, run };
}

const refreshes: Record<string, string[]> = {
  server: ["/servers", "/overview", "/connections", "/tools"],
  tools: ["/servers", "/tools", "/groups", "/overview", "/playground"],
  sessions: ["/connections", "/overview", "/keys", "/grants"],
  marketplace: ["/registries", "/updates", "/overview"],
  settings: ["/settings", "/groups", "/auth/state"],
  backup: ["/backups"],
  // Not /native/status: asking for it is what makes connections change.
  computers: ["/computers", "/native/activity", "/native/approvals"],
  native: ["/native/overview", "/native/targets", "/native/connections", "/native/approvals", "/native/activity", "/native/presets", "/native/terminals"],
};
/** Follows the hub's live events and reloads only what changed. */
export function useLive(on: boolean) {
  const qc = useQueryClient();
  const [connected, setConnected] = useState(false);
  useEffect(() => {
    if (!on) return;
    const wanted = new Set<string>();
    let timer: ReturnType<typeof setTimeout> | undefined;
    let lost = false;
    const flush = () => {
      timer = undefined;
      const paths = [...wanted];
      wanted.clear();
      if (paths.includes("*")) void qc.invalidateQueries();
      else void qc.invalidateQueries({ predicate: (q) => paths.some((p) => String(q.queryKey[0]).startsWith(p)) });
    };
    const es = new EventSource("/api/v1/events");
    es.onmessage = (m) => {
      const e = JSON.parse(m.data) as { type: string; level?: string; message?: string };
      setConnected(true);
      if (e.type === "hello") {
        if (lost) wanted.add("*");
        lost = false;
      } else if (e.type === "resync") wanted.add("*");
      else if (e.type === "notice") {
        if (e.level === "error") toast.error(e.message);
        else if (e.level === "warning") toast.warning(e.message);
        else toast(e.message);
      } else refreshes[e.type]?.forEach((p) => wanted.add(p));
      if (wanted.size && !timer) timer = setTimeout(flush, 300);
    };
    es.onerror = () => {
      lost = true;
      setConnected(false);
      // A signed-out session closes the stream for good; asking again shows the sign-in page.
      if (es.readyState === EventSource.CLOSED) void qc.invalidateQueries({ queryKey: ["/auth/state"] });
    };
    return () => {
      es.close();
      clearTimeout(timer);
    };
  }, [on, qc]);
  return connected;
}

/** Waits until the hub answers again after a restart. */
export async function waitForHub(startedBefore: number | null, seconds = 60): Promise<boolean> {
  const end = Date.now() + seconds * 1000;
  while (Date.now() < end) {
    await new Promise((r) => setTimeout(r, 700));
    try {
      const r = await fetch("/api/v1/system", { credentials: "same-origin" });
      if (r.status === 401) return true;
      if (r.ok && startedBefore == null) return true;
      // An update that was refused ends without a restart.
      const s = r.ok ? await r.json() : null;
      if (s && (s.started_at > startedBefore! || s.update_failure?.at > startedBefore!)) return true;
    } catch {
      /* still restarting */
    }
  }
  return false;
}

export type ServerState = "disabled" | "sleeping" | "connecting" | "online" | "error" | "auth_required";
export type RestOperation = { name: string; description: string; method: string; path: string; parameters: any[]; body?: any; body_required?: boolean };
export type ServerConfig = {
  command: string;
  args: string[];
  env: Record<string, string>;
  url: string;
  headers: Record<string, string>;
  variables: Record<string, string>;
  oauth: boolean;
  oauth_client_id: string;
  oauth_scopes: string[];
  openapi_url: string;
  operations: RestOperation[];
  /** Several addresses behind one sign-in, by the short name in front of their tools. */
  services?: Record<string, string>;
  allow_lan: boolean;
  lazy: boolean;
  isolation: "shared" | "session";
  pool_size: number;
  prefix: string | null;
  connect_timeout_secs: number | null;
  call_timeout_secs: number | null;
  idle_shutdown_secs: number | null;
  max_concurrency: number | null;
};
export type Kind = "stdio" | "http" | "sse" | "rest" | "native";
export type Server = {
  id: string;
  slug: string;
  name: string;
  description: string;
  kind: Kind;
  enabled: boolean;
  created_at: number;
  updated_at: number;
  registry_id: string | null;
  registry_name: string | null;
  installed_version: string | null;
  approved_by: string | null;
  can_rollback: boolean;
  signed_in: boolean;
  status: {
    state: ServerState;
    since: number;
    error: string | null;
    server_name: string | null;
    server_version: string | null;
    protocol: string | null;
    instructions: string | null;
    ping_ms: number | null;
    restarts: number;
    pid: number | null;
  } | null;
  tools: number;
  tools_enabled: number;
  prompts?: number;
  resources?: number;
  connections: number;
  config?: ServerConfig;
  secret_names?: { env: string[]; headers: string[]; variables: string[]; oauth_client_secret: boolean };
  command_line?: string;
  tool_list?: { tool: { name: string; title?: string; description?: string; inputSchema: any; annotations?: any }; enabled: boolean; read_only: boolean }[];
  prompt_list?: { name: string; description?: string }[];
  resource_list?: { uri: string; name: string; description?: string }[];
  template_list?: { uriTemplate: string; name: string; description?: string }[];
};
export type ToolRow = {
  server_id: string;
  server: string;
  slug: string;
  server_enabled: boolean;
  name: string;
  title: string | null;
  description: string | null;
  input_schema: any;
  annotations: any;
  enabled: boolean;
  read_only: boolean;
};
export type Group = {
  id: string;
  slug: string;
  name: string;
  description: string;
  enabled: boolean;
  include_all: boolean;
  read_only: boolean;
  expose_resources: boolean;
  expose_prompts: boolean;
  restrict_users: boolean;
  rate_limit_per_min: number;
  max_concurrency: number;
  timeout_secs: number;
  url: string;
  tools: number;
  my_tools: number;
  servers: { server_id: string; tools: string[] | null }[];
  users?: { user_id: string; read_only: boolean }[];
};
export type UserRow = {
  id: string;
  username: string;
  role: Role;
  disabled: boolean;
  totp_enabled: boolean;
  created_at: number;
  last_login_at: number | null;
  denies: { server_id: string; tool: string }[];
  groups: { id: string; read_only: boolean }[];
};
export type Summary = { requests: number; errors: number; avg_ms: number | null; p50_ms: number | null; p95_ms: number | null; p99_ms: number | null };
export type Point = Summary & { ts: number };
export type Card = {
  registry_id: string;
  registry: string;
  name: string;
  title: string;
  description: string;
  publisher: string;
  version: string;
  status: string;
  category: string;
  transports: string[];
  packages: string[];
  needs_auth: boolean;
  installable: boolean;
  icon: string | null;
  repo_url: string | null;
  published_at: string | null;
  updated_at: string | null;
  favorite: boolean;
  installed_version: string | null;
  installed_id: string | null;
};
export type Field = { id: string; label: string; description: string; required: boolean; secret: boolean; default: string | null; choices: string[]; format: string };
export type Choice = {
  index: number;
  kind: string;
  source: string;
  version: string | null;
  transport: string;
  unsupported: string | null;
  fields: Field[];
  dependencies: { name: string; found: string | null; help: string }[];
};
export type Preview = {
  kind: Kind;
  command: string | null;
  url: string | null;
  environment: string[];
  headers: string[];
  source: string;
  version: string;
  warnings: string[];
  problems: string[];
  approval: string;
};
export type Registry = {
  id: string;
  name: string;
  kind: string;
  url: string;
  enabled: boolean;
  builtin: boolean;
  allow_lan: boolean;
  has_auth: boolean;
  last_sync_at: number | null;
  last_ok_at: number | null;
  last_error: string | null;
  failures: number;
  entries: number;
};
export type Registries = { items: Registry[]; progress: { registry: string; fetched: number; full: boolean } | null; auto_sync: boolean; interval_minutes: number };
export type Network = {
  bind: string;
  port: number;
  mcp_port: number;
  mcp_path: string;
  public_url: string;
  tls: "off" | "self_signed" | "custom";
  trusted_proxies: string[];
  allowed_ips: string[];
  allowed_origins: string[];
};
export type Settings = {
  general: { server_name: string; language: string; theme: string };
  network: Network;
  security: Record<string, any>;
  gateway: Record<string, any>;
  marketplace: Record<string, any>;
  logs: Record<string, any>;
  backup: { scheduled: boolean; interval_hours: number; keep: number };
  updates: { check: boolean; feed_url: string };
  native: Record<string, any>;
  tools: Record<string, any>;
  computer: Record<string, any>;
};
