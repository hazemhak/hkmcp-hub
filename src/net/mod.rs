//! Listeners, request screening and safe network changes.
pub mod ssrf;
pub mod tls;

use crate::{
    app::Hub,
    auth::oauth,
    bail,
    error::{
        ApiError,
        anyhow_lite::{Context, Error, Result},
    },
    gateway::server::{Caller, HubServer},
    settings::{Network, Tls, now_ms},
};
use axum::{
    Router,
    body::Body,
    extract::{ConnectInfo, Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager};
use serde::Serialize;
use std::{
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::Duration,
};

/// What a listener serves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Serves {
    Both,
    Dashboard,
    Mcp,
}

/// The listener a request came through.
#[derive(Debug, Clone, Copy)]
pub struct Via {
    pub serves: Serves,
    pub tls: bool,
    pub addr: SocketAddr,
}

/// Facts about the request after trusted proxies are taken into account.
#[derive(Debug, Clone)]
pub struct ClientInfo {
    pub ip: IpAddr,
    pub https: bool,
    pub host: String,
}

impl ClientInfo {
    /// The address clients use to reach this hub.
    pub fn base_url(&self, n: &Network) -> String {
        if !n.public_url.is_empty() {
            return n.public_url.trim_end_matches('/').to_string();
        }
        format!("{}://{}", if self.https { "https" } else { "http" }, self.host)
    }
    /// The same, for the listener that serves the dashboard or the MCP endpoints.
    pub fn url_for(&self, n: &Network, mcp: bool) -> String {
        let base = self.base_url(n);
        if n.mcp_port == 0 || !n.public_url.is_empty() {
            return base;
        }
        match url::Url::parse(&base) {
            Ok(mut u) => {
                let _ = u.set_port(Some(if mcp { n.mcp_port } else { n.port }));
                u.as_str().trim_end_matches('/').to_string()
            }
            Err(_) => base,
        }
    }
}

fn valid_host(h: &str) -> bool {
    !h.is_empty() && h.len() < 256 && h.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']' | '_'))
}

fn client_info(peer: IpAddr, tls: bool, h: &HeaderMap, hub: &Hub) -> ClientInfo {
    let get = |n: &str| h.get(n).and_then(|v| v.to_str().ok());
    let mut c = ClientInfo { ip: ssrf::canonical(peer), https: tls, host: get("host").filter(|h| valid_host(h)).unwrap_or("localhost").to_string() };
    let trusted = hub.settings.load().trusted_proxies();
    if !trusted.iter().any(|n| n.contains(&c.ip)) {
        return c;
    }
    // Walk from the right: the first address that is not one of our proxies is the client.
    let chain: Vec<IpAddr> = h
        .get_all("x-forwarded-for")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .filter_map(|v| v.trim().parse().ok())
        .map(ssrf::canonical)
        .collect();
    for ip in chain.iter().rev() {
        c.ip = *ip;
        if !trusted.iter().any(|n| n.contains(ip)) {
            break;
        }
    }
    if let Some(p) = get("x-forwarded-proto") {
        c.https = p.split(',').next_back().is_some_and(|p| p.trim().eq_ignore_ascii_case("https"));
    }
    if let Some(host) = get("x-forwarded-host").and_then(|h| h.split(',').next_back()).map(str::trim).filter(|h| valid_host(h)) {
        c.host = host.to_string();
    }
    c
}

/// Runs before everything else on every listener.
async fn screen(State(hub): State<Arc<Hub>>, mut req: Request, next: Next) -> Response {
    let peer = req.extensions().get::<ConnectInfo<SocketAddr>>().map_or(IpAddr::from([0, 0, 0, 0]), |c| c.0.ip());
    let (serves, tls) = req.extensions().get::<Via>().map_or((Serves::Both, false), |v| (v.serves, v.tls));
    let info = client_info(peer, tls, req.headers(), &hub);
    let s = hub.settings.load_full();
    let allowed = s.allowed_ips();
    // This machine is always allowed, so a wrong list cannot lock everyone out.
    if !allowed.is_empty() && !info.ip.is_loopback() && !allowed.iter().any(|n| n.contains(&info.ip)) {
        return (StatusCode::FORBIDDEN, "This address is not allowed to use the hub.\n").into_response();
    }
    let path = req.uri().path().to_string();
    let is_mcp = path == s.network.mcp_path || path.strip_prefix(&s.network.mcp_path).is_some_and(|r| r.starts_with('/'));
    let shared = path == "/health" || path.starts_with("/.well-known/") || path.starts_with("/oauth/");
    if (serves == Serves::Mcp && !is_mcp && !shared) || (serves == Serves::Dashboard && is_mcp) {
        return StatusCode::NOT_FOUND.into_response();
    }

    let origin = req.headers().get(header::ORIGIN).cloned();
    let mut cors = None;
    if let Some(o) = &origin {
        let text = o.to_str().unwrap_or("");
        let own = url::Url::parse(text).ok().and_then(|u| {
            let h = u.host_str()?.to_string();
            Some(u.port().map_or(h.clone(), |p| format!("{h}:{p}")))
        });
        let same =
            own.is_some_and(|h| h.eq_ignore_ascii_case(&info.host)) || (!s.network.public_url.is_empty() && text == s.network.public_url.trim_end_matches('/'));
        let listed = s.network.allowed_origins.iter().any(|a| a == text);
        // Discovery and token endpoints hold no cookies and are meant to be read by browser clients.
        let open = path.starts_with("/.well-known/") || path == "/oauth/token" || path == "/oauth/register";
        if !(same || listed || open) && (is_mcp || !matches!(*req.method(), Method::GET | Method::HEAD)) {
            return (StatusCode::FORBIDDEN, "This origin is not allowed.\n").into_response();
        }
        if listed || open {
            cors = Some(o.clone());
        }
        if req.method() == Method::OPTIONS && req.headers().contains_key("access-control-request-method") {
            let mut r = StatusCode::NO_CONTENT.into_response();
            if let Some(o) = cors {
                add_cors(r.headers_mut(), o);
            }
            return r;
        }
    }

    let https = info.https;
    req.extensions_mut().insert(info);
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    if let Some(o) = cors {
        add_cors(h, o);
    }
    for (k, v) in [
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "same-origin"),
        ("x-frame-options", "DENY"),
        ("cross-origin-opener-policy", "same-origin"),
        (
            "content-security-policy",
            "default-src 'self'; img-src 'self' https: data:; style-src 'self' 'unsafe-inline'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'self'",
        ),
    ] {
        h.entry(HeaderName::from_static(k)).or_insert(HeaderValue::from_static(v));
    }
    if https && s.network.tls != Tls::SelfSigned {
        h.insert(header::STRICT_TRANSPORT_SECURITY, HeaderValue::from_static("max-age=31536000"));
    }
    res
}

fn add_cors(h: &mut HeaderMap, origin: HeaderValue) {
    h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin);
    h.append(header::VARY, HeaderValue::from_static("origin"));
    // No Allow-Credentials: other origins authenticate with a token, never with the dashboard cookie.
    h.insert(header::ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("GET, POST, DELETE, OPTIONS"));
    h.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("authorization, content-type, accept, mcp-session-id, mcp-protocol-version, mcp-method, mcp-name, last-event-id"),
    );
    h.insert(header::ACCESS_CONTROL_EXPOSE_HEADERS, HeaderValue::from_static("mcp-session-id, www-authenticate"));
    h.insert(header::ACCESS_CONTROL_MAX_AGE, HeaderValue::from_static("600"));
}

type McpService = StreamableHttpService<HubServer, LocalSessionManager>;

/// The MCP endpoints: authentication, session binding, then rmcp.
pub struct McpEndpoint {
    service: McpService,
    sessions: Arc<LocalSessionManager>,
    /// Which credential and group opened each session.
    owners: moka::sync::Cache<String, (String, String)>,
}

impl McpEndpoint {
    pub fn new(gateway: Arc<crate::gateway::Gateway>, stop: tokio_util::sync::CancellationToken) -> Self {
        let mut manager = LocalSessionManager::default();
        manager.session_config.keep_alive = Some(Duration::from_secs(1800));
        // Finished answers are kept this long for clients that lost the connection just then.
        manager.session_config.completed_cache_ttl = Duration::from_secs(5);
        let sessions = Arc::new(manager);
        // Host and Origin are checked in `screen`, with the hub's own settings.
        let config = StreamableHttpServerConfig::default().disable_allowed_hosts().with_cancellation_token(stop).with_max_request_body_bytes(512 * 1024 * 1024);
        Self {
            service: StreamableHttpService::new(move || Ok(HubServer::new(gateway.clone())), sessions.clone(), config),
            sessions,
            owners: moka::sync::Cache::builder().max_capacity(20_000).time_to_idle(Duration::from_secs(7200)).build(),
        }
    }

    /// Ends every session a credential opened.
    pub async fn close_for(&self, credential_ids: &[String]) {
        let ids: Vec<String> = self.owners.iter().filter(|(_, v)| credential_ids.contains(&v.0)).map(|(k, _)| k.to_string()).collect();
        for id in ids {
            self.close(&id).await;
        }
    }
    pub async fn close(&self, id: &str) {
        use rmcp::transport::streamable_http_server::session::SessionManager;
        self.owners.invalidate(id);
        let _ = self.sessions.close_session(&Arc::from(id)).await;
    }

    pub async fn handle(&self, hub: &Arc<Hub>, req: Request) -> Response {
        let s = hub.settings.load_full();
        let info = req.extensions().get::<ClientInfo>().cloned().expect("set by screen");
        let path = req.uri().path().to_string();
        let slug = path[s.network.mcp_path.len()..].trim_matches('/').to_string();
        let challenge = |error: Option<&str>| {
            let mut v =
                format!("Bearer resource_metadata=\"{}/.well-known/oauth-protected-resource{}\"", info.base_url(&s.network), path.trim_end_matches('/'));
            if let Some(e) = error {
                v.push_str(&format!(", error=\"{e}\""));
            }
            let mut r = rpc_error(StatusCode::UNAUTHORIZED, "Send a valid token in the Authorization header");
            if s.security.oauth_enabled {
                r.headers_mut().insert(header::WWW_AUTHENTICATE, HeaderValue::from_str(&v).unwrap_or(HeaderValue::from_static("Bearer")));
            } else {
                r.headers_mut().insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Bearer"));
            }
            r
        };
        let h = req.headers();
        let token = h
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split_once(' '))
            .filter(|(k, _)| k.eq_ignore_ascii_case("bearer"))
            .map(|(_, t)| t.trim())
            .or_else(|| h.get("x-api-key").and_then(|v| v.to_str().ok()));
        let Some(token) = token else { return challenge(None) };
        let Some(principal) = hub.auth.principal(token).await else {
            // Slow down guessing. Real clients never get here repeatedly.
            if !hub.auth.allow_attempt(&format!("mcp:{}", info.ip), 120) {
                return rpc_error(StatusCode::TOO_MANY_REQUESTS, "too many failed attempts");
            }
            return challenge(Some("invalid_token"));
        };
        if let Err(e) = hub.gateway.access(principal.clone(), &slug) {
            return rpc_error(StatusCode::FORBIDDEN, e);
        }
        let session = h.get("mcp-session-id").and_then(|v| v.to_str().ok()).map(String::from);
        let owner = (principal.credential_id.clone(), slug.clone());
        if let Some(id) = &session {
            // Same answer for unknown and foreign sessions.
            if self.owners.get(id).is_none_or(|o| o != owner) {
                return rpc_error(StatusCode::NOT_FOUND, "Session not found");
            }
        }
        let limit = s.gateway.max_body_mb as usize * 1024 * 1024;
        let too_big = h.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()?.parse::<usize>().ok()).is_some_and(|n| n > limit);
        if too_big {
            return rpc_error(StatusCode::PAYLOAD_TOO_LARGE, "the request is too large");
        }
        let (mut parts, body) = req.into_parts();
        parts.extensions.insert(Caller { principal, group: slug, ip: info.ip.to_string() });
        // The token has done its job. Handlers and logs never see it.
        parts.headers.remove(header::AUTHORIZATION);
        parts.headers.remove("x-api-key");
        parts.headers.remove(header::COOKIE);
        let req = Request::from_parts(parts, Body::new(http_body_util::Limited::new(body, limit)));
        let res = self.service.handle(req).await;
        if session.is_none()
            && let Some(id) = res.headers().get("mcp-session-id").and_then(|v| v.to_str().ok())
        {
            self.owners.insert(id.to_string(), owner);
        }
        let mut res = res.map(Body::new);
        // Reverse proxies such as nginx otherwise hold event streams back.
        res.headers_mut().insert("x-accel-buffering", HeaderValue::from_static("no"));
        res
    }
}

fn rpc_error(status: StatusCode, message: &str) -> Response {
    let body = serde_json::json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32000, "message": message}});
    (status, axum::Json(body)).into_response()
}

async fn fallback(State(hub): State<Arc<Hub>>, req: Request) -> Response {
    let mcp = hub.settings.load().network.mcp_path.clone();
    let path = req.uri().path();
    if path == mcp || path.strip_prefix(&mcp).is_some_and(|r| r.starts_with('/')) {
        return hub.mcp.handle(&hub, req).await;
    }
    if path.starts_with("/api/") || path.starts_with("/.well-known/") || path.starts_with("/oauth/") {
        return ApiError::not_found("Endpoint").into_response();
    }
    crate::assets::serve(path, req.headers())
}

/// Asks the hub at `url`, on this machine, for its version.
pub async fn health(url: &str) -> Result<serde_json::Value> {
    // The certificate may be self-signed; only a version number is read here.
    let c = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .tls_danger_accept_invalid_certs(true)
        .timeout(Duration::from_secs(4))
        .build()?;
    Ok(c.get(format!("{url}/health")).send().await?.error_for_status()?.json().await?)
}

async fn health_page(State(hub): State<Arc<Hub>>) -> Response {
    let ok = sqlx::query("SELECT 1").execute(&hub.db).await.is_ok();
    let body = serde_json::json!({"status": if ok { "ok" } else { "degraded" }, "version": env!("CARGO_PKG_VERSION")});
    (if ok { StatusCode::OK } else { StatusCode::SERVICE_UNAVAILABLE }, axum::Json(body)).into_response()
}

pub fn router(hub: Arc<Hub>) -> Router {
    Router::new()
        .route("/health", axum::routing::get(health_page))
        .merge(oauth::router())
        .nest("/api/v1", crate::api::router(hub.clone()))
        .fallback(fallback)
        .layer(axum::middleware::from_fn_with_state(hub.clone(), screen))
        .layer(axum::middleware::map_response(retry_after))
        .with_state(hub)
}

/// Every limit counts per minute.
async fn retry_after(mut r: Response) -> Response {
    if r.status() == StatusCode::TOO_MANY_REQUESTS {
        r.headers_mut().entry(header::RETRY_AFTER).or_insert(HeaderValue::from_static("60"));
    }
    r
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Spec {
    addr: SocketAddr,
    serves: Serves,
    tls: Tls,
}
struct Running {
    spec: Spec,
    handle: axum_server::Handle<SocketAddr>,
    task: tokio::task::JoinHandle<()>,
}

fn specs(n: &Network) -> Result<Vec<Spec>> {
    let ip: IpAddr = n.bind.parse().context("bind address")?;
    let one = |port, serves| Spec { addr: SocketAddr::new(ip, port), serves, tls: n.tls };
    Ok(if n.mcp_port == 0 { vec![one(n.port, Serves::Both)] } else { vec![one(n.port, Serves::Dashboard), one(n.mcp_port, Serves::Mcp)] })
}

fn overlaps(a: &SocketAddr, b: &SocketAddr) -> bool {
    a.port() == b.port() && (a.ip() == b.ip() || a.ip().is_unspecified() || b.ip().is_unspecified())
}

#[derive(Debug, Clone, Serialize)]
pub struct PendingChange {
    pub id: String,
    pub expires_at: i64,
    #[serde(skip)]
    old: Network,
}

#[derive(Default)]
pub struct Net {
    running: tokio::sync::Mutex<Vec<Running>>,
    pub pending: Mutex<Option<PendingChange>>,
    pub last_rollback: Mutex<Option<String>>,
}

pub const CONFIRM_SECS: u64 = 60;

/// Checks whether a port can be bound right now.
pub fn port_free(ip: IpAddr, port: u16) -> std::io::Result<()> {
    bind(SocketAddr::new(ip, port)).map(drop)
}

fn bind(addr: SocketAddr) -> std::io::Result<std::net::TcpListener> {
    let sock = if addr.is_ipv4() { tokio::net::TcpSocket::new_v4()? } else { tokio::net::TcpSocket::new_v6()? };
    // On Windows this option would let two programs share a port.
    #[cfg(unix)]
    sock.set_reuseaddr(true)?;
    sock.bind(addr)?;
    let l = sock.listen(1024)?.into_std()?;
    l.set_nonblocking(true)?;
    Ok(l)
}

impl Net {
    async fn spawn(&self, hub: &Arc<Hub>, spec: Spec, listener: std::net::TcpListener) -> Result<Running> {
        let app = router(hub.clone()).layer(axum::Extension(Via { serves: spec.serves, tls: spec.tls != Tls::Off, addr: spec.addr }));
        let make = app.into_make_service_with_connect_info::<SocketAddr>();
        let handle = axum_server::Handle::new();
        // Without NODELAY, streamed answers wait about 40 ms for the client's acknowledgement.
        use axum_server::{accept::NoDelayAcceptor, tls_rustls::RustlsAcceptor};
        let task = match spec.tls {
            Tls::Off => {
                let srv = axum_server::from_tcp(listener)?.acceptor(NoDelayAcceptor).handle(handle.clone());
                tokio::spawn(async move { drop(srv.serve(make).await) })
            }
            _ => {
                let cfg = axum_server::tls_rustls::RustlsConfig::from_config(tls::server_config(&hub.data_dir, spec.tls)?);
                let srv = axum_server::from_tcp(listener)?.acceptor(RustlsAcceptor::new(cfg).acceptor(NoDelayAcceptor)).handle(handle.clone());
                tokio::spawn(async move { drop(srv.serve(make).await) })
            }
        };
        let scheme = if spec.tls == Tls::Off { "http" } else { "https" };
        tracing::info!(target: "hub::net", "listening on {scheme}://{} ({:?})", spec.addr, spec.serves);
        Ok(Running { spec, handle, task })
    }

    pub async fn start(&self, hub: &Arc<Hub>) -> Result<()> {
        let mut running = self.running.lock().await;
        for spec in specs(&hub.settings.load().network)? {
            let mut tries = 0;
            let l = loop {
                match bind(spec.addr) {
                    Ok(l) => break l,
                    // Right after a restart or boot the port or address may not be ready yet.
                    Err(_) if tries < 20 => {
                        tries += 1;
                        tokio::time::sleep(Duration::from_millis(500)).await;
                    }
                    Err(e) => bail!("cannot listen on {}: {e}. Free the port, or run \"hkmcp-hub reset-network\"", spec.addr),
                }
            };
            let r = self.spawn(hub, spec, l).await?;
            running.push(r);
        }
        Ok(())
    }

    pub async fn stop(&self) {
        let all = std::mem::take(&mut *self.running.lock().await);
        all.iter().for_each(|r| r.handle.graceful_shutdown(Some(Duration::from_secs(5))));
        futures::future::join_all(all.into_iter().map(|r| r.task)).await;
    }

    /// Moves to `new`. Listeners that cannot coexist with it are closed first and reopened if it fails.
    async fn switch(&self, hub: &Arc<Hub>, new: &Network, keep_old: bool) -> Result<()> {
        let want = specs(new)?;
        let mut running = self.running.lock().await;
        let mut add: Vec<Spec> = want.iter().filter(|s| !running.iter().any(|r| r.spec == **s)).cloned().collect();
        // Bind what we can before touching anything that works.
        let mut opened = Vec::new();
        for spec in add.extract_if(.., |s| !running.iter().any(|r| overlaps(&r.spec.addr, &s.addr))) {
            let l = bind(spec.addr).context(format!("cannot listen on {}", spec.addr))?;
            opened.push(self.spawn(hub, spec, l).await?);
        }
        if !add.is_empty() {
            let (closing, rest): (Vec<_>, Vec<_>) =
                std::mem::take(&mut *running).into_iter().partition(|r| add.iter().any(|s| overlaps(&s.addr, &r.spec.addr)));
            *running = rest;
            let old: Vec<Spec> = closing.iter().map(|r| r.spec.clone()).collect();
            closing.iter().for_each(|r| r.handle.graceful_shutdown(Some(Duration::from_secs(1))));
            futures::future::join_all(closing.into_iter().map(|r| r.task)).await;
            let mut failed = None;
            for spec in add {
                match async { self.spawn(hub, spec.clone(), bind(spec.addr)?).await }.await {
                    Ok(r) => opened.push(r),
                    Err(e) => failed = Some(format!("cannot listen on {}: {e}", spec.addr)),
                }
            }
            if let Some(e) = failed {
                for r in opened {
                    r.handle.shutdown();
                    let _ = r.task.await;
                }
                for spec in old {
                    let l = bind(spec.addr)?;
                    running.push(self.spawn(hub, spec, l).await?);
                }
                return Err(Error::msg(e));
            }
        }
        running.extend(opened);
        if !keep_old {
            self.close_extra(&mut running, &want);
        }
        Ok(())
    }

    fn close_extra(&self, running: &mut Vec<Running>, want: &[Spec]) {
        for r in running.extract_if(.., |r| !want.contains(&r.spec)) {
            tracing::info!(target: "hub::net", "closing {}", r.spec.addr);
            r.handle.graceful_shutdown(Some(Duration::from_secs(5)));
        }
    }

    /// Applies new network settings now and undoes them unless `confirm` arrives in time.
    pub async fn apply(&self, hub: &Arc<Hub>, new: Network) -> Result<PendingChange> {
        if self.pending.lock().unwrap().is_some() {
            bail!("another network change is waiting for confirmation");
        }
        let old = hub.settings.load().network.clone();
        for s in specs(&new)? {
            let own = self.running.lock().await.iter().any(|r| overlaps(&r.spec.addr, &s.addr));
            if !own {
                port_free(s.addr.ip(), s.addr.port()).context(format!("cannot listen on {}", s.addr))?;
            }
        }
        if new.tls != Tls::Off {
            tls::server_config(&hub.data_dir, new.tls)?;
        }
        let change = PendingChange { id: crate::crypto::random_token(), expires_at: now_ms() + CONFIRM_SECS as i64 * 1000, old: old.clone() };
        *self.pending.lock().unwrap() = Some(change.clone());
        *self.last_rollback.lock().unwrap() = None;
        let (hub, id) = (hub.clone(), change.id.clone());
        tokio::spawn(async move {
            // Let the answer to this request leave through the listener that is about to close.
            tokio::time::sleep(Duration::from_millis(400)).await;
            hub.update_settings(|s| s.network = new.clone());
            if let Err(e) = hub.net.switch(&hub, &new, true).await {
                tracing::error!(target: "hub::net", "network change failed: {e}");
                hub.update_settings(|s| s.network = old);
                hub.net.pending.lock().unwrap().take();
                *hub.net.last_rollback.lock().unwrap() = Some(e.to_string());
                return;
            }
            tokio::time::sleep(Duration::from_secs(CONFIRM_SECS)).await;
            let expired = {
                let mut p = hub.net.pending.lock().unwrap();
                if p.as_ref().is_some_and(|p| p.id == id) { p.take() } else { None }
            };
            if let Some(p) = expired {
                hub.net.rollback(&hub, p, "not confirmed within 60 seconds").await;
            }
        });
        Ok(change)
    }

    async fn rollback(&self, hub: &Arc<Hub>, p: PendingChange, why: &str) {
        tracing::warn!(target: "hub::net", "network change rolled back: {why}");
        let old = p.old;
        hub.update_settings(|s| s.network = old.clone());
        if let Err(e) = self.switch(hub, &old, false).await {
            tracing::error!(target: "hub::net", "rollback failed: {e}");
        }
        *self.last_rollback.lock().unwrap() = Some(format!("The network change was undone: {why}"));
        hub.audit(None, "network.rollback", "", why, None, true).await;
    }

    /// Makes a pending change permanent. The caller proved it can reach the new address.
    pub async fn confirm(&self, hub: &Arc<Hub>, id: &str, user: &str, via: Via) -> Result<()> {
        let now = specs(&hub.settings.load().network)?;
        if !now.iter().any(|s| s.addr == via.addr && (s.tls != Tls::Off) == via.tls) {
            bail!("open the dashboard at its new address to confirm");
        }
        {
            let mut p = self.pending.lock().unwrap();
            match p.as_ref() {
                Some(c) if crate::crypto::ct_eq(&c.id, id) => p.take(),
                _ => bail!("this change is no longer waiting for confirmation"),
            };
        }
        let s = hub.settings.load_full();
        s.save(&hub.db, Some(user)).await?;
        let want = specs(&s.network)?;
        self.close_extra(&mut *self.running.lock().await, &want);
        Ok(())
    }

    pub async fn cancel(&self, hub: &Arc<Hub>) -> Result<()> {
        let p = self.pending.lock().unwrap().take();
        match p {
            Some(p) => {
                self.rollback(hub, p, "cancelled").await;
                Ok(())
            }
            None => bail!("no network change is pending"),
        }
    }

    /// Loads a replaced certificate without changing addresses.
    pub async fn reload_tls(&self, hub: &Arc<Hub>) -> Result<()> {
        let n = hub.settings.load().network.clone();
        let mut running = self.running.lock().await;
        let old = std::mem::take(&mut *running);
        old.iter().for_each(|r| r.handle.graceful_shutdown(Some(Duration::from_secs(1))));
        futures::future::join_all(old.into_iter().map(|r| r.task)).await;
        for spec in specs(&n)? {
            let l = bind(spec.addr)?;
            running.push(self.spawn(hub, spec, l).await?);
        }
        Ok(())
    }

    pub async fn listeners(&self) -> Vec<serde_json::Value> {
        self.running
            .lock()
            .await
            .iter()
            .map(|r| serde_json::json!({"address": r.spec.addr.to_string(), "serves": r.spec.serves, "tls": r.spec.tls != Tls::Off, "connections": r.handle.connection_count()}))
            .collect()
    }
}
