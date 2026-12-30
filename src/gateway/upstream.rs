//! One configured server: its connections, health and circuit breaker.
use super::{
    Shared,
    config::{Isolation, Kind, Secrets, ServerConfig, expand},
    refusal, rest, sse,
};
use crate::{
    bail,
    error::anyhow_lite::{Context, Error, Result},
    net::ssrf,
    settings::{Settings, now_ms},
};
use arc_swap::{ArcSwap, ArcSwapOption};
use dashmap::DashMap;
use rmcp::{
    ClientHandler, RoleClient, ServiceExt,
    model::*,
    service::{ClientInitializeError, ClientLifecycleMode, ClientServiceExt, NotificationContext, Peer, PeerRequestOptions, RunningService, ServiceError},
    transport::{StreamableHttpClientTransport, TokioChildProcess, streamable_http_client::StreamableHttpClientTransportConfig},
};
use serde::Serialize;
use std::{
    process::Stdio,
    sync::{
        Arc, Weak,
        atomic::{AtomicI64, AtomicU32, AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{io::AsyncBufReadExt, sync::Semaphore};
use tokio_util::sync::CancellationToken;

/// The session name that discovery uses.
const DISCOVERY: &str = "hub-discovery";

#[derive(Debug, Clone)]
pub struct ServerDef {
    pub id: String,
    pub slug: String,
    pub name: String,
    pub kind: Kind,
    pub enabled: bool,
    pub config: ServerConfig,
    pub secrets: Secrets,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Disabled,
    /// Configured as lazy and not running. The next request starts it.
    Sleeping,
    Connecting,
    Online,
    Error,
    AuthRequired,
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub state: State,
    pub since: i64,
    pub error: Option<String>,
    pub server_name: Option<String>,
    pub server_version: Option<String>,
    pub protocol: Option<String>,
    pub instructions: Option<String>,
    pub ping_ms: Option<f64>,
    pub restarts: u32,
    pub pid: Option<u32>,
}
impl Status {
    fn new(state: State) -> Self {
        Self {
            state,
            since: now_ms(),
            error: None,
            server_name: None,
            server_version: None,
            protocol: None,
            instructions: None,
            ping_ms: None,
            restarts: 0,
            pid: None,
        }
    }
}

/// Where progress for a forwarded call goes.
#[derive(Clone)]
pub struct ProgressSink {
    pub peer: Peer<rmcp::RoleServer>,
    pub token: ProgressToken,
}

/// The hub's side of a connection to a server.
#[derive(Clone)]
pub struct HubClient {
    up: Weak<Upstream>,
    progress: Arc<DashMap<ProgressToken, ProgressSink>>,
}

impl ClientHandler for HubClient {
    fn get_info(&self) -> ClientConfig {
        // No sampling, roots or elicitation: a shared connection cannot tell which client to ask.
        ClientConfig::new(ClientCapabilities::default(), Implementation::new("hkmcp-hub", env!("CARGO_PKG_VERSION")))
    }
    async fn on_progress(&self, mut p: ProgressNotificationParam, _: NotificationContext<RoleClient>) {
        // The first notification can beat the caller to registering its token.
        for _ in 0..10 {
            if let Some(s) = self.progress.get(&p.progress_token).map(|s| s.clone()) {
                p.progress_token = s.token;
                let _ = s.peer.notify_progress(p).await;
                return;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
    }
    // Still sent by servers that speak protocol versions before 2026-07-28.
    #[allow(deprecated)]
    async fn on_logging_message(&self, m: LoggingMessageNotificationParam, _: NotificationContext<RoleClient>) {
        if let Some(up) = self.up.upgrade() {
            let text = m.data.as_str().map_or_else(|| m.data.to_string(), String::from);
            tracing::info!(target: "mcp::server", server = up.def.slug, "{text}");
        }
    }
    async fn on_tool_list_changed(&self, _: NotificationContext<RoleClient>) {
        self.changed();
    }
    async fn on_prompt_list_changed(&self, _: NotificationContext<RoleClient>) {
        self.changed();
    }
    async fn on_resource_list_changed(&self, _: NotificationContext<RoleClient>) {
        self.changed();
    }
}
impl HubClient {
    fn changed(&self) {
        if let Some(up) = self.up.upgrade() {
            up.shared.request_discovery(&up.def.id);
        }
    }
}

pub enum Backend {
    Mcp {
        peer: Peer<RoleClient>,
        service: tokio::sync::Mutex<Option<RunningService<RoleClient, HubClient>>>,
        progress: Arc<DashMap<ProgressToken, ProgressSink>>,
    },
    Rest(reqwest::Client),
    /// The SSH or the Windows Manager, which run inside the hub.
    Native,
}

pub struct Conn {
    pub backend: Backend,
    pub used: AtomicI64,
    pub busy: AtomicU32,
    pid: Option<u32>,
    cancel: CancellationToken,
}
impl Conn {
    pub fn alive(&self) -> bool {
        !self.cancel.is_cancelled()
            && match &self.backend {
                Backend::Mcp { peer, .. } => !peer.is_transport_closed(),
                Backend::Rest(_) | Backend::Native => true,
            }
    }
    /// Ends the session and waits for a local process to stop.
    pub async fn close(&self) {
        self.cancel.cancel();
        if let Backend::Mcp { service, .. } = &self.backend
            && let Some(mut s) = service.lock().await.take()
        {
            let _ = s.close_with_timeout(Duration::from_secs(12)).await;
        }
    }
}

#[derive(Default)]
struct Slot {
    conn: ArcSwapOption<Conn>,
    connecting: tokio::sync::Mutex<()>,
}

pub struct Upstream {
    pub def: ServerDef,
    /// The servers behind a combined one, by short name. They connect on their own; this one only sums them up.
    parts: Vec<(String, Arc<Upstream>)>,
    /// Address of a part. Its `def.config.url` stays the address the shared sign-in is for.
    address: Option<String>,
    pub shared: Arc<Shared>,
    pub status: ArcSwap<Status>,
    pool: Vec<Slot>,
    next: AtomicUsize,
    sessions: DashMap<String, Arc<Slot>>,
    pub slots: Arc<Semaphore>,
    failures: AtomicU32,
    open_until: AtomicI64,
    pub discovered_at: AtomicI64,
    discovering: tokio::sync::Mutex<()>,
    pub retry_at: AtomicI64,
    pub retries: AtomicU32,
    pub stopped: std::sync::atomic::AtomicBool,
}

/// Why a call did not produce a result.
#[derive(Debug)]
pub enum CallError {
    /// The server answered with an error of its own.
    Server(ErrorData),
    Timeout(Duration),
    Cancelled,
    /// Not connected, or the connection broke.
    Unavailable(String),
}
impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Server(e) => write!(f, "{}", e.message),
            Self::Timeout(d) => write!(f, "timed out after {} s", d.as_secs()),
            Self::Cancelled => f.write_str("cancelled"),
            Self::Unavailable(m) => f.write_str(m),
        }
    }
}

struct BusyGuard<'a>(&'a Conn);
impl Drop for BusyGuard<'_> {
    fn drop(&mut self) {
        self.0.used.store(now_ms(), Ordering::Relaxed);
        self.0.busy.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Upstream {
    pub fn new(def: ServerDef, shared: Arc<Shared>) -> Arc<Self> {
        Self::build(def, shared, None)
    }
    fn build(mut def: ServerDef, shared: Arc<Shared>, address: Option<String>) -> Arc<Self> {
        let mut parts = vec![];
        if address.is_some() {
            def.config.services.clear();
        }
        for (name, url) in &def.config.services {
            let part = ServerDef { name: format!("{} ({name})", def.name), ..def.clone() };
            parts.push((name.clone(), Self::build(part, shared.clone(), Some(url.clone()))));
        }
        let s = shared.settings.load();
        let pool = if def.config.isolation == Isolation::Session { 1 } else { def.config.pool_size.clamp(1, 32) };
        let limit = def.config.max_concurrency.unwrap_or(s.gateway.per_server_concurrency).max(1);
        let state = match (def.enabled, def.config.lazy) {
            (false, _) => State::Disabled,
            (true, true) => State::Sleeping,
            (true, false) => State::Connecting,
        };
        Arc::new(Self {
            status: ArcSwap::from_pointee(Status::new(state)),
            pool: (0..pool).map(|_| Slot::default()).collect(),
            next: AtomicUsize::new(0),
            sessions: DashMap::new(),
            slots: Arc::new(Semaphore::new(limit as usize)),
            failures: AtomicU32::new(0),
            open_until: AtomicI64::new(0),
            discovered_at: AtomicI64::new(0),
            discovering: Default::default(),
            retry_at: AtomicI64::new(0),
            retries: AtomicU32::new(0),
            stopped: false.into(),
            parts,
            address,
            shared: shared.clone(),
            def,
        })
    }

    /// The server that has this tool, and the tool's name there.
    pub fn route(self: &Arc<Self>, tool: &str) -> Option<(Arc<Self>, String)> {
        if self.parts.is_empty() {
            return Some((self.clone(), tool.to_string()));
        }
        let (part, name) = tool.split_once('_')?;
        self.parts.iter().find(|(n, _)| n == part).map(|(_, up)| (up.clone(), name.to_string()))
    }

    /// Sums up the parts of a combined server. One that works is enough to be online; the others are named in the error.
    pub fn sum_up(&self) {
        if self.parts.is_empty() || self.stopped.load(Ordering::Relaxed) {
            return;
        }
        let all: Vec<_> = self.parts.iter().map(|(n, up)| (n, up.status.load_full())).collect();
        let order = [State::Online, State::Connecting, State::AuthRequired, State::Error, State::Sleeping, State::Disabled];
        let state = order.into_iter().find(|s| all.iter().any(|(_, x)| x.state == *s)).unwrap_or(State::Disabled);
        let errors = refusal::sum_up(all.iter().filter_map(|(n, x)| Some((n.as_str(), x.error.as_deref()?))));
        self.retry_at.store(self.parts.iter().map(|(_, up)| up.retry_at.load(Ordering::Relaxed)).max().unwrap_or(0), Ordering::Relaxed);
        self.set_state(state, (!errors.is_empty()).then_some(errors));
        if let Some(ms) = all.iter().filter_map(|(_, x)| x.ping_ms).reduce(f64::max) {
            self.set_ping(ms);
        }
    }

    pub fn call_timeout(&self, s: &Settings) -> Duration {
        Duration::from_secs(self.def.config.call_timeout_secs.unwrap_or(s.gateway.call_timeout_secs).max(1))
    }
    fn connect_timeout(&self, s: &Settings) -> Duration {
        Duration::from_secs(self.def.config.connect_timeout_secs.unwrap_or(s.gateway.connect_timeout_secs).max(1))
    }

    pub fn set_state(&self, state: State, error: Option<String>) {
        let old = self.status.load();
        if old.state == state && old.error == error {
            return;
        }
        let mut n = (**old).clone();
        if old.state != state {
            n.since = now_ms();
        }
        n.state = state;
        n.error = error.map(|e| crate::logs::redact(&e));
        if state != State::Online {
            n.pid = None;
            n.ping_ms = None;
        }
        self.status.store(Arc::new(n));
        self.shared.emit_status(&self.def.id);
    }
    pub fn set_ping(&self, ms: f64) {
        self.status.rcu(|s| {
            let mut n = (**s).clone();
            n.ping_ms = Some(ms);
            n
        });
    }

    pub fn connections(&self) -> Vec<Arc<Conn>> {
        let own = self.pool.iter().filter_map(|s| s.conn.load_full()).chain(self.sessions.iter().filter_map(|s| s.conn.load_full()));
        own.filter(|c| c.alive()).chain(self.parts.iter().flat_map(|(_, up)| up.connections())).collect()
    }

    /// A live connection for this session, connecting first if needed.
    pub async fn conn(self: &Arc<Self>, session: Option<&str>) -> Result<Arc<Conn>, CallError> {
        if !self.def.enabled || self.stopped.load(Ordering::Relaxed) {
            return Err(CallError::Unavailable(format!("{} is disabled", self.def.name)));
        }
        let own;
        let slot = match (self.def.config.isolation, session) {
            (Isolation::Session, Some(id)) => {
                own = self.sessions.entry(id.to_string()).or_default().clone();
                &*own
            }
            _ => &self.pool[self.next.fetch_add(1, Ordering::Relaxed) % self.pool.len()],
        };
        if let Some(c) = slot.conn.load_full().filter(|c| c.alive()) {
            return Ok(c);
        }
        let _one = slot.connecting.lock().await;
        if let Some(c) = slot.conn.load_full().filter(|c| c.alive()) {
            return Ok(c);
        }
        let open = self.open_until.load(Ordering::Relaxed) - now_ms();
        if open > 0 {
            let why = self.status.load().error.clone().unwrap_or_default();
            return Err(CallError::Unavailable(format!("{} failed repeatedly and is paused for {} s. Last error: {why}", self.def.name, open / 1000 + 1)));
        }
        let had = slot.conn.swap(None).is_some();
        if self.status.load().state != State::Online {
            self.set_state(State::Connecting, None);
        }
        let s = self.shared.settings.load_full();
        let limit = self.connect_timeout(&s);
        let result = match tokio::time::timeout(limit, self.connect(&s)).await {
            Ok(r) => r,
            Err(_) => Err((State::Error, Error::msg(format!("no answer within {} s", limit.as_secs())))),
        };
        match result {
            Ok((conn, info)) => {
                // Removed or restarted while connecting.
                if self.stopped.load(Ordering::Relaxed) {
                    conn.close().await;
                    return Err(CallError::Unavailable(format!("{} was stopped", self.def.name)));
                }
                let conn = Arc::new(conn);
                slot.conn.store(Some(conn.clone()));
                self.failures.store(0, Ordering::Relaxed);
                self.retries.store(0, Ordering::Relaxed);
                self.retry_at.store(0, Ordering::Relaxed);
                self.status.rcu(|old| {
                    let mut n = Status::new(State::Online);
                    n.restarts = old.restarts + u32::from(had);
                    n.pid = conn.pid;
                    if let Some(i) = &info {
                        n.server_name = i.server_info.as_ref().map(|s| s.name.clone());
                        n.server_version = i.server_info.as_ref().map(|s| s.version.clone());
                        n.protocol = Some(i.protocol_version.to_string());
                        n.instructions = i.instructions.clone();
                    }
                    n
                });
                self.shared.emit_status(&self.def.id);
                tracing::info!(target: "mcp::gateway", server = self.def.slug, "connected");
                // Discovery connects too, and need not ask for itself again.
                if session != Some(DISCOVERY) && now_ms() - self.discovered_at.load(Ordering::Relaxed) > (s.gateway.cache_secs * 1000) as i64 {
                    self.shared.request_discovery(&self.def.id);
                }
                Ok(conn)
            }
            Err((state, e)) => {
                let e = self.explain(&e);
                self.record_failure(&s);
                let n = self.retries.fetch_add(1, Ordering::Relaxed).min(6);
                self.retry_at.store(now_ms() + (5000i64 << n).min(300_000), Ordering::Relaxed);
                tracing::warn!(target: "mcp::gateway", server = self.def.slug, "connection failed: {e}");
                self.set_state(state, Some(e.clone()));
                Err(CallError::Unavailable(format!("cannot connect to {}: {}", self.def.name, crate::logs::redact(&e))))
            }
        }
    }

    fn record_failure(&self, s: &Settings) {
        if self.failures.fetch_add(1, Ordering::Relaxed) + 1 >= s.gateway.breaker_threshold {
            self.failures.store(0, Ordering::Relaxed);
            self.open_until.store(now_ms() + (s.gateway.breaker_cooldown_secs * 1000) as i64, Ordering::Relaxed);
        }
    }
    pub fn reset_breaker(&self) {
        self.parts.iter().for_each(|(_, up)| up.reset_breaker());
        self.open_until.store(0, Ordering::Relaxed);
        self.failures.store(0, Ordering::Relaxed);
        self.retry_at.store(0, Ordering::Relaxed);
        self.retries.store(0, Ordering::Relaxed);
    }

    async fn connect(self: &Arc<Self>, s: &Settings) -> Result<(Conn, Option<Arc<ServerPeerInfo>>), (State, Error)> {
        let fail = |e: Error| (State::Error, e);
        if self.def.kind == Kind::Native {
            let backend = Backend::Native;
            return Ok((Conn { backend, used: AtomicI64::new(now_ms()), busy: AtomicU32::new(0), pid: None, cancel: CancellationToken::new() }, None));
        }
        // Checked again here: an administrator may have tightened the rules since it was saved.
        super::config::validate(self.def.kind, &self.def.config, &self.def.secrets, s).map_err(fail)?;
        let cfg = &self.def.config;
        let conn = |backend, pid| Conn { backend, used: AtomicI64::new(now_ms()), busy: AtomicU32::new(0), pid, cancel: CancellationToken::new() };
        if self.def.kind == Kind::Rest {
            return Ok((conn(Backend::Rest(self.http(s).map_err(fail)?), None), None));
        }
        let progress = Arc::new(DashMap::new());
        let client = HubClient { up: Arc::downgrade(self), progress: progress.clone() };
        let (service, pid) = match self.start(client.clone(), s, None).await {
            Ok(x) => x,
            Err((State::AuthRequired, e)) => return Err((State::AuthRequired, e)),
            // Servers that only speak the 2026-07-28 lifecycle refuse "initialize".
            Err((_, first)) => {
                match self.start(client, s, Some(ClientLifecycleMode::Discover { preferred_versions: vec![ProtocolVersion::V_2026_07_28] })).await {
                    Ok(x) => x,
                    Err((State::AuthRequired, e)) => return Err((State::AuthRequired, e)),
                    Err(_) => return Err((State::Error, first)),
                }
            }
        };
        let info = service.peer().peer_info();
        let _ = cfg;
        Ok((conn(Backend::Mcp { peer: service.peer().clone(), service: tokio::sync::Mutex::new(Some(service)), progress }, pid), info))
    }

    fn http(&self, s: &Settings) -> Result<reqwest::Client> {
        ssrf::client(super::policy(&self.def.config, s), ssrf::Redirects::SameOrigin, Duration::from_secs(15))
    }

    fn headers(&self) -> Result<http::HeaderMap> {
        let mut m = http::HeaderMap::new();
        for (k, v) in self.def.config.headers.iter().chain(&self.def.secrets.headers) {
            let mut v = http::HeaderValue::from_str(&expand(v, &self.def.config, &self.def.secrets)?)?;
            v.set_sensitive(true);
            m.insert(http::HeaderName::try_from(k.as_str())?, v);
        }
        Ok(m)
    }

    async fn start(
        self: &Arc<Self>,
        client: HubClient,
        s: &Settings,
        mode: Option<ClientLifecycleMode>,
    ) -> Result<(RunningService<RoleClient, HubClient>, Option<u32>), (State, Error)> {
        let fail = |e: Error| (State::Error, e);
        let mode = mode.unwrap_or(ClientLifecycleMode::Initialize);
        let classify = |e: ClientInitializeError| {
            if e.is_authorization_required() { (State::AuthRequired, Error::msg("the server asks for authorization")) } else { (State::Error, e.into()) }
        };
        match self.def.kind {
            Kind::Stdio => {
                let (proc, stderr) = self.spawn(s).map_err(fail)?;
                let pid = proc.id();
                let tail = Arc::new(std::sync::Mutex::new(std::collections::VecDeque::<String>::new()));
                if let Some(err) = stderr {
                    let (slug, tail) = (self.def.slug.clone(), tail.clone());
                    tokio::spawn(async move {
                        let mut lines = tokio::io::BufReader::new(err).lines();
                        while let Ok(Some(l)) = lines.next_line().await {
                            let l: String = l.chars().take(2000).collect();
                            tracing::info!(target: "mcp::stderr", server = slug, "{l}");
                            let mut t = tail.lock().unwrap();
                            if t.len() == 5 {
                                t.pop_front();
                            }
                            t.push_back(l);
                        }
                    });
                }
                match client.serve_with_lifecycle(proc, mode).await {
                    Ok(r) => Ok((r, pid)),
                    Err(e) => {
                        // The process usually explains itself on stderr. Give that a moment to arrive.
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        let t = tail.lock().unwrap().iter().cloned().collect::<Vec<_>>().join(" | ");
                        let e = Error::from(e);
                        Err((State::Error, if t.is_empty() { e } else { Error::msg(format!("{e}. Output: {t}")) }))
                    }
                }
            }
            Kind::Http | Kind::Sse => {
                let url = self.address.as_ref().unwrap_or(&self.def.config.url);
                let url = expand(url, &self.def.config, &self.def.secrets).map_err(fail)?;
                let parsed = url::Url::parse(&url).map_err(|e| fail(e.into()))?;
                super::policy(&self.def.config, s).check_url_resolved(&parsed).await.map_err(fail)?;
                let http = self.http(s).map_err(fail)?;
                let headers = self.headers().map_err(fail)?;
                if self.def.kind == Kind::Sse {
                    let mut headers = headers;
                    if self.def.config.oauth {
                        let t = self.shared.oauth.manager(&self.def, s).await.map_err(|e| (State::AuthRequired, e))?;
                        let t = t.get_access_token().await.map_err(|e| (State::AuthRequired, e.into()))?;
                        headers
                            .insert(http::header::AUTHORIZATION, format!("Bearer {t}").parse().map_err(|e: http::header::InvalidHeaderValue| fail(e.into()))?);
                    }
                    let t = sse::connect(http, parsed, headers, self.connect_timeout(s)).await.map_err(fail)?;
                    return client.serve(t).await.map(|r| (r, None)).map_err(classify);
                }
                let conf = StreamableHttpClientTransportConfig::with_uri(url)
                    .custom_headers(headers.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
                    .max_concurrent_requests(256)
                    .reinit_on_expired_session(true);
                let r = if self.def.config.oauth {
                    let m = self.shared.oauth.manager(&self.def, s).await.map_err(|e| (State::AuthRequired, e))?;
                    let c = rmcp::transport::AuthClient::new(http, m);
                    client.serve_with_lifecycle(StreamableHttpClientTransport::with_client(c, conf), mode).await
                } else {
                    client.serve_with_lifecycle(StreamableHttpClientTransport::with_client(http, conf), mode).await
                };
                r.map(|r| (r, None)).map_err(classify)
            }
            Kind::Rest | Kind::Native => unreachable!("these have no MCP session"),
        }
    }

    fn spawn(&self, s: &Settings) -> Result<(TokioChildProcess, Option<tokio::process::ChildStderr>)> {
        let cfg = &self.def.config;
        super::config::check_command(&cfg.command, s)?;
        let path = which::which(&cfg.command).context(format!("{} was not found on this machine", cfg.command))?;
        let dir = self.shared.data_dir.join("servers").join(&self.def.slug);
        std::fs::create_dir_all(&dir)?;
        let mut cmd = tokio::process::Command::new(path);
        // A clean environment: the hub's own variables (such as its master key) never reach a server.
        cmd.env_clear().current_dir(&dir);
        const PASS: &[&str] = &[
            "PATH",
            "HOME",
            "USER",
            "LOGNAME",
            "LANG",
            "LC_ALL",
            "TZ",
            "TMPDIR",
            "SHELL",
            "SSL_CERT_FILE",
            "SSL_CERT_DIR",
            "NODE_EXTRA_CA_CERTS",
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "NO_PROXY",
            "http_proxy",
            "https_proxy",
            "no_proxy",
            "DOCKER_HOST",
            "DOCKER_CONFIG",
            "XDG_RUNTIME_DIR",
            "SYSTEMROOT",
            "SYSTEMDRIVE",
            "WINDIR",
            "COMSPEC",
            "PATHEXT",
            "TEMP",
            "TMP",
            "APPDATA",
            "LOCALAPPDATA",
            "PROGRAMDATA",
            "PROGRAMFILES",
            "PROGRAMFILES(X86)",
            "USERPROFILE",
            "HOMEDRIVE",
            "HOMEPATH",
            "USERNAME",
            "NUMBER_OF_PROCESSORS",
            "PROCESSOR_ARCHITECTURE",
            "OS",
            "npm_config_cache",
            "npm_config_registry",
            "UV_CACHE_DIR",
            "UV_INDEX_URL",
            "UV_TOOL_DIR",
            "UV_PYTHON_INSTALL_DIR",
            "UV_PYTHON",
            "UV_NATIVE_TLS",
        ];
        for k in PASS {
            if let Some(v) = std::env::var_os(k) {
                cmd.env(k, v);
            }
        }
        // As a service the hub's home is its data folder, which servers may not see. They share one next to it,
        // so that npm and uv keep their downloads.
        let home = self.shared.data_dir.join("home");
        if std::env::var_os("HOME").is_some_and(|h| std::path::Path::new(&h) == self.shared.data_dir) {
            std::fs::create_dir_all(&home)?;
            cmd.env("HOME", &home);
        }
        for (k, v) in cfg.env.iter().chain(&self.def.secrets.env) {
            cmd.env(k, expand_env(v, cfg, &self.def.secrets)?);
        }
        for a in &cfg.args {
            cmd.arg(expand(a, cfg, &self.def.secrets)?);
        }
        #[cfg(target_os = "linux")]
        let mut rules = Some(super::sandbox::rules(&self.shared.data_dir, &[&dir, &home])?);
        #[cfg(target_os = "linux")]
        // SAFETY: only async-signal-safe system calls run between fork and exec.
        unsafe {
            cmd.pre_exec(move || {
                // setuid programs cannot regain privileges, and a crash leaves no core file with secrets.
                libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0);
                let none = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
                libc::setrlimit(libc::RLIMIT_CORE, &none);
                if let Some(r) = rules.take() {
                    r.restrict_self().map_err(std::io::Error::other)?;
                }
                Ok(())
            });
        }
        TokioChildProcess::builder(cmd).stderr(Stdio::piped()).spawn().context(format!("cannot start {}", cfg.command))
    }

    /// Sends one request and waits for its answer, honouring the timeout and cancellation.
    pub async fn request(
        self: &Arc<Self>,
        conn: &Arc<Conn>,
        req: ClientRequest,
        timeout: Duration,
        ct: &CancellationToken,
        sink: Option<ProgressSink>,
    ) -> Result<ServerResult, CallError> {
        let Backend::Mcp { peer, progress, .. } = &conn.backend else {
            return Err(CallError::Unavailable("not an MCP connection".into()));
        };
        conn.busy.fetch_add(1, Ordering::Relaxed);
        let _busy = BusyGuard(conn);
        let mut opts = PeerRequestOptions::with_timeout(timeout);
        if sink.is_some() {
            // A tool that keeps reporting progress is working, so let it run up to ten times longer.
            opts = opts.reset_timeout_on_progress().with_max_total_timeout(timeout * 10);
        }
        let handle = peer.send_cancellable_request(req, opts).await.map_err(|e| self.classify(conn, e, timeout))?;
        let (token, id) = (handle.progress_token.clone(), handle.id.clone());
        if let Some(s) = sink {
            progress.insert(token.clone(), s);
        }
        let r = tokio::select! {
            r = handle.await_response() => r.map_err(|e| self.classify(conn, e, timeout)),
            () = ct.cancelled() => {
                let n = CancelledNotificationParam::new(Some(id), Some("cancelled by the client".into()));
                let _ = tokio::time::timeout(Duration::from_secs(1), peer.notify_cancelled(n)).await;
                Err(CallError::Cancelled)
            }
        };
        progress.remove(&token);
        if r.is_ok() {
            self.failures.store(0, Ordering::Relaxed);
        }
        r
    }

    fn classify(&self, conn: &Conn, e: ServiceError, timeout: Duration) -> CallError {
        if e.is_authorization_required() {
            self.set_state(State::AuthRequired, Some("the server asks for authorization".into()));
            conn.cancel.cancel();
            return CallError::Unavailable(format!("{} needs to be authorized again", self.def.name));
        }
        match e {
            ServiceError::McpError(e) => CallError::Server(e),
            ServiceError::Timeout { .. } => CallError::Timeout(timeout),
            ServiceError::Cancelled { .. } => CallError::Cancelled,
            e => {
                self.record_failure(&self.shared.settings.load());
                if !matches!(e, ServiceError::ResponseTooLarge { .. } | ServiceError::ResponseDecode { .. } | ServiceError::UnexpectedResponse) {
                    // The next request reconnects.
                    conn.cancel.cancel();
                }
                CallError::Unavailable(format!("the connection to {} failed: {}", self.def.name, crate::logs::redact(&self.explain(&Error::from(e)))))
            }
        }
    }

    /// An error in words that fit on a page.
    fn explain(&self, e: &Error) -> String {
        refusal::explain(&e.to_string(), &self.def.config.url, &self.def.config.oauth_client_id)
    }

    pub async fn rest_call(
        self: &Arc<Self>,
        conn: &Arc<Conn>,
        name: &str,
        args: JsonObject,
        timeout: Duration,
        ct: &CancellationToken,
    ) -> Result<CallToolResult, CallError> {
        let Backend::Rest(http) = &conn.backend else {
            return Err(CallError::Unavailable("not a REST connection".into()));
        };
        conn.busy.fetch_add(1, Ordering::Relaxed);
        let _busy = BusyGuard(conn);
        tokio::select! {
            r = rest::call(http, &self.def.config, &self.def.secrets, name, args, timeout) => r.map_err(|e| CallError::Unavailable(crate::logs::redact(&e.to_string()))),
            () = ct.cancelled() => Err(CallError::Cancelled),
        }
    }

    /// Closes connections nobody used for `idle`. Returns how many were closed.
    pub async fn close_idle(&self, idle: Duration) -> usize {
        if !self.parts.is_empty() {
            let n = futures::future::join_all(self.parts.iter().map(|(_, up)| Box::pin(up.close_idle(idle)))).await.into_iter().sum();
            if n > 0 {
                self.sum_up();
            }
            return n;
        }
        let cutoff = now_ms() - idle.as_millis() as i64;
        let stale = |c: &Arc<Conn>| c.busy.load(Ordering::Relaxed) == 0 && c.used.load(Ordering::Relaxed) < cutoff;
        let mut closed = 0;
        let keys: Vec<String> = self.sessions.iter().filter(|e| e.conn.load_full().is_none_or(|c| stale(&c) || !c.alive())).map(|e| e.key().clone()).collect();
        for k in keys {
            if let Some((_, slot)) = self.sessions.remove(&k)
                && let Some(c) = slot.conn.swap(None)
            {
                c.close().await;
                closed += 1;
            }
        }
        if self.def.config.lazy {
            for slot in &self.pool {
                if slot.conn.load_full().is_some_and(|c| stale(&c))
                    && let Some(c) = slot.conn.swap(None)
                {
                    c.close().await;
                    closed += 1;
                }
            }
            if closed > 0 && self.connections().is_empty() {
                self.set_state(State::Sleeping, None);
                tracing::info!(target: "mcp::gateway", server = self.def.slug, "stopped after being idle");
            }
        }
        closed
    }

    pub async fn close_session(&self, session: &str) {
        for (_, up) in &self.parts {
            Box::pin(up.close_session(session)).await;
        }
        if let Some((_, slot)) = self.sessions.remove(session)
            && let Some(c) = slot.conn.swap(None)
        {
            c.close().await;
        }
    }

    pub async fn stop(&self) {
        self.stopped.store(true, Ordering::Relaxed);
        let all: Vec<_> = self.pool.iter().filter_map(|s| s.conn.swap(None)).chain(self.sessions.iter().filter_map(|s| s.conn.swap(None))).collect();
        self.sessions.clear();
        futures::future::join_all(all.iter().map(|c| c.close())).await;
        futures::future::join_all(self.parts.iter().map(|(_, up)| Box::pin(up.stop()))).await;
    }
}

fn expand_env(v: &str, cfg: &ServerConfig, secrets: &Secrets) -> Result<String> {
    // Values often hold JSON, so only known placeholders are replaced and other braces stay as they are.
    match expand(v, cfg, secrets) {
        Ok(v) => Ok(v),
        Err(_) => Ok(v.to_string()),
    }
}

/// Runs discovery on a fresh connection and returns everything the server offers.
pub struct Discovered {
    pub tools: Vec<Tool>,
    pub prompts: Vec<Prompt>,
    pub resources: Vec<Resource>,
    pub templates: Vec<ResourceTemplate>,
    /// Parts of a combined server that did not answer. Their tools stay as they are known.
    pub missing: Vec<String>,
}

impl Upstream {
    /// Asks every part. Prompts and resources are left out: their names and addresses belong to one server.
    async fn discover_parts(&self) -> Result<Discovered> {
        let all = futures::future::join_all(self.parts.iter().map(|(_, up)| Box::pin(up.discover()))).await;
        let mut d = Discovered { tools: vec![], prompts: vec![], resources: vec![], templates: vec![], missing: vec![] };
        for ((name, up), r) in self.parts.iter().zip(all) {
            let st = up.status.load_full();
            match r {
                Ok(x) => {
                    d.tools.extend(x.tools.into_iter().map(|mut t| {
                        t.name = format!("{name}_{}", t.name).into();
                        t
                    }));
                    up.set_state(st.state, None);
                }
                Err(e) => {
                    if st.error.is_none() {
                        up.set_state(st.state, Some(e.to_string()));
                    }
                    d.missing.push(name.clone());
                }
            }
        }
        self.sum_up();
        self.discovered_at.store(now_ms(), Ordering::Relaxed);
        if d.missing.len() == self.parts.len() {
            bail!("{}", self.status.load().error.clone().unwrap_or_default());
        }
        Ok(d)
    }

    pub async fn discover(self: &Arc<Self>) -> Result<Discovered> {
        if !self.parts.is_empty() {
            return self.discover_parts().await;
        }
        // Two at once would close each other's connection when the server refuses.
        let _one = match self.discovering.try_lock() {
            Ok(l) => l,
            Err(_) => {
                let l = self.discovering.lock().await;
                let st = self.status.load();
                if let (State::Error, Some(e)) = (st.state, &st.error) {
                    bail!("{e}");
                }
                l
            }
        };
        let conn = match self.conn(Some(DISCOVERY)).await {
            Ok(c) => c,
            Err(e) => bail!("{e}"),
        };
        let Backend::Mcp { peer, .. } = &conn.backend else {
            let native = crate::native::Manager::of_server(&self.def.id);
            return Ok(Discovered {
                tools: match native {
                    None if self.def.id == crate::computer::SERVER_ID => crate::computer::tools::all(self.shared.settings.load().computer.advanced_tools),
                    Some(m) => crate::native::ops::OPS.iter().filter(|o| o.manager == m).map(|o| o.tool()).collect(),
                    None => self.def.config.operations.iter().map(rest::tool).collect(),
                },
                prompts: vec![],
                resources: vec![],
                templates: vec![],
                missing: vec![],
            });
        };
        let caps = peer.peer_info().map(|i| i.capabilities.clone()).unwrap_or_default();
        let limit = Duration::from_secs(60);
        let r = tokio::time::timeout(limit, async {
            let mut d = Discovered { tools: vec![], prompts: vec![], resources: vec![], templates: vec![], missing: vec![] };
            if caps.tools.is_some() {
                d.tools = peer.list_all_tools_with_max_pages(200).await?.items;
            }
            if caps.prompts.is_some() {
                d.prompts = peer.list_all_prompts_with_max_pages(200).await.map(|l| l.items).unwrap_or_default();
            }
            if caps.resources.is_some() {
                d.resources = peer.list_all_resources_with_max_pages(200).await.map(|l| l.items).unwrap_or_default();
                d.templates = peer.list_all_resource_templates_with_max_pages(200).await.map(|l| l.items).unwrap_or_default();
            }
            Ok::<_, ServiceError>(d)
        })
        .await;
        match r {
            Ok(Ok(d)) => {
                self.discovered_at.store(now_ms(), Ordering::Relaxed);
                Ok(d)
            }
            Ok(Err(e)) => {
                let refused = refusal::is_refusal(&e.to_string());
                let e = self.explain(&e.into());
                if refused {
                    // Some servers greet everyone and check the account only here, so being connected means nothing.
                    conn.close().await;
                    self.set_state(State::Error, Some(e.clone()));
                    self.retry_at.store(now_ms() + 60_000, Ordering::Relaxed);
                }
                bail!("the tools could not be read: {e}")
            }
            Err(_) => bail!("tool discovery took longer than {} s", limit.as_secs()),
        }
    }

    /// Checks one connection. A failed check drops it so the next request reconnects.
    pub async fn check(self: &Arc<Self>) {
        if !self.parts.is_empty() {
            futures::future::join_all(self.parts.iter().map(|(_, up)| Box::pin(up.check()))).await;
            self.sum_up();
            return;
        }
        for conn in self.connections() {
            let Backend::Mcp { peer, .. } = &conn.backend else { continue };
            // 2026-07-28 removed ping, so ask for the server's description instead.
            let modern = peer.peer_info().is_some_and(|i| i.protocol_version.as_str() >= ProtocolVersion::V_2026_07_28.as_str());
            let req = if modern { ClientRequest::ListToolsRequest(Default::default()) } else { ClientRequest::PingRequest(Default::default()) };
            let t = std::time::Instant::now();
            let h = peer.send_cancellable_request(req, PeerRequestOptions::with_timeout(Duration::from_secs(15))).await;
            let r = match h {
                Ok(h) => h.await_response().await,
                Err(e) => Err(e),
            };
            match r {
                Ok(_) | Err(ServiceError::McpError(_)) => self.set_ping(t.elapsed().as_secs_f64() * 1000.0),
                // Busy servers may answer late; do not kill work in progress.
                Err(ServiceError::Timeout { .. }) if conn.busy.load(Ordering::Relaxed) > 0 => {}
                Err(e) => {
                    let e = self.explain(&e.into());
                    tracing::warn!(target: "mcp::gateway", server = self.def.slug, "health check failed: {e}");
                    conn.close().await;
                    if self.connections().is_empty() {
                        self.set_state(State::Error, Some(format!("health check failed: {e}")));
                    }
                }
            }
        }
    }
}
