import {
  Activity, AppWindow, Archive, Blocks, Cable, ChartNoAxesCombined, ChevronDown, CircleArrowUp, Cloud, FlaskConical, HardDrive, KeyRound, Languages, LayoutDashboard, LibraryBig, LogOut, type LucideIcon, Menu as MenuIcon, Monitor, MonitorSmartphone, Moon, MousePointerClick, Network, PanelLeft,
  Route as RouteIcon, ScrollText, Search, Server, ServerCog, Settings, SquareTerminal, Store, Sun, SunMoon, UserRound, Users, Waypoints, Wrench,
} from "lucide-react";
import { Dialog as D } from "radix-ui";
import { Suspense, useEffect, useState } from "react";
import { Link, NavLink, Outlet, useLocation } from "react-router";
import { type Registries, api, type Role, useAction, useApi, useLive } from "@/lib/api";
import { useNow } from "@/lib/format";
import { applyTheme, mark, stored, type Theme, useI18n } from "@/lib/i18n";
import type { Approval } from "@/lib/native";
import { useSession } from "@/lib/session";
import { cn } from "@/lib/utils";
import { Loading } from "./common";
import { GlobalSearch } from "./global-search";
import { Logo } from "./logo";
import { Button } from "./ui/button";
import { Tip } from "./ui/controls";
import { Menu, MenuContent, MenuItem, MenuLabel, MenuSeparator, MenuTrigger } from "./ui/menu";

type Item = { to: string; label: string; icon: LucideIcon; role?: Role };
export const pages: { title: string | null; folds?: boolean; items: Item[] }[] = [
  { title: null, items: [{ to: "/", label: mark("Overview"), icon: LayoutDashboard }] },
  {
    title: mark("Secure Access"),
    items: [
      { to: "/tailscale", label: "Tailscale", icon: Network, role: "admin" },
      { to: "/cloudflare", label: mark("Cloudflare Tunnel"), icon: Cloud, role: "admin" },
    ],
  },
  {
    title: mark("Servers"),
    items: [
      { to: "/marketplace", label: mark("MCP Marketplace"), icon: Store },
      { to: "/library", label: mark("Services Library"), icon: LibraryBig },
      { to: "/servers", label: mark("MCP Servers"), icon: ServerCog },
      { to: "/installed", label: mark("Installed MCPs"), icon: Blocks },
      { to: "/updates", label: mark("Available Updates"), icon: CircleArrowUp },
    ],
  },
  {
    title: mark("Native Services"),
    folds: true,
    items: [
      { to: "/ssh", label: mark("SSH Manager"), icon: SquareTerminal },
      { to: "/windows", label: mark("Windows Manager"), icon: AppWindow },
      { to: "/computers", label: mark("Computer Use Manager"), icon: MousePointerClick },
      { to: "/esxi", label: "VMware ESXi", icon: Server },
      { to: "/synology", label: "Synology NAS", icon: HardDrive },
      { to: "/infrastructure", label: mark("Infrastructure"), icon: Waypoints },
    ],
  },
  {
    title: mark("Tools"),
    items: [
      { to: "/tools", label: mark("Tools Explorer"), icon: Wrench },
      { to: "/playground", label: mark("MCP Playground"), icon: FlaskConical, role: "operator" },
    ],
  },
  {
    title: mark("Access"),
    items: [
      { to: "/devices", label: mark("Device Access"), icon: MonitorSmartphone },
      { to: "/endpoints", label: mark("Groups and Endpoints"), icon: RouteIcon },
      { to: "/keys", label: mark("API Keys"), icon: KeyRound },
      { to: "/users", label: mark("Users and Permissions"), icon: Users, role: "operator" },
      { to: "/connections", label: mark("Connections"), icon: Cable },
    ],
  },
  {
    title: mark("Monitoring"),
    items: [
      { to: "/analytics", label: mark("Analytics"), icon: ChartNoAxesCombined },
      { to: "/logs", label: mark("Live Logs"), icon: ScrollText },
    ],
  },
  {
    title: mark("System"),
    items: [
      { to: "/backups", label: mark("Backup and Restore"), icon: Archive, role: "admin" },
      { to: "/system", label: mark("System Updates"), icon: Activity },
      { to: "/settings", label: mark("Settings"), icon: Settings, role: "admin" },
    ],
  },
];

function Nav({ narrow, onPick }: { narrow?: boolean; onPick?: () => void }) {
  const { t, rtl } = useI18n();
  const { can } = useSession();
  const updates = useApi<any[]>("/updates").data?.length ?? 0;
  const waiting = useApi<Approval[]>(can("operator") ? "/native/approvals?pending=true" : null).data ?? [];
  const counts: Record<string, number> = { "/updates": updates, "/ssh": waiting.filter((a) => a.manager === "ssh").length, "/windows": waiting.filter((a) => a.manager === "windows").length, "/computers": waiting.filter((a) => a.manager === "computer").length, ...Object.fromEntries((["esxi", "synology", "infrastructure"] as const).map((m) => [`/${m}`, waiting.filter((a) => a.manager === m).length])) };
  const at = useLocation().pathname;
  const [folded, setFolded] = useState(() => stored("folded") === "yes");
  const fold = () => {
    setFolded(!folded);
    try {
      localStorage.setItem("folded", folded ? "no" : "yes");
    } catch {
      /* not remembered */
    }
  };
  return (
    <nav aria-label={t("Main menu")} className="flex-1 space-y-4 overflow-y-auto px-2.5 py-3">
      {pages.map((g, i) => {
        const items = g.items.filter((x) => !x.role || can(x.role));
        if (!items.length) return null;
        // The page somebody is on, and what waits for them, stay visible.
        const shut = !!g.folds && folded && !narrow;
        const shown = shut ? items.filter((x) => at.startsWith(x.to) || counts[x.to]) : items;
        return (
          <div key={i}>
            {g.title && (narrow ? <div className="mx-2 mb-2 border-t" /> : g.folds ? (
              <button type="button" aria-expanded={!folded} onClick={fold} className="flex w-full items-center justify-between rounded px-2.5 pb-1 text-xs font-medium text-muted-foreground outline-none hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring">
                {t(g.title)} <ChevronDown className={cn("size-3.5 transition-transform", folded && "-rotate-90 rtl:rotate-90")} />
              </button>
            ) : <p className="px-2.5 pb-1 text-xs font-medium text-muted-foreground">{t(g.title)}</p>)}
            <ul className="space-y-0.5">
              {shown.map((x) => {
                const link = (
                  <NavLink
                    to={x.to}
                    end={x.to === "/"}
                    onClick={onPick}
                    className={({ isActive }) =>
                      cn(
                        "relative flex h-9 items-center gap-3 rounded-lg px-2.5 text-sm outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring",
                        narrow && "justify-center px-0",
                        isActive && "bg-accent font-medium text-accent-foreground hover:bg-accent",
                      )
                    }
                  >
                    <x.icon className="size-[18px] shrink-0" strokeWidth={1.8} />
                    <span className={cn("truncate", narrow && "sr-only")}>{t(x.label)}</span>
                    {(counts[x.to] ?? 0) > 0 && (
                      <span className={cn("rounded-full bg-brand px-1.5 text-xs font-semibold text-[#3a2900]", narrow ? "absolute end-0.5 top-0.5 px-1 text-[10px]" : "ms-auto")}>{counts[x.to]}</span>
                    )}
                  </NavLink>
                );
                return (
                  <li key={x.to}>
                    {narrow ? (
                      <Tip side={rtl ? "left" : "right"} text={t(x.label)}>
                        {link}
                      </Tip>
                    ) : (
                      link
                    )}
                  </li>
                );
              })}
            </ul>
          </div>
        );
      })}
    </nav>
  );
}

/** Asks to keep a network change, at the new address, before the hub undoes it. */
function PendingNetwork() {
  const { t } = useI18n();
  const { can } = useSession();
  const q = useApi<any>(can("admin") ? "/settings" : null);
  const now = useNow();
  const { run, busy } = useAction();
  const p = q.data?.pending as { id: string; expires_at: number } | null | undefined;
  if (!p) return null;
  const left = Math.max(0, Math.ceil((p.expires_at - now) / 1000));
  return (
    <div role="alert" className="flex flex-wrap items-center gap-3 border-b bg-[var(--warning-mark)]/20 px-4 py-2.5 text-sm md:px-6">
      <span className="flex-1">{t("New network settings are being tried. Keep them? They are undone in {n} seconds.", { n: left })}</span>
      <Button size="sm" busy={busy} onClick={() => run(() => api("POST", "/network/confirm", { id: p.id }), t("The new network settings are kept"))}>
        {t("Keep settings")}
      </Button>
      <Button size="sm" variant="outline" disabled={busy} onClick={() => run(() => api("POST", "/network/cancel"), t("The old network settings are back"))}>
        {t("Undo now")}
      </Button>
    </div>
  );
}

export function Layout() {
  const { t, language, setLanguage } = useI18n();
  const { user, server_name, version } = useSession();
  const [narrow, setNarrow] = useState(() => stored("sidebar") === "narrow");
  const [mobile, setMobile] = useState(false);
  const [search, setSearch] = useState(false);
  const [theme, setTheme] = useState<Theme>(() => (stored("theme") as Theme | null) ?? "system");
  const live = useLive(true);
  const at = useLocation();
  const { run } = useAction();
  const sync = useApi<Registries>("/registries").data?.progress;

  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setSearch(true);
      }
    };
    addEventListener("keydown", key);
    return () => removeEventListener("keydown", key);
  }, []);
  const toggle = () => {
    setNarrow(!narrow);
    try {
      localStorage.setItem("sidebar", narrow ? "wide" : "narrow");
    } catch {
      /* not remembered */
    }
  };
  const themes: [Theme, string, LucideIcon][] = [
    ["light", t("Light"), Sun],
    ["dark", t("Dark"), Moon],
    ["system", t("Same as device"), Monitor],
  ];
  const brand = (small?: boolean) => (
    <Link to="/" className={cn("flex h-14 shrink-0 items-center gap-2.5 border-b px-4 outline-none focus-visible:ring-2 focus-visible:ring-ring", small && "justify-center px-0")}>
      <Logo className="size-7" />
      <span className={cn("truncate font-semibold", small && "sr-only")}>{server_name}</span>
    </Link>
  );

  return (
    <div className="flex min-h-dvh">
      <a href="#main" className="sr-only z-70 rounded-lg bg-primary px-3 py-2 text-primary-foreground focus:not-sr-only focus:fixed focus:start-3 focus:top-3">
        {t("Skip to content")}
      </a>
      <aside className={cn("sticky top-0 hidden h-dvh shrink-0 flex-col border-e bg-card transition-[width] md:flex", narrow ? "w-16" : "w-60")}>
        {brand(narrow)}
        <Nav narrow={narrow} />
        <div className={cn("flex items-center border-t p-2.5", narrow ? "justify-center" : "justify-between")}>
          {!narrow && <span className="ltr px-2 text-xs text-muted-foreground">v{version}</span>}
          <Button variant="ghost" size="icon-sm" onClick={toggle} aria-label={narrow ? t("Expand menu") : t("Collapse menu")}>
            <PanelLeft className="rtl:-scale-x-100" />
          </Button>
        </div>
      </aside>

      <D.Root open={mobile} onOpenChange={setMobile}>
        <D.Portal>
          <D.Overlay className="fixed inset-0 z-50 bg-black/45 md:hidden" />
          <D.Content className="fixed inset-y-0 start-0 z-50 flex w-72 flex-col border-e bg-card outline-none md:hidden" aria-describedby={undefined}>
            <D.Title className="sr-only">{t("Main menu")}</D.Title>
            {brand()}
            <Nav onPick={() => setMobile(false)} />
          </D.Content>
        </D.Portal>
      </D.Root>

      <div className="flex min-w-0 flex-1 flex-col">
        <header className="sticky top-0 z-30 flex h-14 items-center gap-2 border-b bg-card px-3 md:px-6">
          <Button variant="ghost" size="icon" className="md:hidden" onClick={() => setMobile(true)} aria-label={t("Open menu")}>
            <MenuIcon />
          </Button>
          <button
            type="button"
            onClick={() => setSearch(true)}
            className="flex h-9 max-w-md min-w-0 flex-1 items-center gap-2.5 rounded-lg border border-input bg-background px-3 text-sm text-muted-foreground outline-none hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
          >
            <Search className="size-4 shrink-0" />
            <span className="min-w-0 flex-1 truncate text-start">{t("Search servers, tools and the marketplace")}</span>
            <kbd className="ltr hidden rounded border bg-card px-1.5 font-mono text-[11px] sm:block">Ctrl K</kbd>
          </button>
          <div className="ms-auto flex items-center gap-1">
            {sync && (
              <Link to="/marketplace" className="hidden text-xs text-muted-foreground lg:block">
                {t("Syncing the catalog: {n} entries", { n: sync.fetched })}
              </Link>
            )}
            <Tip text={live ? t("Live: changes appear by themselves") : t("Not connected. Trying again.")}>
              <span className="grid size-9 place-items-center" role="status" aria-label={live ? t("Live: changes appear by themselves") : t("Not connected. Trying again.")}>
                <span className={cn("size-2 rounded-full", live ? "bg-[var(--good-mark)]" : "animate-pulse bg-[var(--critical-mark)]")} />
              </span>
            </Tip>
            <Button variant="ghost" size="sm" onClick={() => setLanguage(language === "ar" ? "en" : "ar")} lang={language === "ar" ? "en" : "ar"}>
              <Languages /> <span className="max-sm:sr-only">{language === "ar" ? "English" : "العربية"}</span>
            </Button>
            <Menu>
              <MenuTrigger asChild>
                <Button variant="ghost" size="icon" aria-label={t("Theme")}>
                  <SunMoon />
                </Button>
              </MenuTrigger>
              <MenuContent>
                {themes.map(([k, label, Icon]) => (
                  <MenuItem
                    key={k}
                    onSelect={() => {
                      setTheme(k);
                      applyTheme(k);
                    }}
                    className={cn(theme === k && "font-medium text-primary")}
                  >
                    <Icon /> {label}
                  </MenuItem>
                ))}
              </MenuContent>
            </Menu>
            <Menu>
              <MenuTrigger asChild>
                <Button variant="ghost" size="sm" aria-label={t("Your account")}>
                  <UserRound /> <span className="max-w-28 truncate max-sm:sr-only">{user.username}</span>
                </Button>
              </MenuTrigger>
              <MenuContent>
                <MenuLabel>{t(roleNames[user.role])}</MenuLabel>
                <MenuItem asChild>
                  <Link to="/account">
                    <UserRound /> {t("Your account")}
                  </Link>
                </MenuItem>
                <MenuSeparator />
                <MenuItem onSelect={() => run(() => api("POST", "/auth/logout"))}>
                  <LogOut className="rtl:-scale-x-100" /> {t("Sign out")}
                </MenuItem>
              </MenuContent>
            </Menu>
          </div>
        </header>
        <PendingNetwork />
        <main id="main" tabIndex={-1} className="mx-auto w-full max-w-[1400px] flex-1 p-4 outline-none md:p-6">
          <Suspense key={at.pathname} fallback={<Loading />}>
            <Outlet />
          </Suspense>
        </main>
      </div>
      <GlobalSearch open={search} onOpenChange={setSearch} />
    </div>
  );
}

export const roleNames: Record<Role, string> = { admin: mark("Administrator"), operator: mark("Operator"), viewer: mark("Viewer") };
