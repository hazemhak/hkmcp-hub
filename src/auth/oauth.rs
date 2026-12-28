//! The hub as an OAuth 2.1 authorization server, for MCP clients that cannot send a fixed token.
//! Authorization code with PKCE only. Clients register themselves (RFC 7591) or use a metadata document.
use crate::{
    app::Hub,
    crypto,
    net::{ClientInfo, ssrf},
    settings::now_ms,
};
use axum::{
    Extension, Form, Json, Router,
    extract::{Path, Query, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Arc, time::Duration};
use url::Url;

const ACCESS_MS: i64 = 3_600_000;
const REFRESH_MS: i64 = 30 * 86_400_000;

/// An authorization request waiting for the user's answer.
#[derive(Debug, Clone, Serialize)]
pub struct PendingAuthorization {
    pub client_id: String,
    pub client_name: String,
    pub redirect_uri: String,
    pub resource: String,
    pub group: String,
    #[serde(skip)]
    pub state: Option<String>,
    #[serde(skip)]
    pub challenge: String,
    #[serde(skip)]
    pub issuer: String,
}

#[derive(Debug, Clone)]
pub struct IssuedCode {
    request: PendingAuthorization,
    user_id: String,
    group_id: String,
    read_only: bool,
}

pub fn router() -> Router<Arc<Hub>> {
    Router::new()
        .route("/.well-known/oauth-protected-resource", get(|s, i| resource_metadata(s, i, None)))
        .route("/.well-known/oauth-protected-resource/{*path}", get(|s, i, p: Path<String>| resource_metadata(s, i, Some(p.0))))
        .route("/.well-known/oauth-authorization-server", get(server_metadata))
        .route("/oauth/client.json", get(client_document))
        .route("/oauth/register", post(register))
        .route("/oauth/authorize", get(authorize))
        .route("/oauth/token", post(token))
        .route("/oauth/revoke", post(revoke))
}

fn error(status: StatusCode, code: &str, text: &str) -> Response {
    let mut r = (status, Json(json!({"error": code, "error_description": text}))).into_response();
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}
fn bad(code: &str, text: &str) -> Response {
    error(StatusCode::BAD_REQUEST, code, text)
}
fn off() -> Response {
    error(StatusCode::NOT_FOUND, "not_found", "OAuth sign-in is turned off on this hub")
}

async fn resource_metadata(State(hub): State<Arc<Hub>>, Extension(info): Extension<ClientInfo>, path: Option<String>) -> Response {
    let s = hub.settings.load();
    if !s.security.oauth_enabled {
        return off();
    }
    let base = info.base_url(&s.network);
    let path = path.map_or_else(|| s.network.mcp_path.clone(), |p| format!("/{}", p.trim_matches('/')));
    if group_of(&s.network.mcp_path, &path).is_none() {
        return error(StatusCode::NOT_FOUND, "not_found", "No such resource");
    }
    Json(json!({
        "resource": format!("{base}{path}"),
        "authorization_servers": [base],
        "scopes_supported": ["mcp"],
        "bearer_methods_supported": ["header"],
        "resource_name": s.general.server_name,
    }))
    .into_response()
}

async fn server_metadata(State(hub): State<Arc<Hub>>, Extension(info): Extension<ClientInfo>) -> Response {
    let s = hub.settings.load();
    if !s.security.oauth_enabled {
        return off();
    }
    let base = info.base_url(&s.network);
    Json(json!({
        "issuer": base,
        "authorization_endpoint": format!("{base}/oauth/authorize"),
        "token_endpoint": format!("{base}/oauth/token"),
        "registration_endpoint": format!("{base}/oauth/register"),
        "revocation_endpoint": format!("{base}/oauth/revoke"),
        "response_types_supported": ["code"],
        "response_modes_supported": ["query"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
        "revocation_endpoint_auth_methods_supported": ["none"],
        "scopes_supported": ["mcp"],
        "client_id_metadata_document_supported": true,
        "authorization_response_iss_parameter_supported": true,
    }))
    .into_response()
}

pub fn client_document_url(n: &crate::settings::Network) -> String {
    format!("{}/oauth/client.json", n.public_url.trim_end_matches('/'))
}

/// Describes the hub as a client, for providers that read this instead of registering it.
async fn client_document(State(hub): State<Arc<Hub>>) -> Response {
    let s = hub.settings.load();
    let base = s.network.public_url.trim_end_matches('/');
    if !base.starts_with("https://") {
        return error(StatusCode::NOT_FOUND, "not_found", "The hub has no public https address");
    }
    Json(json!({
        "client_id": client_document_url(&s.network),
        "client_name": "HKMCP Hub",
        "client_uri": base,
        "redirect_uris": [format!("{base}/api/v1/oauth/callback")],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
        "application_type": "web",
    }))
    .into_response()
}

/// The group a resource path names, `Some("")` for the main endpoint.
fn group_of(mcp_path: &str, path: &str) -> Option<String> {
    let rest = path.trim_end_matches('/').strip_prefix(mcp_path)?;
    match rest.strip_prefix('/') {
        Some(slug) if !slug.is_empty() && !slug.contains('/') => Some(slug.to_string()),
        None if rest.is_empty() => Some(String::new()),
        _ => None,
    }
}

/// https anywhere, http only on this machine, and private-use schemes such as `cursor://`.
fn redirect_allowed(uri: &str) -> bool {
    let Ok(u) = Url::parse(uri) else { return false };
    if u.fragment().is_some() || !u.username().is_empty() || uri.len() > 2000 {
        return false;
    }
    match u.scheme() {
        "https" => u.host().is_some(),
        "http" => crate::gateway::oauth::is_loopback(&u),
        "javascript" | "data" | "file" | "blob" | "vbscript" | "about" | "ftp" | "ws" | "wss" => false,
        _ => true,
    }
}

/// Exact match, except that loopback redirects may use any port (RFC 8252).
fn redirect_matches(registered: &str, asked: &str) -> bool {
    if registered == asked {
        return true;
    }
    match (Url::parse(registered), Url::parse(asked)) {
        (Ok(mut a), Ok(mut b)) if crate::gateway::oauth::is_loopback(&a) && crate::gateway::oauth::is_loopback(&b) => {
            let _ = a.set_port(None);
            let _ = b.set_port(None);
            a == b
        }
        _ => false,
    }
}

#[derive(Deserialize)]
struct Registration {
    #[serde(default)]
    client_name: Option<String>,
    #[serde(default)]
    redirect_uris: Vec<String>,
}

async fn register(State(hub): State<Arc<Hub>>, Extension(info): Extension<ClientInfo>, Json(r): Json<Registration>) -> Response {
    if !hub.settings.load().security.oauth_enabled {
        return off();
    }
    if !hub.auth.allow_attempt(&format!("register:{}", info.ip), 20) {
        return error(StatusCode::TOO_MANY_REQUESTS, "slow_down", "Too many registrations");
    }
    if r.redirect_uris.is_empty() || r.redirect_uris.len() > 10 || !r.redirect_uris.iter().all(|u| redirect_allowed(u)) {
        return bad("invalid_redirect_uri", "Give one to ten https, loopback or app redirect addresses");
    }
    let name: String = r.client_name.unwrap_or_else(|| "MCP client".into()).chars().filter(|c| !c.is_control()).take(80).collect();
    let id = format!("hkc_{}", crypto::new_id());
    let uris = serde_json::to_string(&r.redirect_uris).unwrap_or_default();
    let q = sqlx::query("INSERT INTO oauth_clients(id,name,redirect_uris,created_at) VALUES(?,?,?,?)").bind(&id).bind(&name).bind(uris).bind(now_ms());
    if q.execute(&hub.db).await.is_err() {
        return error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "Could not store the client");
    }
    let body = json!({
        "client_id": id, "client_name": name, "client_id_issued_at": now_ms() / 1000, "redirect_uris": r.redirect_uris,
        "grant_types": ["authorization_code", "refresh_token"], "response_types": ["code"], "token_endpoint_auth_method": "none", "scope": "mcp",
    });
    (StatusCode::CREATED, Json(body)).into_response()
}

/// Reads a client ID metadata document. The address comes from outside, so only public hosts are fetched.
async fn metadata_client(id: &str) -> Option<(String, Vec<String>)> {
    let url = Url::parse(id).ok()?;
    if url.scheme() != "https" || url.path() == "/" || url.fragment().is_some() || !url.username().is_empty() {
        return None;
    }
    let policy = ssrf::Policy::default();
    policy.check_url_resolved(&url).await.ok()?;
    let c = ssrf::client(policy, ssrf::Redirects::SameOrigin, Duration::from_secs(5)).ok()?;
    let mut res = c.get(url).timeout(Duration::from_secs(8)).send().await.ok()?.error_for_status().ok()?;
    let mut body = Vec::new();
    while let Some(b) = res.chunk().await.ok()? {
        body.extend_from_slice(&b);
        if body.len() > 32 * 1024 {
            return None;
        }
    }
    let v: Value = serde_json::from_slice(&body).ok()?;
    if v["client_id"].as_str() != Some(id) {
        return None;
    }
    let uris = v["redirect_uris"].as_array()?.iter().filter_map(|u| u.as_str()).filter(|u| redirect_allowed(u)).map(String::from).collect();
    Some((v["client_name"].as_str().unwrap_or(id).chars().take(80).collect(), uris))
}

async fn find_client(hub: &Hub, id: &str) -> Option<(String, Vec<String>)> {
    if id.starts_with("https://") {
        return metadata_client(id).await;
    }
    let (name, uris): (String, String) =
        sqlx::query_as("SELECT name,redirect_uris FROM oauth_clients WHERE id=?").bind(id).fetch_optional(&hub.db).await.ok()??;
    Some((name, serde_json::from_str(&uris).ok()?))
}

fn redirect_with(uri: &str, pairs: &[(&str, &str)]) -> Option<String> {
    let mut u = Url::parse(uri).ok()?;
    {
        let mut q = u.query_pairs_mut();
        for (k, v) in pairs {
            q.append_pair(k, v);
        }
    }
    Some(u.into())
}

async fn authorize(State(hub): State<Arc<Hub>>, Extension(info): Extension<ClientInfo>, Query(q): Query<HashMap<String, String>>) -> Response {
    let s = hub.settings.load_full();
    if !s.security.oauth_enabled {
        return off();
    }
    if !hub.auth.allow_attempt(&format!("authorize:{}", info.ip), 60) {
        return error(StatusCode::TOO_MANY_REQUESTS, "slow_down", "Too many requests");
    }
    let get = |k: &str| q.get(k).map(String::as_str).filter(|v| !v.is_empty());
    let (Some(client_id), Some(redirect_uri)) = (get("client_id"), get("redirect_uri")) else {
        return bad("invalid_request", "client_id and redirect_uri are required");
    };
    // Until both are verified, errors stay here. Redirecting would make this an open redirect.
    let Some((client_name, uris)) = find_client(&hub, client_id).await else {
        return bad("invalid_client", "This client is not registered with the hub. Remove the connection in your client and add it again");
    };
    if !redirect_allowed(redirect_uri) || !uris.iter().any(|u| redirect_matches(u, redirect_uri)) {
        return bad("invalid_request", "The redirect address is not registered for this client");
    }
    let base = info.base_url(&s.network);
    let fail = |code: &str, text: &str| {
        let mut p = vec![("error", code), ("error_description", text), ("iss", base.as_str())];
        if let Some(st) = get("state") {
            p.push(("state", st));
        }
        redirect_with(redirect_uri, &p).map_or_else(|| bad(code, text), |u| Redirect::to(&u).into_response())
    };
    if get("response_type") != Some("code") {
        return fail("unsupported_response_type", "Only the code flow is supported");
    }
    let challenge = match (get("code_challenge"), get("code_challenge_method")) {
        (Some(c), Some("S256")) if c.len() == 43 => c.to_string(),
        _ => return fail("invalid_request", "PKCE with S256 is required"),
    };
    let default = format!("{base}{}", s.network.mcp_path);
    let resource = get("resource").unwrap_or(&default).trim_end_matches('/').to_string();
    let group = resource.strip_prefix(&base).and_then(|p| group_of(&s.network.mcp_path, p));
    let Some(group) = group.filter(|g| hub.gateway.table.load().groups.contains_key(g)) else {
        return fail("invalid_target", "The resource is not an endpoint of this hub");
    };
    let id = crypto::random_token();
    let state = get("state").map(String::from);
    hub.auth.pending_oauth.insert(
        id.clone(),
        PendingAuthorization { client_id: client_id.into(), client_name, redirect_uri: redirect_uri.into(), resource, group, state, challenge, issuer: base },
    );
    Redirect::to(&format!("{}/consent?request={id}", info.url_for(&s.network, false))).into_response()
}

/// Records the user's answer and returns where the browser goes next.
pub async fn decide(hub: &Hub, id: &str, user_id: &str, approve: bool, read_only: bool) -> Option<String> {
    let r = hub.auth.pending_oauth.remove(id)?;
    let state = r.state.clone();
    let (uri, iss) = (r.redirect_uri.clone(), r.issuer.clone());
    let code;
    let mut pairs = vec![("iss", iss.as_str())];
    if approve {
        code = crypto::random_token();
        let group_id = hub.gateway.table.load().groups.get(&r.group)?.group.id.clone();
        hub.auth.oauth_codes.insert(crypto::sha256_hex(&code), IssuedCode { request: r, user_id: user_id.into(), group_id, read_only });
        pairs.push(("code", &code));
    } else {
        pairs.push(("error", "access_denied"));
    }
    if let Some(s) = &state {
        pairs.push(("state", s));
    }
    redirect_with(&uri, &pairs)
}

fn issue(access: &str, refresh: &str) -> Response {
    let mut r =
        Json(json!({"access_token": access, "token_type": "Bearer", "expires_in": ACCESS_MS / 1000, "refresh_token": refresh, "scope": "mcp"})).into_response();
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

async fn token(State(hub): State<Arc<Hub>>, Extension(info): Extension<ClientInfo>, Form(f): Form<HashMap<String, String>>) -> Response {
    if !hub.settings.load().security.oauth_enabled {
        return off();
    }
    if !hub.auth.allow_attempt(&format!("token:{}", info.ip), 120) {
        return error(StatusCode::TOO_MANY_REQUESTS, "slow_down", "Too many requests");
    }
    let get = |k: &str| f.get(k).map_or("", String::as_str);
    let now = now_ms();
    let (access, refresh) = (format!("hko_{}", crypto::random_token()), format!("hkr_{}", crypto::random_token()));
    match get("grant_type") {
        "authorization_code" => {
            // Taking the code out first makes it single use.
            let Some(c) = hub.auth.oauth_codes.remove(&crypto::sha256_hex(get("code"))) else {
                return bad("invalid_grant", "The code is unknown, used or expired");
            };
            let r = &c.request;
            let resource = get("resource").trim_end_matches('/');
            if get("client_id") != r.client_id
                || get("redirect_uri") != r.redirect_uri
                || !crypto::ct_eq(&crypto::sha256_b64url(get("code_verifier")), &r.challenge)
                || !(resource.is_empty() || resource == r.resource)
            {
                return bad("invalid_grant", "The code does not match this request");
            }
            let q = sqlx::query(
                "INSERT INTO oauth_grants(id,client_id,client_name,user_id,group_id,resource,read_only,access_hash,access_expires_at,refresh_hash,refresh_expires_at,created_at)
                 VALUES(?,?,?,?,?,?,?,?,?,?,?,?)",
            )
            .bind(crypto::new_id())
            .bind(&r.client_id)
            .bind(&r.client_name)
            .bind(&c.user_id)
            .bind(&c.group_id)
            .bind(&r.resource)
            .bind(c.read_only)
            .bind(crypto::sha256_hex(&access))
            .bind(now + ACCESS_MS)
            .bind(crypto::sha256_hex(&refresh))
            .bind(now + REFRESH_MS)
            .bind(now);
            match q.execute(&hub.db).await {
                Ok(_) => {
                    hub.audit(None, "oauth.grant", &r.client_name, &format!("endpoint {}", r.resource), Some(info.ip), true).await;
                    issue(&access, &refresh)
                }
                Err(e) => {
                    tracing::error!(target: "hub::oauth", "{e}");
                    error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "Could not store the grant")
                }
            }
        }
        "refresh_token" => {
            let hash = crypto::sha256_hex(get("refresh_token"));
            let r = sqlx::query(
                "UPDATE oauth_grants SET access_hash=?,access_expires_at=?,previous_refresh_hash=refresh_hash,refresh_hash=?,refresh_expires_at=?
                 WHERE refresh_hash=? AND client_id=? AND revoked_at IS NULL AND refresh_expires_at>?
                   AND user_id IN (SELECT id FROM users WHERE disabled=0)",
            )
            .bind(crypto::sha256_hex(&access))
            .bind(now + ACCESS_MS)
            .bind(crypto::sha256_hex(&refresh))
            .bind(now + REFRESH_MS)
            .bind(&hash)
            .bind(get("client_id"))
            .bind(now)
            .execute(&hub.db)
            .await;
            match r {
                Ok(r) if r.rows_affected() == 1 => {
                    hub.auth.invalidate();
                    issue(&access, &refresh)
                }
                Ok(_) => {
                    // An already rotated token means someone else holds a copy. End the whole grant.
                    let reused = sqlx::query("UPDATE oauth_grants SET revoked_at=? WHERE previous_refresh_hash=? AND revoked_at IS NULL")
                        .bind(now)
                        .bind(&hash)
                        .execute(&hub.db)
                        .await;
                    if reused.is_ok_and(|r| r.rows_affected() > 0) {
                        hub.auth.invalidate();
                        hub.audit(None, "oauth.refresh_reuse", "", "a used refresh token came back; the grant was revoked", Some(info.ip), false).await;
                    }
                    bad("invalid_grant", "The refresh token is unknown, used or expired")
                }
                Err(_) => error(StatusCode::INTERNAL_SERVER_ERROR, "server_error", "Could not refresh"),
            }
        }
        _ => bad("unsupported_grant_type", "Use authorization_code or refresh_token"),
    }
}

async fn revoke(State(hub): State<Arc<Hub>>, Form(f): Form<HashMap<String, String>>) -> Response {
    let hash = crypto::sha256_hex(f.get("token").map_or("", String::as_str));
    let _ = sqlx::query("UPDATE oauth_grants SET revoked_at=? WHERE (access_hash=? OR refresh_hash=?) AND revoked_at IS NULL")
        .bind(now_ms())
        .bind(&hash)
        .bind(&hash)
        .execute(&hub.db)
        .await;
    hub.auth.invalidate();
    StatusCode::OK.into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirects() {
        for u in
            ["https://claude.ai/api/mcp/auth_callback", "http://localhost:3118/callback", "http://127.0.0.1/cb", "cursor://anysphere.cursor-retrieval/oauth/x"]
        {
            assert!(redirect_allowed(u), "{u}");
        }
        for u in ["http://evil.example/cb", "javascript:alert(1)", "https://a.example/#x", "data:text/html,x", "nope", "https://u:p@a.example/"] {
            assert!(!redirect_allowed(u), "{u}");
        }
        assert!(redirect_matches("http://localhost/callback", "http://localhost:3118/callback"));
        assert!(!redirect_matches("http://localhost/callback", "http://localhost:3118/other"));
        assert!(!redirect_matches("https://a.example/cb", "https://a.example:444/cb"));
    }

    #[test]
    fn resources() {
        assert_eq!(group_of("/mcp", "/mcp").as_deref(), Some(""));
        assert_eq!(group_of("/mcp", "/mcp/home/").as_deref(), Some("home"));
        for p in ["/mcpx", "/mcp/a/b", "/other"] {
            assert_eq!(group_of("/mcp", p), None, "{p}");
        }
    }
}
