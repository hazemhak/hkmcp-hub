//! Overview, monitoring, logs, settings, network, backups and updates of the hub.
use super::*;
use crate::{
    backup,
    gateway::{Event, upstream::State as Up},
    net::{self, tls},
    service,
    settings::{Network, Settings, Tls, now_ms},
    update,
};
use axum::{
    body::Bytes,
    extract::{Path, Query},
    response::sse::{Event as Sse, KeepAlive, Sse as SseBody},
};
use futures::{Stream, StreamExt};
use serde::Deserialize;
use std::{convert::Infallible, time::Duration};

pub(super) fn routes(a: &mut Api) {
    a.tag = "monitoring";
    a.get("/overview", VIEWER, "Numbers for the overview page", overview);
    a.get("/analytics", VIEWER, "Request statistics over time", analytics);
    a.get("/requests", VIEWER, "Recent MCP requests: your own, or all for operators", requests);
    a.get("/audit", ADMIN, "Audit log", audit_log);
    a.get("/connections", VIEWER, "Open MCP client sessions", connections);
    a.delete("/connections/{id}", OPERATOR, "connection.close", "Close a client session", close_connection);
    a.get("/events", VIEWER, "Live changes as server-sent events", events);
    a.get("/logs/stream", OPERATOR, "Live log as server-sent events", log_stream);
    a.get("/search", VIEWER, "Search servers, tools, endpoints and the catalog", search);
    a.tag = "settings";
    a.get("/settings", ADMIN, "All settings, their defaults and the network state", settings);
    a.write::<Save, _, _>(Method::PUT, "/settings", ADMIN, "settings.update", "Save settings. Network changes use /network/apply", save_settings);
    a.get("/settings/history", ADMIN, "Earlier settings", history);
    a.post::<HistoryId, _, _>("/settings/rollback", ADMIN, "settings.rollback", "Return to earlier settings", rollback);
    a.post::<CheckPort, _, _>("/network/check", ADMIN, "", "Check whether an address and port are free", check_port);
    a.post::<Apply, _, _>(
        "/network/apply",
        ADMIN,
        "network.apply",
        "Switch to new network settings. They are undone after 60 seconds unless confirmed",
        apply_network,
    );
    a.post::<Change, _, _>("/network/confirm", ADMIN, "network.confirm", "Keep new network settings. Call this at the new address", confirm_network);
    a.post::<(), _, _>("/network/cancel", ADMIN, "network.cancel", "Undo an unconfirmed network change", cancel_network);
    a.post::<Certificate, _, _>("/tls/upload", ADMIN, "tls.upload", "Store a certificate and key", upload_tls);
    a.post::<SelfSigned, _, _>("/tls/self-signed", ADMIN, "tls.self_signed", "Create a new self-signed certificate", self_signed);
    a.tag = "backups";
    a.get("/backups", ADMIN, "List backups", backups);
    a.post::<NewBackup, _, _>("/backups", ADMIN, "backup.create", "Create a backup", create_backup);
    a.get("/backups/{name}", ADMIN, "Download a backup", download_backup);
    a.delete("/backups/{name}", ADMIN, "backup.delete", "Delete a backup", delete_backup);
    a.post::<Restore, _, _>("/backups/{name}/restore", ADMIN, "backup.restore", "Check or restore a backup", restore_backup);
    let upload = axum::routing::post(upload_backup).layer(DefaultBodyLimit::max(2 << 30));
    a.add(Method::POST, "/backup-upload", ADMIN, "backup.upload", "Upload a backup file as the raw request body", None, upload);
    a.write::<Passphrase, _, _>(
        Method::PUT,
        "/backup-passphrase",
        ADMIN,
        "backup.passphrase",
        "Set or clear the passphrase of scheduled backups",
        set_passphrase,
    );
    a.write::<Token, _, _>(
        Method::PUT,
        "/update-token",
        ADMIN,
        "update.token",
        "Set or clear the GitHub token for updates from a private repository",
        set_token,
    );
    a.get("/config/export", ADMIN, "Export settings, servers and endpoints without secrets", export_config);
    a.post::<ImportConfig, _, _>("/config/import", ADMIN, "config.import", "Import settings, servers and endpoints", import_config);
    a.tag = "system";
    a.get("/system", VIEWER, "Version, platform and service state", system);
    a.post::<(), _, _>("/system/restart", ADMIN, "system.restart", "Restart the hub", restart);
    a.post::<Autostart, _, _>("/system/autostart", ADMIN, "system.autostart", "Start with the machine or not", autostart);
    a.post::<(), _, _>("/system/update/check", ADMIN, "", "Look for a new hub version", check_update);
    a.post::<Version, _, _>("/system/update/apply", ADMIN, "system.update", "Install a verified update and restart", apply_update);
}

// ---- monitoring ----

async fn overview(c: Ctx) -> ApiResult<Json<Value>> {
    let h = &c.hub;
    let t = h.gateway.table.load_full();
    let mut states = std::collections::BTreeMap::from([("online", 0), ("sleeping", 0), ("connecting", 0), ("error", 0), ("disabled", 0)]);
    let (mut tools, mut tools_on) = (0, 0);
    let own = |e: &&std::sync::Arc<crate::gateway::ServerEntry>| crate::native::Manager::of_server(&e.up.def.id).is_none();
    for e in t.servers.values().filter(own) {
        let k = match e.up.status.load().state {
            Up::Online => "online",
            Up::Sleeping => "sleeping",
            Up::Connecting => "connecting",
            Up::Error | Up::AuthRequired => "error",
            Up::Disabled => "disabled",
        };
        *states.entry(k).or_default() += 1;
        tools += e.tools.len();
        tools_on += if e.up.def.enabled { e.tools.iter().filter(|t| t.enabled).count() } else { 0 };
    }
    let installed: i64 = sqlx::query_scalar("SELECT count(*) FROM servers WHERE registry_id<>'library' AND native IS NULL").fetch_one(&h.db).await?;
    let (day, points) = h.metrics.series(&h.db, "", 1440, 96).await?;
    let activity: Vec<(i64, Option<String>, String, String, bool)> = if c.user.role >= Role::Operator {
        sqlx::query_as("SELECT ts,user,action,detail,ok FROM audit_log ORDER BY id DESC LIMIT 12").fetch_all(&h.db).await?
    } else {
        vec![]
    };
    let updates = crate::marketplace::install::updates(h).await?;
    let catalog: i64 = sqlx::query_scalar("SELECT count(*) FROM catalog c JOIN registries r ON r.id=c.registry_id AND r.enabled=1 WHERE c.status='active'")
        .fetch_one(&h.db)
        .await?;
    let sys = h.system.lock().unwrap().clone();
    let hub_update = h.update.lock().unwrap().clone();
    Ok(Json(json!({
        "servers": t.servers.values().filter(own).count(), "states": states, "installed": installed, "tools": tools, "tools_enabled": tools_on,
        "endpoints": t.groups.len(), "sessions": h.gateway.sessions.len(), "in_flight": h.metrics.in_flight.load(std::sync::atomic::Ordering::Relaxed),
        "requests_per_minute": h.metrics.requests_last_minute(), "rejected": h.gateway.rejected.load(std::sync::atomic::Ordering::Relaxed),
        "last_24h": day, "points": points, "system": sys, "uptime_ms": h.started.elapsed().as_millis() as u64, "catalog": catalog,
        "activity": activity.iter().map(|a| json!({"ts": a.0, "user": a.1, "action": a.2, "detail": a.3, "ok": a.4})).collect::<Vec<_>>(),
        "updates": updates.iter().map(|u| json!({"server_id": u.server_id, "server": u.server_name, "installed": u.installed, "latest": u.latest})).collect::<Vec<_>>(),
        "hub_update": hub_update.available.then(|| hub_update.latest.map(|r| r.version)).flatten(),
    })))
}

#[derive(Deserialize)]
#[serde(default)]
struct Range {
    minutes: i64,
    server: String,
}
impl Default for Range {
    fn default() -> Self {
        Self { minutes: 60, server: String::new() }
    }
}
async fn analytics(c: Ctx, Query(r): Query<Range>) -> ApiResult<Json<Value>> {
    let minutes = r.minutes.clamp(5, 60 * 24 * 90);
    let h = &c.hub;
    let (total, points) = h.metrics.series(&h.db, &r.server, minutes, minutes.min(96)).await?;
    let since = now_ms() - minutes * 60_000;
    type Top = (Option<String>, Option<String>, Option<String>, i64, i64, f64);
    let top: Vec<Top> = sqlx::query_as(
        "SELECT server_id,server,tool,count(*),sum(ok=0),avg(duration_us)/1000.0 FROM request_log
         WHERE ts>=? AND method='tools/call' AND (?='' OR server_id=?) GROUP BY 1,2,3 ORDER BY 4 DESC LIMIT 15",
    )
    .bind(since)
    .bind(&r.server)
    .bind(&r.server)
    .fetch_all(&h.db)
    .await?;
    let per: Vec<(Option<String>, Option<String>, i64, i64, f64)> = sqlx::query_as(
        "SELECT server_id,max(server),count(*),sum(ok=0),avg(duration_us)/1000.0 FROM request_log WHERE ts>=? AND server_id IS NOT NULL GROUP BY 1 ORDER BY 3 DESC LIMIT 50",
    )
    .bind(since)
    .fetch_all(&h.db)
    .await?;
    Ok(Json(json!({
        "minutes": minutes, "total": total, "points": points,
        "tools": top.iter().map(|t| json!({"server_id": t.0, "server": t.1, "tool": t.2, "requests": t.3, "errors": t.4, "avg_ms": t.5})).collect::<Vec<_>>(),
        "servers": per.iter().map(|t| json!({"server_id": t.0, "server": t.1, "requests": t.2, "errors": t.3, "avg_ms": t.4})).collect::<Vec<_>>(),
        "log_days": h.settings.load().logs.request_log_days, "dropped": h.metrics.dropped.load(std::sync::atomic::Ordering::Relaxed),
    })))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Page {
    before: Option<i64>,
    q: String,
    failed: bool,
    server: String,
}
async fn requests(c: Ctx, Query(p): Query<Page>) -> ApiResult<Json<Value>> {
    #[derive(sqlx::FromRow, serde::Serialize)]
    struct Row {
        id: i64,
        ts: i64,
        method: String,
        server: Option<String>,
        tool: Option<String>,
        group_slug: Option<String>,
        username: Option<String>,
        credential: Option<String>,
        client: Option<String>,
        ok: bool,
        duration_us: i64,
        upstream_us: i64,
        error: Option<String>,
    }
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT l.id,l.ts,l.method,l.server,l.tool,l.group_slug,u.username,l.credential,l.client,l.ok,l.duration_us,l.upstream_us,l.error
         FROM request_log l LEFT JOIN users u ON u.id=l.user_id
         WHERE l.id<? AND (? OR l.user_id=?) AND (?='' OR l.server_id=?) AND (NOT ? OR l.ok=0) AND (?='' OR instr(lower(coalesce(l.tool,'')||' '||coalesce(l.server,'')||' '||coalesce(l.credential,'')||' '||coalesce(l.error,'')),?)>0)
         ORDER BY l.id DESC LIMIT 100",
    )
    .bind(p.before.unwrap_or(i64::MAX))
    .bind(c.user.role >= Role::Operator)
    .bind(&c.user.user_id)
    .bind(&p.server)
    .bind(&p.server)
    .bind(p.failed)
    .bind(&p.q)
    .bind(p.q.to_lowercase())
    .fetch_all(&c.hub.db)
    .await?;
    Ok(Json(json!(rows)))
}
async fn audit_log(c: Ctx, Query(p): Query<Page>) -> ApiResult<Json<Value>> {
    type Row = (i64, i64, Option<String>, String, String, String, Option<String>, bool);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id,ts,user,action,target,detail,ip,ok FROM audit_log WHERE id<? AND (NOT ? OR ok=0) AND (?='' OR instr(lower(coalesce(user,'')||' '||action||' '||detail||' '||coalesce(ip,'')),?)>0) ORDER BY id DESC LIMIT 100",
    )
    .bind(p.before.unwrap_or(i64::MAX))
    .bind(p.failed)
    .bind(&p.q)
    .bind(p.q.to_lowercase())
    .fetch_all(&c.hub.db)
    .await?;
    Ok(Json(json!(
        rows.iter().map(|r| json!({"id": r.0, "ts": r.1, "user": r.2, "action": r.3, "target": r.4, "detail": r.5, "ip": r.6, "ok": r.7})).collect::<Vec<_>>()
    )))
}

async fn connections(c: Ctx) -> Json<Value> {
    let all = c.user.role >= Role::Operator;
    let mut v: Vec<_> = c.hub.gateway.sessions.iter().map(|s| s.info.lock().unwrap().clone()).filter(|i| all || i.user_id == c.user.user_id).collect();
    v.sort_by_key(|i| std::cmp::Reverse(i.last_seen));
    let listeners = if all { c.hub.net.listeners().await } else { vec![] };
    let up: Vec<Value> = c
        .hub
        .gateway
        .table
        .load()
        .servers
        .values()
        .filter(|e| !e.up.connections().is_empty() && crate::native::Manager::of_server(&e.up.def.id).is_none())
        .map(|e| json!({"server_id": e.up.def.id, "server": e.up.def.name, "connections": e.up.connections().len()}))
        .collect();
    Json(json!({"sessions": v, "listeners": listeners, "upstream": up}))
}
async fn close_connection(c: Ctx, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let s = c.hub.gateway.sessions.get(&id).map(|s| s.clone()).ok_or_else(|| ApiError::not_found("Connection"))?;
    let mcp = s.info.lock().unwrap().mcp_id.clone().unwrap_or_else(|| id.clone());
    c.hub.mcp.close(&mcp).await;
    c.hub.gateway.end_session(&id);
    Ok(done())
}

/// Ends the stream when the hub stops or the session does.
fn live<S: Stream<Item = Sse> + Send + 'static>(c: Ctx, s: S) -> Response {
    let hub = c.hub.clone();
    let user = c.user.id_hash.clone();
    let end = async move {
        let mut t = tokio::time::interval(Duration::from_secs(20));
        loop {
            tokio::select! {
                () = hub.stop.cancelled() => return,
                _ = t.tick() => {
                    let ok: Result<i64, _> = sqlx::query_scalar("SELECT count(*) FROM sessions s JOIN users u ON u.id=s.user_id WHERE s.id_hash=? AND s.expires_at>? AND u.disabled=0")
                        .bind(&user).bind(now_ms()).fetch_one(&hub.db).await;
                    if ok.is_ok_and(|n| n == 0) {
                        return;
                    }
                }
            }
        }
    };
    let s = s.take_until(Box::pin(end)).map(Ok::<_, Infallible>);
    let mut r = SseBody::new(s).keep_alive(KeepAlive::new().interval(Duration::from_secs(15))).into_response();
    r.headers_mut().insert("x-accel-buffering", header::HeaderValue::from_static("no"));
    r
}
async fn events(c: Ctx) -> Response {
    let rx = tokio_stream::wrappers::BroadcastStream::new(c.hub.events.subscribe());
    // A slow reader that missed something is told to load everything again.
    let s = rx.map(|e| Sse::default().data(e.map_or_else(|_| r#"{"type":"resync"}"#.into(), |e: Event| serde_json::to_string(&e).unwrap_or_default())));
    live(c, futures::stream::once(async { Sse::default().data(r#"{"type":"hello"}"#) }).chain(s))
}
async fn log_stream(c: Ctx) -> Response {
    let (old, rx) = c.hub.logs.subscribe();
    let line = |l: &crate::logs::LogLine| Sse::default().data(serde_json::to_string(l).unwrap_or_default());
    let new = tokio_stream::wrappers::BroadcastStream::new(rx).filter_map(move |l| futures::future::ready(l.ok().map(|l| line(&l))));
    live(c, futures::stream::iter(old.iter().map(|l| line(l)).collect::<Vec<_>>()).chain(new))
}

#[derive(Deserialize)]
struct Q {
    q: String,
}
async fn search(c: Ctx, Query(Q { q }): Query<Q>) -> ApiResult<Json<Value>> {
    let q = q.trim().to_lowercase();
    if q.is_empty() {
        return Ok(Json(json!([])));
    }
    let has = |s: &str| s.to_lowercase().contains(&q);
    let mut out = vec![];
    let t = c.hub.gateway.table.load_full();
    let shown = |e: &&std::sync::Arc<crate::gateway::ServerEntry>| crate::native::Manager::of_server(&e.up.def.id).is_none();
    for e in t.servers.values().filter(shown).filter(|e| has(&e.up.def.name) || has(&e.up.def.slug)).take(6) {
        out.push(json!({"kind": "server", "title": e.up.def.name, "detail": e.up.def.slug, "id": e.up.def.id}));
    }
    let tools = || t.servers.values().filter(shown).flat_map(|e| e.tools.iter().map(move |t| (e, t)));
    let named = |t: &rmcp::model::Tool| has(&t.name) || t.title.as_deref().is_some_and(has);
    // Matches in the name come before matches in the description.
    for (e, tool) in
        tools().filter(|(_, t)| named(&t.tool)).chain(tools().filter(|(_, t)| !named(&t.tool) && t.tool.description.as_deref().is_some_and(has))).take(8)
    {
        out.push(json!({"kind": "tool", "title": tool.tool.name, "detail": e.up.def.name, "id": e.up.def.id}));
    }
    let me = c.hub.auth.session_principal(&c.user).await?;
    for g in t.groups.values().filter(|g| has(&g.group.name) || has(&g.group.slug)).filter(|g| c.hub.gateway.access(me.clone(), &g.group.slug).is_ok()).take(5)
    {
        out.push(json!({"kind": "group", "title": g.group.name, "detail": format!("/{}", g.group.slug), "id": g.group.id}));
    }
    let words: Vec<String> = q.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(|w| format!("\"{w}\"*")).collect();
    if !words.is_empty() {
        let rows: Vec<(String, String, String, String)> = sqlx::query_as(
            "SELECT c.registry_id,c.name,c.title,c.publisher FROM catalog_fts x JOIN catalog c ON c.id=x.rowid JOIN registries r ON r.id=c.registry_id AND r.enabled=1
             WHERE catalog_fts MATCH ? AND c.status='active' ORDER BY bm25(catalog_fts,10.0,5.0,1.0,3.0) LIMIT 6",
        )
        .bind(words.join(" "))
        .fetch_all(&c.hub.db)
        .await?;
        out.extend(rows.iter().map(|r| json!({"kind": "catalog", "title": r.2, "detail": r.3, "registry": r.0, "id": r.1})));
    }
    Ok(Json(json!(out)))
}

// ---- settings ----

/// Settings that only take effect through a controlled switch or a restart.
async fn settings(c: Ctx) -> ApiResult<Json<Value>> {
    let h = &c.hub;
    let s = h.settings.load_full();
    let pending = h.net.pending.lock().unwrap().clone();
    let last_rollback = h.net.last_rollback.lock().unwrap().clone();
    Ok(Json(json!({
        "settings": *s, "defaults": Settings::default(),
        "docker": update::method() == "docker", "pending": pending, "last_rollback": last_rollback,
        "listeners": h.net.listeners().await, "local_ip": tls::local_ip(), "confirm_seconds": net::CONFIRM_SECS,
        "certificates": {"self_signed": tls::info(&h.data_dir, Tls::SelfSigned), "custom": tls::info(&h.data_dir, Tls::Custom)},
        "autostart": service::autostart(), "backup_passphrase": backup::stored_passphrase(&h.db, &h.key).await?.is_some(),
        "update_repository": update::REPOSITORY, "update_token": update::stored_token(&h.db, &h.key).await?.is_some(),
    })))
}

#[derive(Deserialize, JsonSchema)]
struct Save {
    settings: Settings,
}
/// Stores everything but the network section, which has its own safe path.
async fn store_settings(c: &Ctx, mut new: Settings) -> ApiResult<()> {
    let _one = c.hub.admin_lock.lock().await;
    let pending = c.hub.net.pending.lock().unwrap().is_some();
    if pending {
        return Err(ApiError::conflict("Confirm or cancel the network change first"));
    }
    new.network = c.hub.settings.load().network.clone();
    new.validate().map_err(|e| ApiError::bad(e.to_string()))?;
    new.save(&c.hub.db, Some(&c.user.username)).await?;
    c.hub.update_settings(|s| *s = new);
    c.hub.market.wake.iter().for_each(|w| w.notify_one());
    Ok(())
}
async fn save_settings(c: Ctx, Body(b): Body<Save>) -> ApiResult<Response> {
    let old = serde_json::to_value(&*c.hub.settings.load_full())?;
    if b.settings.network != c.hub.settings.load().network {
        return Err(ApiError::bad("Change network settings through /network/apply"));
    }
    let new = serde_json::to_value(&b.settings)?;
    store_settings(&c, b.settings).await?;
    Ok(audited(changes(&old, &new).join(", "), json!({"ok": true})))
}
/// Names of the settings that differ, for the audit log.
fn changes(old: &Value, new: &Value) -> Vec<String> {
    let mut out = vec![];
    for (section, v) in new.as_object().into_iter().flatten() {
        for (k, v) in v.as_object().into_iter().flatten() {
            if old[section][k] != *v {
                out.push(format!("{section}.{k}"));
            }
        }
    }
    out
}
async fn history(c: Ctx) -> ApiResult<Json<Value>> {
    let rows: Vec<(i64, i64, Option<String>, String)> =
        sqlx::query_as("SELECT id,created_at,user,value FROM settings_history ORDER BY id DESC").fetch_all(&c.hub.db).await?;
    let mut newer = serde_json::to_value(&*c.hub.settings.load_full())?;
    let mut out = vec![];
    for (id, ts, user, value) in rows {
        let v: Value = serde_json::from_str(&value)?;
        // Each entry holds the state before a change, so the difference to the next newer one is that change.
        out.push(json!({"id": id, "changed_at": ts, "user": user, "changes": changes(&v, &newer)}));
        newer = v;
    }
    Ok(Json(json!(out)))
}
#[derive(Deserialize, JsonSchema)]
struct HistoryId {
    id: i64,
}
async fn rollback(c: Ctx, Body(b): Body<HistoryId>) -> ApiResult<Json<Value>> {
    let v: String = sqlx::query_scalar("SELECT value FROM settings_history WHERE id=?")
        .bind(b.id)
        .fetch_optional(&c.hub.db)
        .await?
        .ok_or_else(|| ApiError::not_found("Entry"))?;
    let s: Settings = serde_json::from_str(&v).map_err(|_| ApiError::conflict("Those settings come from another version"))?;
    let network = s.network.clone();
    store_settings(&c, s).await?;
    // The caller applies network differences through the safe path, if there are any.
    let differs = network != c.hub.settings.load().network;
    Ok(Json(json!({"ok": true, "network": differs.then_some(network)})))
}

#[derive(Deserialize, JsonSchema)]
struct CheckPort {
    bind: String,
    port: u16,
}
async fn check_port(c: Ctx, Body(b): Body<CheckPort>) -> ApiResult<Json<Value>> {
    let ip = b.bind.parse().map_err(|_| ApiError::bad("That is not an IP address"))?;
    let own = c.hub.net.listeners().await.iter().any(|l| l["address"].as_str().is_some_and(|a| a.rsplit(':').next() == Some(&b.port.to_string())));
    let r = net::port_free(ip, b.port);
    Ok(Json(json!({"free": r.is_ok() || own, "in_use_by_hub": own, "error": if own { None } else { r.err().map(|e| e.to_string()) }})))
}
#[derive(Deserialize, JsonSchema)]
struct Apply {
    network: Network,
}
async fn apply_network(c: Ctx, Body(b): Body<Apply>) -> ApiResult<Response> {
    let mut s = (*c.hub.settings.load_full()).clone();
    s.network = b.network.clone();
    s.validate().map_err(|e| ApiError::bad(e.to_string()))?;
    let p = c.hub.net.apply(&c.hub, b.network.clone()).await.map_err(|e| ApiError::conflict(e.to_string()))?;
    let n = &b.network;
    // Where the dashboard will be: same host name, unless the hub now listens on one address only.
    let host = match n.bind.parse::<std::net::IpAddr>() {
        Ok(ip) if !ip.is_unspecified() => {
            if ip.is_ipv6() {
                format!("[{ip}]")
            } else {
                ip.to_string()
            }
        }
        _ => url::Url::parse(&format!("http://{}", c.info.host)).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_else(|| "localhost".into()),
    };
    let new_url = format!("{}://{host}:{}", if n.tls == Tls::Off { "http" } else { "https" }, n.port);
    Ok(audited(format!("{new_url}, MCP port {}, path {}", n.mcp_port, n.mcp_path), json!({"id": p.id, "expires_at": p.expires_at, "url": new_url})))
}
#[derive(Deserialize, JsonSchema)]
struct Change {
    id: String,
}
async fn confirm_network(c: Ctx, Body(b): Body<Change>) -> ApiResult<Json<Value>> {
    c.hub.net.confirm(&c.hub, &b.id, &c.user.username, c.via).await.map_err(|e| ApiError::conflict(e.to_string()))?;
    Ok(done())
}
async fn cancel_network(c: Ctx) -> ApiResult<Json<Value>> {
    c.hub.net.cancel(&c.hub).await.map_err(|e| ApiError::conflict(e.to_string()))?;
    Ok(done())
}

#[derive(Deserialize, JsonSchema)]
struct Certificate {
    /// Certificate chain in PEM format.
    certificate: String,
    /// Private key in PEM format.
    key: String,
}
async fn upload_tls(c: Ctx, Body(b): Body<Certificate>) -> ApiResult<Json<Value>> {
    tls::save(&c.hub.data_dir, Tls::Custom, &b.certificate, &b.key).map_err(|e| ApiError::bad(e.to_string()))?;
    swap_certificate(&c, Tls::Custom);
    Ok(Json(json!(tls::info(&c.hub.data_dir, Tls::Custom))))
}
#[derive(Deserialize, JsonSchema)]
struct SelfSigned {
    /// Extra host names and addresses to include.
    #[serde(default)]
    names: Vec<String>,
}
async fn self_signed(c: Ctx, Body(b): Body<SelfSigned>) -> ApiResult<Json<Value>> {
    tls::generate(&c.hub.data_dir, b.names).map_err(|e| ApiError::bad(e.to_string()))?;
    swap_certificate(&c, Tls::SelfSigned);
    Ok(Json(json!(tls::info(&c.hub.data_dir, Tls::SelfSigned))))
}
fn swap_certificate(c: &Ctx, kind: Tls) {
    if c.hub.settings.load().network.tls == kind {
        let hub = c.hub.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(400)).await;
            if let Err(e) = hub.net.reload_tls(&hub).await {
                tracing::error!(target: "hub::net", "loading the new certificate failed: {e}");
            }
        });
    }
}

// ---- backups ----

async fn backups(c: Ctx) -> ApiResult<Json<Value>> {
    let s = c.hub.settings.load();
    Ok(Json(
        json!({"items": backup::list(&c.hub.data_dir), "passphrase_set": backup::stored_passphrase(&c.hub.db, &c.hub.key).await?.is_some(), "schedule": s.backup}),
    ))
}
#[derive(Deserialize, JsonSchema)]
struct NewBackup {
    /// Needed to restore on another machine. Without it the backup only opens on this hub.
    passphrase: Option<String>,
}
async fn create_backup(c: Ctx, Body(b): Body<NewBackup>) -> ApiResult<Response> {
    let _one = c.hub.admin_lock.lock().await;
    let pass = b.passphrase.filter(|p| !p.is_empty());
    let i = backup::create(&c.hub.data_dir, &c.hub.db, &c.hub.key, "manual", pass.as_deref()).await.map_err(|e| ApiError::bad(e.to_string()))?;
    let _ = c.hub.events.send(Event::Backup);
    Ok(audited(i.name.clone(), json!(i)))
}
fn backup_path(c: &Ctx, name: &str) -> ApiResult<std::path::PathBuf> {
    backup::path_of(&c.hub.data_dir, name).ok_or_else(|| ApiError::not_found("Backup"))
}
async fn download_backup(c: Ctx, Path(name): Path<String>) -> ApiResult<Response> {
    let f = tokio::fs::File::open(backup_path(&c, &name)?).await?;
    let size = f.metadata().await?.len();
    c.hub.audit(Some(&c.user.username), "backup.download", &name, "", Some(c.info.ip), true).await;
    let headers = [
        (header::CONTENT_TYPE, "application/octet-stream".to_string()),
        (header::CONTENT_LENGTH, size.to_string()),
        (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\"")),
    ];
    Ok((headers, axum::body::Body::from_stream(tokio_util::io::ReaderStream::new(f))).into_response())
}
async fn delete_backup(c: Ctx, Path(name): Path<String>) -> ApiResult<Json<Value>> {
    std::fs::remove_file(backup_path(&c, &name)?)?;
    let _ = c.hub.events.send(Event::Backup);
    Ok(done())
}
async fn upload_backup(c: Ctx, body: axum::body::Body) -> ApiResult<Response> {
    use tokio::io::AsyncWriteExt;
    let dir = backup::dir(&c.hub.data_dir);
    std::fs::create_dir_all(&dir)?;
    // Named like the hub's own files, so it appears in the list and nothing from the request reaches the path.
    let name = format!("hkmcp-uploaded-portable-v0-{}.hkbak", chrono::Utc::now().format("%Y%m%dT%H%M%SZ"));
    let part = dir.join(format!(".{name}.part"));
    crypto::write_private(&part, b"")?;
    let write = async {
        let mut f = tokio::fs::OpenOptions::new().write(true).open(&part).await?;
        let mut s = body.into_data_stream();
        let mut start: Vec<u8> = vec![];
        while let Some(chunk) = s.next().await {
            let chunk: Bytes = chunk.map_err(|_| ApiError::bad("The upload was interrupted or is too large"))?;
            if start.len() < 22 {
                start.extend_from_slice(&chunk[..chunk.len().min(22)]);
            }
            f.write_all(&chunk).await?;
        }
        f.flush().await?;
        if !start.starts_with(b"age-encryption.org/v1") {
            return Err(ApiError::bad("This is not an HKMCP Hub backup"));
        }
        Ok::<_, ApiError>(())
    };
    if let Err(e) = write.await {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    std::fs::rename(&part, dir.join(&name))?;
    let _ = c.hub.events.send(Event::Backup);
    Ok(audited(name.clone(), json!({"name": name})))
}
#[derive(Deserialize, JsonSchema)]
struct Restore {
    passphrase: Option<String>,
    /// Only check the backup and report what it holds.
    #[serde(default)]
    check: bool,
}
async fn restore_backup(c: Ctx, Path(name): Path<String>, Body(b): Body<Restore>) -> ApiResult<Response> {
    let _one = c.hub.admin_lock.lock().await;
    let path = backup_path(&c, &name)?;
    let stored = backup::stored_passphrase(&c.hub.db, &c.hub.key).await?;
    let pass = b.passphrase.filter(|p| !p.is_empty()).or(stored);
    let r = backup::restore(&c.hub.data_dir, &c.hub.key, &path, pass.as_deref(), !b.check).await.map_err(|e| ApiError::bad(e.to_string()))?;
    if !b.check {
        restart_soon(&c.hub);
    }
    Ok(audited(format!("{name}{}", if b.check { " (check only)" } else { "" }), json!(r)))
}
#[derive(Deserialize, JsonSchema)]
struct Passphrase {
    /// Null removes the passphrase.
    passphrase: Option<String>,
}
async fn set_passphrase(c: Ctx, Body(b): Body<Passphrase>) -> ApiResult<Response> {
    let p = b.passphrase.filter(|p| !p.is_empty());
    if p.as_ref().is_some_and(|p| p.chars().count() < 10) {
        return Err(ApiError::bad("Use a passphrase with at least 10 characters"));
    }
    backup::set_passphrase(&c.hub, p.as_deref()).await?;
    Ok(audited(if p.is_some() { "set" } else { "cleared" }, json!({"ok": true})))
}

#[derive(Deserialize, JsonSchema)]
struct Token {
    /// Null removes the token.
    token: Option<String>,
}
async fn set_token(c: Ctx, Body(b): Body<Token>) -> ApiResult<Response> {
    let t = b.token.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    if t.as_ref().is_some_and(|t| t.len() > 500 || !t.chars().all(|c| c.is_ascii_graphic())) {
        return Err(ApiError::bad("This does not look like a GitHub token"));
    }
    update::set_token(&c.hub, t.as_deref()).await?;
    Ok(audited(if t.is_some() { "set" } else { "cleared" }, json!({"ok": true})))
}

/// Tables that make up an export, in the order they must be written.
async fn export_config(c: Ctx) -> ApiResult<Json<Value>> {
    let h = &c.hub;
    let mut servers = vec![];
    // The managers' servers and credentials are not part of this file; an encrypted backup holds them.
    for d in h.gateway.load_defs().await?.into_iter().filter(|d| crate::native::Manager::of_server(&d.id).is_none()) {
        servers.push(json!({
            "id": d.id, "slug": d.slug, "name": d.name, "kind": d.kind, "enabled": d.enabled, "config": d.config,
            "missing_secrets": {"env": d.secrets.env.keys().collect::<Vec<_>>(), "headers": d.secrets.headers.keys().collect::<Vec<_>>(), "variables": d.secrets.variables.keys().collect::<Vec<_>>()},
        }));
    }
    type G = (String, String, String, String, bool, bool, bool, bool, bool, bool, i64, i64, i64);
    let groups: Vec<G> = sqlx::query_as("SELECT id,slug,name,description,enabled,include_all,read_only,expose_resources,expose_prompts,restrict_users,rate_limit_per_min,max_concurrency,timeout_secs FROM groups").fetch_all(&h.db).await?;
    let members: Vec<(String, String, Option<String>)> = sqlx::query_as("SELECT group_id,server_id,tools FROM group_servers").fetch_all(&h.db).await?;
    let groups: Vec<Value> = groups
        .into_iter()
        .map(|g| {
            let m: Vec<Value> = members.iter().filter(|m| m.0 == g.0).map(|m| json!({"server_id": m.1, "tools": m.2.as_deref().and_then(|t| serde_json::from_str::<Value>(t).ok())})).collect();
            json!({"slug": g.1, "name": g.2, "description": g.3, "enabled": g.4, "include_all": g.5, "read_only": g.6, "expose_resources": g.7, "expose_prompts": g.8,
                "restrict_users": g.9, "rate_limit_per_min": g.10, "max_concurrency": g.11, "timeout_secs": g.12, "servers": m})
        })
        .collect();
    Ok(Json(
        json!({"format": "hkmcp-config-1", "version": env!("CARGO_PKG_VERSION"), "settings": *h.settings.load_full(), "servers": servers, "groups": groups}),
    ))
}
#[derive(Deserialize, JsonSchema)]
struct ImportConfig {
    /// The exported file's content.
    data: Value,
    #[serde(default)]
    dry_run: bool,
}
async fn import_config(c: Ctx, Body(b): Body<ImportConfig>) -> ApiResult<Response> {
    use crate::gateway::{
        config::{Kind, Secrets, ServerConfig, validate},
        store::{self, NewServer},
    };
    let d = &b.data;
    if d["format"] != "hkmcp-config-1" {
        return Err(ApiError::bad("This is not an HKMCP Hub configuration export"));
    }
    let mut notes = vec![];
    let mut settings = None;
    if d["settings"].is_object() {
        let s: Settings = serde_json::from_value(d["settings"].clone()).map_err(|e| ApiError::bad(format!("Settings: {e}")))?;
        s.validate().map_err(|e| ApiError::bad(e.to_string()))?;
        if s.network != c.hub.settings.load().network {
            notes.push("Network settings are not imported. Change them under Settings, Network.".to_string());
        }
        settings = Some(s);
    }
    let limits = settings.clone().unwrap_or_else(|| (*c.hub.settings.load_full()).clone());
    let have: std::collections::HashSet<String> = sqlx::query_scalar::<_, String>("SELECT slug FROM servers").fetch_all(&c.hub.db).await?.into_iter().collect();
    let mut plan = vec![];
    // Endpoints may offer the hub's own managers, which every hub has under the same id.
    let mut ids: std::collections::HashMap<String, String> =
        crate::native::Manager::ALL.iter().map(|m| (m.server_id().to_string(), m.server_id().to_string())).collect();
    for s in d["servers"].as_array().into_iter().flatten() {
        let name = s["name"].as_str().unwrap_or("").to_string();
        let slug = s["slug"].as_str().unwrap_or("").to_string();
        if have.contains(&slug) {
            let id: String = sqlx::query_scalar("SELECT id FROM servers WHERE slug=?").bind(&slug).fetch_one(&c.hub.db).await?;
            ids.insert(s["id"].as_str().unwrap_or("").into(), id);
            notes.push(format!("{name} exists already and is left as it is."));
            continue;
        }
        let kind: Kind = serde_json::from_value(s["kind"].clone()).map_err(|e| ApiError::bad(format!("{name}: {e}")))?;
        let config: ServerConfig = serde_json::from_value(s["config"].clone()).map_err(|e| ApiError::bad(format!("{name}: {e}")))?;
        let missing: Vec<String> = ["env", "headers", "variables"]
            .iter()
            .flat_map(|k| s["missing_secrets"][k].as_array().into_iter().flatten())
            .filter_map(|v| v.as_str().map(String::from))
            .collect();
        let mut on = s["enabled"] == true;
        if !missing.is_empty() {
            on = false;
            notes.push(format!("{name} is added turned off. Enter these credentials first: {}.", missing.join(", ")));
        }
        if kind == Kind::Stdio && which::which(&config.command).is_err() {
            notes.push(format!("{name} needs {}, which was not found on this machine.", config.command));
        }
        // Variables that hold secrets are missing on purpose; stand-ins let the rest be checked and saved.
        let stand_in = Secrets { variables: missing.iter().map(|m| (m.clone(), String::from("missing"))).collect(), ..Default::default() };
        validate(kind, &config, &stand_in, &limits).map_err(|e| ApiError::bad(format!("{name}: {e}")))?;
        let vars =
            s["missing_secrets"]["variables"].as_array().into_iter().flatten().filter_map(|v| Some((v.as_str()?.to_string(), "missing".to_string()))).collect();
        let new = NewServer {
            name,
            slug: Some(slug),
            description: String::new(),
            kind,
            config,
            secrets: Secrets { variables: vars, ..Default::default() },
            enabled: on,
            source: None,
            approved_by: c.user.username.clone(),
        };
        plan.push((s["id"].as_str().unwrap_or("").to_string(), new));
    }
    let groups: Vec<&Value> = d["groups"].as_array().into_iter().flatten().filter(|g| g["slug"] != "").collect();
    let summary = json!({"servers": plan.iter().map(|p| p.1.name.clone()).collect::<Vec<_>>(), "groups": groups.iter().map(|g| g["name"].clone()).collect::<Vec<_>>(), "settings": settings.is_some(), "notes": notes});
    if b.dry_run {
        return Ok(audited("checked", summary));
    }
    if let Some(s) = settings {
        store_settings(&c, s).await?;
    }
    for (old, new) in plan {
        ids.insert(old, store::insert(&c.hub, new).await?);
    }
    for g in groups {
        let id = crypto::new_id();
        let r = sqlx::query("INSERT OR IGNORE INTO groups(id,slug,name,description,enabled,include_all,read_only,expose_resources,expose_prompts,restrict_users,rate_limit_per_min,max_concurrency,timeout_secs,created_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?)")
            .bind(&id)
            .bind(g["slug"].as_str().filter(|s| s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')).ok_or_else(|| ApiError::bad("An endpoint has an invalid address"))?)
            .bind(g["name"].as_str().unwrap_or("Endpoint"))
            .bind(g["description"].as_str().unwrap_or(""))
            .bind(g["enabled"] == true)
            .bind(g["include_all"] == true)
            .bind(g["read_only"] == true)
            .bind(g["expose_resources"] != false)
            .bind(g["expose_prompts"] != false)
            .bind(g["restrict_users"] == true)
            .bind(g["rate_limit_per_min"].as_u64().unwrap_or(0) as u32)
            .bind(g["max_concurrency"].as_u64().unwrap_or(0) as u32)
            .bind(g["timeout_secs"].as_u64().unwrap_or(0) as u32)
            .bind(now_ms())
            .execute(&c.hub.db)
            .await?;
        if r.rows_affected() == 0 {
            continue;
        }
        for m in g["servers"].as_array().into_iter().flatten() {
            if let Some(server) = m["server_id"].as_str().and_then(|s| ids.get(s)) {
                let tools = m["tools"].is_array().then(|| m["tools"].to_string());
                sqlx::query("INSERT INTO group_servers(group_id,server_id,tools) VALUES(?,?,?)").bind(&id).bind(server).bind(tools).execute(&c.hub.db).await?;
            }
        }
    }
    c.hub.gateway.reload().await?;
    Ok(audited("imported", summary))
}

// ---- system ----

async fn system(c: Ctx) -> Json<Value> {
    let h = &c.hub;
    let u = h.update.lock().unwrap().clone();
    let mut v = json!({
        "version": env!("CARGO_PKG_VERSION"), "os": std::env::consts::OS, "arch": std::env::consts::ARCH, "uptime_ms": h.started.elapsed().as_millis() as u64,
        "started_at": h.started_at, "docker": update::method() == "docker", "service": service::installed(), "autostart": service::autostart(),
        "update": u, "update_method": update::method(), "can_verify_updates": update::PUBLIC_KEY.is_some(), "schema": crate::db::latest_schema(),
    });
    #[cfg(target_os = "linux")]
    {
        v["update_failure"] = json!(update::helper::failure());
    }
    if c.admin() {
        v["data_dir"] = json!(h.data_dir);
        v["host"] = json!(sysinfo::System::host_name().ok());
        v["os_version"] = json!(sysinfo::System::long_os_version().ok());
    }
    Json(v)
}
/// Leaves time for this request's answer to reach the browser.
fn restart_soon(hub: &Arc<Hub>) {
    let hub = hub.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(700)).await;
        hub.request_restart();
    });
}
async fn restart(c: Ctx) -> Json<Value> {
    restart_soon(&c.hub);
    done()
}
#[derive(Deserialize, JsonSchema)]
struct Autostart {
    enabled: bool,
}
async fn autostart(_: Ctx, Body(b): Body<Autostart>) -> ApiResult<Json<Value>> {
    if service::autostart().is_none() {
        return Err(ApiError::conflict("The hub is not installed as a service here"));
    }
    service::set_autostart(b.enabled).map_err(|e| ApiError::conflict(e.to_string()))?;
    Ok(done())
}
async fn check_update(c: Ctx) -> ApiResult<Json<Value>> {
    Ok(Json(json!(update::check(&c.hub).await?)))
}
#[derive(Deserialize, JsonSchema)]
struct Version {
    version: String,
}
async fn apply_update(c: Ctx, Body(b): Body<Version>) -> ApiResult<Response> {
    let method = update::method();
    match method {
        "docker" => return Err(ApiError::conflict("Update the container instead: docker compose pull && docker compose up -d")),
        "command" => return Err(ApiError::conflict("Run this on the server: sudo hkmcp-hub update")),
        _ => {}
    }
    let _one = c.hub.admin_lock.lock().await;
    let settings = c.hub.settings.load_full();
    let source = update::Source::load(&settings.updates.feed_url, &c.hub.db, &c.hub.key).await?;
    let rel = source.fetch().await.map_err(|e| ApiError::upstream(e.to_string()))?;
    if rel.version != b.version {
        return Err(ApiError::conflict(format!("The latest version is now {}. Review it again.", rel.version)));
    }
    #[cfg(target_os = "linux")]
    if method == "service" {
        update::helper::request(&c.hub.data_dir, &c.hub.db, &c.hub.key, &source, &rel, settings.network.local_url())
            .await
            .map_err(|e| ApiError::conflict(e.to_string()))?;
        return Ok(audited(format!("to {}", rel.version), json!({"ok": true})));
    }
    update::install(&c.hub.data_dir, &c.hub.db, &c.hub.key, &source, &rel).await.map_err(|e| ApiError::conflict(e.to_string()))?;
    restart_soon(&c.hub);
    Ok(audited(format!("to {}", rel.version), json!({"ok": true})))
}
