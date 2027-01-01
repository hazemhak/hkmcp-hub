import { Direction } from "radix-ui";
import { lazy, Suspense, useEffect } from "react";
import { Navigate, Route, Routes, useLocation } from "react-router";
import { Toaster } from "sonner";
import { ConfirmProvider, Loading, Notice } from "./components/common";
import { Layout } from "./components/layout";
import { Button } from "./components/ui/button";
import { TooltipProvider } from "./components/ui/controls";
import { type AuthState, setCsrf, useApi } from "./lib/api";
import { applyTheme, I18nProvider, stored, useI18n } from "./lib/i18n";
import { SessionContext, useSession } from "./lib/session";
import { Consent } from "./pages/consent";
import { Login, Setup } from "./pages/login";
import { Overview } from "./pages/overview";

const page = <K extends string>(load: () => Promise<Record<K, React.ComponentType>>, name: K) => lazy(() => load().then((m) => ({ default: m[name] })));
const Tailscale = page(() => import("./pages/tailscale"), "Tailscale");
const Tunnel = page(() => import("./pages/tunnel"), "Tunnel");
const Marketplace = page(() => import("./pages/marketplace"), "Marketplace");
const Library = page(() => import("./pages/library"), "Library");
const Servers = page(() => import("./pages/servers"), "Servers");
const ServerPage = page(() => import("./pages/server"), "ServerPage");
const Installed = page(() => import("./pages/installed"), "Installed");
const Updates = page(() => import("./pages/updates"), "Updates");
const Tools = page(() => import("./pages/tools"), "Tools");
const Playground = page(() => import("./pages/playground"), "Playground");
const Groups = page(() => import("./pages/groups"), "Groups");
const Keys = page(() => import("./pages/keys"), "Keys");
const Users = page(() => import("./pages/users"), "Users");
const Connections = page(() => import("./pages/connections"), "Connections");
const SshManager = page(() => import("./pages/native"), "SshManager");
const SshServer = page(() => import("./pages/native"), "SshServer");
const WindowsManager = page(() => import("./pages/native"), "WindowsManager");
const WindowsComputer = page(() => import("./pages/native"), "WindowsComputer");
const EsxiManager = page(() => import("./pages/native"), "EsxiManager");
const EsxiHost = page(() => import("./pages/native"), "EsxiHost");
const MachineScreen = page(() => import("./components/native/machine-screen"), "MachineScreen");
const SynologyManager = page(() => import("./pages/native"), "SynologyManager");
const SynologyNas = page(() => import("./pages/native"), "SynologyNas");
const Infrastructure = page(() => import("./pages/infrastructure"), "Infrastructure");
const Devices = page(() => import("./pages/devices"), "Devices");
const ComputerUse = page(() => import("./pages/computers"), "ComputerUse");
const Analytics = page(() => import("./pages/analytics"), "Analytics");
const Logs = page(() => import("./pages/logs"), "Logs");
const Backups = page(() => import("./pages/backups"), "Backups");
const System = page(() => import("./pages/system"), "System");
const Settings = page(() => import("./pages/settings"), "Settings");
const Account = page(() => import("./pages/account"), "Account");

function Only({ role, children }: { role: "admin" | "operator"; children: React.ReactNode }) {
  const { can } = useSession();
  const { t } = useI18n();
  return can(role) ? children : <Notice tone="warning">{t("Your role cannot open this page. Ask an administrator.")}</Notice>;
}

function Signed({ state }: { state: AuthState }) {
  return (
    <SessionContext.Provider value={state}>
      <Routes>
        <Route path="/consent" element={<Consent />} />
        <Route element={<Layout />}>
          <Route index element={<Overview />} />
          <Route path="/tailscale" element={<Only role="admin"><Tailscale /></Only>} />
          <Route path="/cloudflare" element={<Only role="admin"><Tunnel /></Only>} />
          <Route path="/marketplace" element={<Marketplace />} />
          <Route path="/library" element={<Library />} />
          <Route path="/servers" element={<Servers />} />
          <Route path="/servers/:id" element={<ServerPage />} />
          <Route path="/installed" element={<Installed />} />
          <Route path="/updates" element={<Updates />} />
          <Route path="/tools" element={<Tools />} />
          <Route path="/playground" element={<Only role="operator"><Playground /></Only>} />
          <Route path="/endpoints" element={<Groups />} />
          <Route path="/keys" element={<Keys />} />
          <Route path="/users" element={<Only role="operator"><Users /></Only>} />
          <Route path="/connections" element={<Connections />} />
          <Route path="/ssh" element={<SshManager />} />
          <Route path="/ssh/:id" element={<SshServer />} />
          <Route path="/windows" element={<WindowsManager />} />
          <Route path="/windows/:id" element={<WindowsComputer />} />
          <Route path="/esxi" element={<EsxiManager />} />
          <Route path="/esxi/:id" element={<EsxiHost />} />
          <Route path="/esxi/:id/screen/:vm" element={<Only role="admin"><MachineScreen /></Only>} />
          <Route path="/synology" element={<SynologyManager />} />
          <Route path="/synology/:id" element={<SynologyNas />} />
          <Route path="/infrastructure" element={<Infrastructure />} />
          <Route path="/devices" element={<Devices />} />
          <Route path="/computers" element={<ComputerUse />} />
          <Route path="/computers/live/:id" element={<ComputerUse />} />
          <Route path="/analytics" element={<Analytics />} />
          <Route path="/logs" element={<Logs />} />
          <Route path="/backups" element={<Only role="admin"><Backups /></Only>} />
          <Route path="/system" element={<System />} />
          <Route path="/settings" element={<Only role="admin"><Settings /></Only>} />
          <Route path="/account" element={<Account />} />
          <Route path="*" element={<Navigate to="/" replace />} />
        </Route>
      </Routes>
    </SessionContext.Provider>
  );
}

function Gate({ state }: { state: AuthState }) {
  const at = useLocation();
  if (state.needs_setup) return <Setup />;
  if (!state.user) return <Login name={state.server_name} back={at.pathname === "/setup" ? "/" : at.pathname + at.search} />;
  if (at.pathname === "/setup") return <Navigate to="/" replace />;
  // A new user starts with fresh pages, never with what the last one had open.
  return <Signed key={state.user.id} state={state} />;
}

function Providers({ state, children }: { state?: AuthState; children: React.ReactNode }) {
  const { language } = useI18n();
  useEffect(() => {
    if (state && !stored("theme")) applyTheme(state.theme, false);
    if (state) document.title = state.server_name;
  }, [state]);
  return (
    <Direction.Provider dir={language === "ar" ? "rtl" : "ltr"}>
      <TooltipProvider delayDuration={300}>
        {/* Texts are looked up while rendering, so a new language renders everything again. */}
        <ConfirmProvider key={language}>{children}</ConfirmProvider>
        <Toaster dir={language === "ar" ? "rtl" : "ltr"} position="bottom-right" toastOptions={{ classNames: { toast: "bg-popover! text-foreground! border-border! font-sans!" } }} richColors closeButton />
      </TooltipProvider>
    </Direction.Provider>
  );
}

export function App() {
  const q = useApi<AuthState>("/auth/state");
  const state = q.data;
  if (state) setCsrf(state.csrf);
  return (
    <I18nProvider fallback={state?.language ?? "en"}>
      <Providers state={state}>
        <Suspense fallback={<Loading />}>{state ? <Gate state={state} /> : q.error ? <Offline text={q.error.message} retry={() => q.refetch()} /> : <Loading />}</Suspense>
      </Providers>
    </I18nProvider>
  );
}

function Offline({ text, retry }: { text: string; retry: () => void }) {
  const { t } = useI18n();
  return (
    <main className="mx-auto max-w-md space-y-4 p-6 pt-24">
      <Notice tone="bad">{text}</Notice>
      <Button onClick={retry}>{t("Try again")}</Button>
    </main>
  );
}
