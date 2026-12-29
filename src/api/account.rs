//! Sign-in, users, API keys and OAuth approvals.
use super::*;
use crate::{
    app::SETUP_TOKEN_FILE,
    auth::{check_password_rules, check_totp, check_username, oauth, totp},
    gateway::Event,
    settings::{Tls, now_ms},
};
use axum::extract::Path;
use base64::Engine;
use serde::Deserialize;

pub(super) fn routes(a: &mut Api) {
    a.tag = "account";
    a.get("/auth/state", OPEN, "Whether setup is needed and who is signed in", state);
    a.post::<Setup, _, _>("/auth/setup", OPEN, "", "Create the first administrator", setup);
    a.post::<Login, _, _>("/auth/login", OPEN, "", "Sign in", login);
    a.post::<(), _, _>("/auth/logout", VIEWER, "auth.logout", "Sign out", logout);
    a.post::<Password, _, _>("/auth/password", VIEWER, "auth.password", "Change your password", password);
    a.post::<Confirm, _, _>("/auth/totp/begin", VIEWER, "auth.totp_begin", "Start setting up two-factor sign-in", totp_begin);
    a.post::<Code, _, _>("/auth/totp/enable", VIEWER, "auth.totp_enable", "Turn on two-factor sign-in", totp_enable);
    a.post::<Confirm, _, _>("/auth/totp/disable", VIEWER, "auth.totp_disable", "Turn off two-factor sign-in", totp_disable);
    a.get("/auth/sessions", VIEWER, "Your dashboard sessions", sessions);
    a.delete("/auth/sessions/{id}", VIEWER, "auth.session_end", "End one of your sessions", end_session);
    a.tag = "users";
    a.get("/users", OPERATOR, "List users", users);
    a.post::<NewUser, _, _>("/users", ADMIN, "user.create", "Create a user", create_user);
    a.write::<EditUser, _, _>(Method::PATCH, "/users/{id}", ADMIN, "user.update", "Change a user", edit_user);
    a.delete("/users/{id}", ADMIN, "user.delete", "Delete a user", delete_user);
    a.write::<Denies, _, _>(Method::PUT, "/users/{id}/denies", ADMIN, "user.denies", "Set the tools a user may not call", set_denies);
    a.tag = "keys";
    a.get("/keys", VIEWER, "API keys: your own, or all for administrators", keys);
    a.post::<NewKey, _, _>("/keys", OPERATOR, "key.create", "Create an API key. The key is shown once", create_key);
    a.delete("/keys/{id}", VIEWER, "key.revoke", "Revoke an API key", revoke_key);
    a.get("/grants", VIEWER, "Apps connected through OAuth", grants);
    a.write::<EditGrant, _, _>(Method::PATCH, "/grants/{id}", VIEWER, "grant.update", "Change whether an app of yours may only read", edit_grant);
    a.delete("/grants/{id}", VIEWER, "grant.revoke", "Disconnect an app", revoke_grant);
    a.get("/oauth/pending/{id}", VIEWER, "An app waiting for approval", pending);
    a.post::<Decide, _, _>("/oauth/decide", VIEWER, "oauth.decide", "Approve or refuse an app", decide);
}

fn user_json(s: &Session, totp_on: bool) -> Value {
    json!({"id": s.user_id, "username": s.username, "role": s.role, "totp_enabled": totp_on})
}

async fn state(State(hub): State<Arc<Hub>>, h: HeaderMap) -> ApiResult<Json<Value>> {
    let s = hub.settings.load();
    let session = match cookie(&h) {
        Some(t) => hub.auth.session(t).await,
        None => None,
    };
    let mut out = json!({
        "needs_setup": hub.auth.needs_setup().await?, "user": null, "csrf": null,
        "server_name": s.general.server_name, "language": s.general.language, "theme": s.general.theme,
    });
    if let Some(u) = session {
        let on: bool = sqlx::query_scalar("SELECT totp_enabled FROM users WHERE id=?").bind(&u.user_id).fetch_one(&hub.db).await?;
        out["user"] = user_json(&u, on);
        out["csrf"] = json!(u.csrf);
        out["version"] = json!(env!("CARGO_PKG_VERSION"));
        out["load_icons"] = json!(s.marketplace.load_icons);
    }
    Ok(Json(out))
}

fn session_cookie(token: &str, hours: u32, https: bool) -> String {
    let secure = if https { "; Secure" } else { "" };
    // Lax, because OAuth sign-ins come back from another site with a top-level navigation.
    format!("{SESSION_COOKIE}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={}{secure}", u64::from(hours) * 3600)
}

async fn begin(hub: &Hub, info: &ClientInfo, h: &HeaderMap, user_id: &str, name: &str, role: Role) -> ApiResult<Response> {
    let s = hub.settings.load();
    let agent = h.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("");
    let (token, csrf) = hub.auth.create_session(user_id, s.security.session_hours, info.ip, agent).await?;
    let https = info.https || s.network.tls != Tls::Off;
    let cookie = session_cookie(&token, s.security.session_hours, https);
    Ok(([(header::SET_COOKIE, cookie)], Json(json!({"csrf": csrf, "user": {"id": user_id, "username": name, "role": role}}))).into_response())
}

#[derive(Deserialize, JsonSchema)]
struct Setup {
    /// Printed in the log at first start and stored in the data folder.
    token: String,
    username: String,
    password: String,
}
async fn setup(State(hub): State<Arc<Hub>>, axum::Extension(info): axum::Extension<ClientInfo>, h: HeaderMap, Body(b): Body<Setup>) -> ApiResult<Response> {
    if !hub.auth.allow_attempt(&format!("setup:{}", info.ip), 10) {
        return Err(ApiError::new(StatusCode::TOO_MANY_REQUESTS, "too_many_attempts", "Too many attempts. Wait a minute."));
    }
    let good = hub.auth.setup_token.lock().unwrap().as_ref().is_some_and(|t| crypto::ct_eq(t, b.token.trim()));
    if !good {
        return Err(ApiError::forbidden("That setup code is wrong or was already used"));
    }
    check_username(&b.username)?;
    check_password_rules(&b.password)?;
    let hash = hub.auth.hash_password(&b.password).await?;
    let id = crypto::new_id();
    // The condition lets only one of two racing requests win.
    let r = sqlx::query("INSERT INTO users(id,username,password_hash,role,created_at) SELECT ?,?,?,'admin',? WHERE NOT EXISTS (SELECT 1 FROM users)")
        .bind(&id)
        .bind(&b.username)
        .bind(hash)
        .bind(now_ms())
        .execute(&hub.db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::conflict("Setup is already complete"));
    }
    *hub.auth.setup_token.lock().unwrap() = None;
    let _ = std::fs::remove_file(hub.data_dir.join(SETUP_TOKEN_FILE));
    hub.audit(Some(&b.username), "auth.setup", "", "first administrator created", Some(info.ip), true).await;
    begin(&hub, &info, &h, &id, &b.username, Role::Admin).await
}

#[derive(Deserialize, JsonSchema)]
struct Login {
    username: String,
    password: String,
    /// Six digits, when two-factor sign-in is on.
    code: Option<String>,
}
async fn login(State(hub): State<Arc<Hub>>, axum::Extension(info): axum::Extension<ClientInfo>, h: HeaderMap, Body(b): Body<Login>) -> ApiResult<Response> {
    let limit = hub.settings.load().security.login_attempts_per_minute;
    let name: String = b.username.chars().take(80).collect();
    match hub.auth.login(&b.username, &b.password, b.code.as_deref(), info.ip, limit).await {
        Ok((id, name, role)) => {
            hub.audit(Some(&name), "auth.login", "", "", Some(info.ip), true).await;
            begin(&hub, &info, &h, &id, &name, role).await
        }
        Err(e) => {
            if e.code != "totp_required" {
                hub.audit(Some(&name), "auth.login", "", e.code, Some(info.ip), false).await;
            }
            Err(e)
        }
    }
}

async fn logout(c: Ctx) -> ApiResult<Response> {
    c.hub.auth.end_session(&c.user.id_hash).await?;
    let gone = format!("{SESSION_COOKIE}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0");
    Ok(([(header::SET_COOKIE, gone)], done()).into_response())
}

/// Asks for the password again before a sensitive change to the account.
async fn check_password(c: &Ctx, password: &str) -> ApiResult<()> {
    if !c.hub.auth.allow_attempt(&format!("reauth:{}", c.user.user_id), 10) {
        return Err(ApiError::new(StatusCode::TOO_MANY_REQUESTS, "too_many_attempts", "Too many attempts. Wait a minute."));
    }
    let hash: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id=?").bind(&c.user.user_id).fetch_one(&c.hub.db).await?;
    if c.hub.auth.verify_password(password, &hash).await? { Ok(()) } else { Err(ApiError::forbidden("That is not your current password")) }
}

#[derive(Deserialize, JsonSchema)]
struct Password {
    current: String,
    new: String,
}
async fn password(c: Ctx, Body(b): Body<Password>) -> ApiResult<Json<Value>> {
    check_password(&c, &b.current).await?;
    check_password_rules(&b.new)?;
    let hash = c.hub.auth.hash_password(&b.new).await?;
    sqlx::query("UPDATE users SET password_hash=? WHERE id=?").bind(hash).bind(&c.user.user_id).execute(&c.hub.db).await?;
    sqlx::query("DELETE FROM sessions WHERE user_id=? AND id_hash<>?").bind(&c.user.user_id).bind(&c.user.id_hash).execute(&c.hub.db).await?;
    c.hub.auth.invalidate();
    Ok(done())
}

#[derive(Deserialize, JsonSchema)]
struct Confirm {
    /// Your current password.
    password: String,
}
#[derive(Deserialize, JsonSchema)]
struct Code {
    code: String,
}
async fn totp_begin(c: Ctx, Body(b): Body<Confirm>) -> ApiResult<Json<Value>> {
    check_password(&c, &b.password).await?;
    let secret = crypto::random_bytes::<20>();
    let sealed = c.hub.key.seal(&format!("totp:{}", c.user.user_id), &secret)?;
    let r = sqlx::query("UPDATE users SET totp_secret=? WHERE id=? AND totp_enabled=0").bind(sealed).bind(&c.user.user_id).execute(&c.hub.db).await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::conflict("Two-factor sign-in is already on"));
    }
    let _ = totp(&secret)?;
    let text = totp_rs::Secret::from(secret.to_vec()).to_base32();
    let enc = |s: &str| percent_encoding::utf8_percent_encode(s, percent_encoding::NON_ALPHANUMERIC).to_string();
    let issuer = c.hub.settings.load().general.server_name.replace(':', " ");
    let url = format!("otpauth://totp/{}:{}?secret={text}&issuer={}", enc(&issuer), enc(&c.user.username), enc(&issuer));
    let qr = qrcode::QrCode::new(&url).map_err(ApiError::internal)?;
    let svg = qr.render::<qrcode::render::svg::Color>().min_dimensions(220, 220).build();
    let image = format!("data:image/svg+xml;base64,{}", base64::engine::general_purpose::STANDARD.encode(svg));
    Ok(Json(json!({"secret": text, "url": url, "qr": image})))
}
async fn totp_enable(c: Ctx, Body(b): Body<Code>) -> ApiResult<Json<Value>> {
    if !c.hub.auth.allow_attempt(&format!("reauth:{}", c.user.user_id), 10) {
        return Err(ApiError::new(StatusCode::TOO_MANY_REQUESTS, "too_many_attempts", "Too many attempts. Wait a minute."));
    }
    let sealed: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT totp_secret FROM users WHERE id=? AND totp_enabled=0").bind(&c.user.user_id).fetch_optional(&c.hub.db).await?.flatten();
    let secret = c.hub.key.open(&format!("totp:{}", c.user.user_id), &sealed.ok_or_else(|| ApiError::conflict("Start the setup again"))?)?;
    let step = check_totp(&secret, &b.code).ok_or_else(|| ApiError::bad("That code is not right. Check the clock on your phone and try the next one."))?;
    sqlx::query("UPDATE users SET totp_enabled=1,totp_last_step=? WHERE id=?").bind(step).bind(&c.user.user_id).execute(&c.hub.db).await?;
    Ok(done())
}
async fn totp_disable(c: Ctx, Body(b): Body<Confirm>) -> ApiResult<Json<Value>> {
    check_password(&c, &b.password).await?;
    sqlx::query("UPDATE users SET totp_enabled=0,totp_secret=NULL WHERE id=?").bind(&c.user.user_id).execute(&c.hub.db).await?;
    Ok(done())
}

async fn sessions(c: Ctx) -> ApiResult<Json<Value>> {
    type Row = (String, i64, i64, i64, Option<String>, Option<String>);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id_hash,created_at,last_seen_at,expires_at,ip,user_agent FROM sessions WHERE user_id=? AND expires_at>? ORDER BY last_seen_at DESC",
    )
    .bind(&c.user.user_id)
    .bind(now_ms())
    .fetch_all(&c.hub.db)
    .await?;
    let v: Vec<Value> = rows
        .into_iter()
        .map(|r| json!({"id": &r.0[..16], "created_at": r.1, "last_seen_at": r.2, "expires_at": r.3, "ip": r.4, "user_agent": r.5, "current": r.0 == c.user.id_hash}))
        .collect();
    Ok(Json(json!(v)))
}
async fn end_session(c: Ctx, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let full: Option<String> = sqlx::query_scalar("SELECT id_hash FROM sessions WHERE user_id=? AND substr(id_hash,1,16)=?")
        .bind(&c.user.user_id)
        .bind(&id)
        .fetch_optional(&c.hub.db)
        .await?;
    c.hub.auth.end_session(&full.ok_or_else(|| ApiError::not_found("Session"))?).await?;
    Ok(done())
}

async fn users(c: Ctx) -> ApiResult<Json<Value>> {
    type Row = (String, String, String, bool, bool, i64, Option<i64>);
    let rows: Vec<Row> =
        sqlx::query_as("SELECT id,username,role,disabled,totp_enabled,created_at,last_login_at FROM users ORDER BY username").fetch_all(&c.hub.db).await?;
    let denies: Vec<(String, String, String)> = sqlx::query_as("SELECT user_id,server_id,tool FROM user_tool_denies").fetch_all(&c.hub.db).await?;
    let groups: Vec<(String, String, bool)> = sqlx::query_as("SELECT user_id,group_id,read_only FROM group_users").fetch_all(&c.hub.db).await?;
    let v: Vec<Value> = rows
        .into_iter()
        .map(|r| {
            json!({
                "denies": denies.iter().filter(|d| d.0 == r.0).map(|d| json!({"server_id": d.1, "tool": d.2})).collect::<Vec<_>>(),
                "groups": groups.iter().filter(|g| g.0 == r.0).map(|g| json!({"id": g.1, "read_only": g.2})).collect::<Vec<_>>(),
                "id": r.0, "username": r.1, "role": r.2, "disabled": r.3, "totp_enabled": r.4, "created_at": r.5, "last_login_at": r.6,
            })
        })
        .collect();
    Ok(Json(json!(v)))
}

#[derive(Deserialize, JsonSchema)]
struct NewUser {
    username: String,
    password: String,
    role: Role,
}
async fn create_user(c: Ctx, Body(b): Body<NewUser>) -> ApiResult<Response> {
    check_username(&b.username)?;
    check_password_rules(&b.password)?;
    let id = crypto::new_id();
    sqlx::query("INSERT INTO users(id,username,password_hash,role,created_at) VALUES(?,?,?,?,?)")
        .bind(&id)
        .bind(&b.username)
        .bind(c.hub.auth.hash_password(&b.password).await?)
        .bind(b.role.as_str())
        .bind(now_ms())
        .execute(&c.hub.db)
        .await?;
    Ok(audited(format!("{} ({})", b.username, b.role.as_str()), json!({"id": id})))
}

#[derive(Deserialize, JsonSchema)]
struct EditUser {
    role: Option<Role>,
    disabled: Option<bool>,
    /// Sets a new password and ends the user's sessions.
    password: Option<String>,
    #[serde(default)]
    reset_totp: bool,
}
/// Everything a credential of this user holds open is closed, so changes apply at once.
async fn drop_access(hub: &Hub, user_id: &str) -> ApiResult<()> {
    let ids: Vec<String> =
        sqlx::query_scalar("SELECT 'key:'||id FROM api_keys WHERE user_id=? UNION ALL SELECT 'grant:'||id FROM oauth_grants WHERE user_id=?")
            .bind(user_id)
            .bind(user_id)
            .fetch_all(&hub.db)
            .await?;
    hub.auth.invalidate();
    hub.mcp.close_for(&ids).await;
    Ok(())
}
async fn keep_an_admin(db: &mut sqlx::SqliteConnection) -> ApiResult<()> {
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM users WHERE role='admin' AND disabled=0").fetch_one(db).await?;
    if n == 0 { Err(ApiError::conflict("The hub needs at least one active administrator")) } else { Ok(()) }
}
async fn edit_user(c: Ctx, Path(id): Path<String>, Body(b): Body<EditUser>) -> ApiResult<Response> {
    let name: String =
        sqlx::query_scalar("SELECT username FROM users WHERE id=?").bind(&id).fetch_optional(&c.hub.db).await?.ok_or_else(|| ApiError::not_found("User"))?;
    let hash = match &b.password {
        Some(p) => {
            check_password_rules(p)?;
            Some(c.hub.auth.hash_password(p).await?)
        }
        None => None,
    };
    let mut tx = crate::db::write(&c.hub.db).await?;
    sqlx::query("UPDATE users SET role=coalesce(?,role),disabled=coalesce(?,disabled),password_hash=coalesce(?,password_hash) WHERE id=?")
        .bind(b.role.map(Role::as_str))
        .bind(b.disabled)
        .bind(&hash)
        .bind(&id)
        .execute(&mut *tx)
        .await?;
    if b.reset_totp {
        sqlx::query("UPDATE users SET totp_enabled=0,totp_secret=NULL WHERE id=?").bind(&id).execute(&mut *tx).await?;
    }
    if hash.is_some() || b.disabled == Some(true) {
        sqlx::query("DELETE FROM sessions WHERE user_id=? AND id_hash<>?").bind(&id).bind(&c.user.id_hash).execute(&mut *tx).await?;
    }
    keep_an_admin(&mut tx).await?;
    tx.commit().await?;
    drop_access(&c.hub, &id).await?;
    let mut what = vec![];
    if let Some(r) = b.role {
        what.push(format!("role {}", r.as_str()));
    }
    if let Some(d) = b.disabled {
        what.push(if d { "disabled".into() } else { "enabled".into() });
    }
    if hash.is_some() {
        what.push("new password".into());
    }
    if b.reset_totp {
        what.push("two-factor reset".into());
    }
    Ok(audited(format!("{name}: {}", what.join(", ")), json!({"ok": true})))
}
async fn delete_user(c: Ctx, Path(id): Path<String>) -> ApiResult<Response> {
    if id == c.user.user_id {
        return Err(ApiError::conflict("You cannot delete your own account"));
    }
    let name: String =
        sqlx::query_scalar("SELECT username FROM users WHERE id=?").bind(&id).fetch_optional(&c.hub.db).await?.ok_or_else(|| ApiError::not_found("User"))?;
    drop_access(&c.hub, &id).await?;
    let mut tx = crate::db::write(&c.hub.db).await?;
    sqlx::query("DELETE FROM users WHERE id=?").bind(&id).execute(&mut *tx).await?;
    keep_an_admin(&mut tx).await?;
    tx.commit().await?;
    c.hub.auth.invalidate();
    Ok(audited(name, json!({"ok": true})))
}

#[derive(Deserialize, JsonSchema)]
struct Denies {
    denies: Vec<Deny>,
}
#[derive(Deserialize, JsonSchema)]
struct Deny {
    server_id: String,
    tool: String,
}
async fn set_denies(c: Ctx, Path(id): Path<String>, Body(b): Body<Denies>) -> ApiResult<Response> {
    let mut tx = crate::db::write(&c.hub.db).await?;
    sqlx::query("DELETE FROM user_tool_denies WHERE user_id=?").bind(&id).execute(&mut *tx).await?;
    for d in &b.denies {
        sqlx::query("INSERT OR IGNORE INTO user_tool_denies(user_id,server_id,tool) VALUES(?,?,?)")
            .bind(&id)
            .bind(&d.server_id)
            .bind(&d.tool)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    c.hub.auth.invalidate();
    Ok(audited(format!("{} tools denied", b.denies.len()), json!({"ok": true})))
}

async fn keys(c: Ctx) -> ApiResult<Json<Value>> {
    #[derive(sqlx::FromRow, serde::Serialize)]
    struct Row {
        id: String,
        name: String,
        prefix: String,
        user_id: String,
        username: String,
        read_only: bool,
        #[sqlx(default)]
        groups: Option<sqlx::types::Json<Vec<String>>>,
        rate_limit_per_min: i64,
        expires_at: Option<i64>,
        revoked_at: Option<i64>,
        last_used_at: Option<i64>,
        created_at: i64,
    }
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT k.id,k.name,k.prefix,k.user_id,u.username,k.read_only,k.groups,k.rate_limit_per_min,k.expires_at,k.revoked_at,k.last_used_at,k.created_at
         FROM api_keys k JOIN users u ON u.id=k.user_id WHERE ? OR k.user_id=? ORDER BY k.created_at DESC",
    )
    .bind(c.admin())
    .bind(&c.user.user_id)
    .fetch_all(&c.hub.db)
    .await?;
    Ok(Json(json!(rows)))
}

#[derive(Deserialize, JsonSchema)]
struct NewKey {
    name: String,
    /// Group ids this key works for. Empty or missing means every group its owner can use.
    #[serde(default)]
    groups: Option<Vec<String>>,
    #[serde(default)]
    read_only: bool,
    #[serde(default)]
    rate_limit_per_min: u32,
    expires_in_days: Option<u32>,
    /// Create the key for another user. Administrators only.
    user_id: Option<String>,
}
async fn create_key(c: Ctx, Body(b): Body<NewKey>) -> ApiResult<Response> {
    if b.name.trim().is_empty() || b.name.chars().count() > 80 {
        return Err(ApiError::bad("The name must have 1 to 80 characters"));
    }
    let owner = b.user_id.clone().unwrap_or_else(|| c.user.user_id.clone());
    if owner != c.user.user_id && !c.admin() {
        return Err(ApiError::forbidden("Only administrators create keys for other users"));
    }
    let known: i64 = sqlx::query_scalar("SELECT count(*) FROM users WHERE id=?").bind(&owner).fetch_one(&c.hub.db).await?;
    if known == 0 {
        return Err(ApiError::not_found("User"));
    }
    let groups = b.groups.filter(|g| !g.is_empty());
    for g in groups.iter().flatten() {
        let n: i64 = sqlx::query_scalar("SELECT count(*) FROM groups WHERE id=?").bind(g).fetch_one(&c.hub.db).await?;
        if n == 0 {
            return Err(ApiError::not_found("Group"));
        }
    }
    let token = format!("hkm_{}", crypto::random_token());
    let id = crypto::new_id();
    sqlx::query("INSERT INTO api_keys(id,name,prefix,hash,user_id,read_only,groups,rate_limit_per_min,expires_at,created_at) VALUES(?,?,?,?,?,?,?,?,?,?)")
        .bind(&id)
        .bind(b.name.trim())
        .bind(&token[..10])
        .bind(crypto::sha256_hex(&token))
        .bind(&owner)
        .bind(b.read_only)
        .bind(groups.map(|g| serde_json::to_string(&g)).transpose()?)
        .bind(b.rate_limit_per_min)
        .bind(b.expires_in_days.filter(|d| *d > 0).map(|d| now_ms() + i64::from(d.min(36_500)) * 86_400_000))
        .bind(now_ms())
        .execute(&c.hub.db)
        .await?;
    Ok(audited(b.name, json!({"id": id, "token": token})))
}
async fn revoke_key(c: Ctx, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let r = sqlx::query("UPDATE api_keys SET revoked_at=? WHERE id=? AND (? OR user_id=?) AND revoked_at IS NULL")
        .bind(now_ms())
        .bind(&id)
        .bind(c.admin())
        .bind(&c.user.user_id)
        .execute(&c.hub.db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::not_found("Active key"));
    }
    c.hub.auth.invalidate();
    c.hub.mcp.close_for(&[format!("key:{id}")]).await;
    let _ = c.hub.events.send(Event::Sessions);
    Ok(done())
}

async fn grants(c: Ctx) -> ApiResult<Json<Value>> {
    type Row = (String, String, String, String, bool, i64, Option<i64>, i64);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT o.id,o.client_name,u.username,g.slug,o.read_only,o.created_at,o.last_used_at,o.refresh_expires_at
         FROM oauth_grants o JOIN users u ON u.id=o.user_id JOIN groups g ON g.id=o.group_id
         WHERE o.revoked_at IS NULL AND o.refresh_expires_at>? AND (? OR o.user_id=?) ORDER BY o.created_at DESC",
    )
    .bind(now_ms())
    .bind(c.admin())
    .bind(&c.user.user_id)
    .fetch_all(&c.hub.db)
    .await?;
    let mut v = Vec::with_capacity(rows.len());
    for r in rows {
        // None when its user may not use the endpoint any more.
        let access = c.hub.auth.grant_principal(&r.0).await?.and_then(|p| c.hub.gateway.access(p, &r.3).ok());
        let tools = access.map(|a| c.hub.gateway.count_tools(&a).0);
        v.push(json!({"id": r.0, "client": r.1, "mine": r.2 == c.user.username, "username": r.2, "group": r.3, "read_only": r.4, "tools": tools,
            "created_at": r.5, "last_used_at": r.6, "expires_at": r.7}));
    }
    Ok(Json(json!(v)))
}
#[derive(Deserialize, JsonSchema)]
struct EditGrant {
    /// Only tools that an administrator confirmed as read-only.
    read_only: bool,
}
/// Only for the person who approved the app: nobody widens what someone else allowed.
async fn edit_grant(c: Ctx, Path(id): Path<String>, Body(b): Body<EditGrant>) -> ApiResult<Response> {
    let name: Option<String> = sqlx::query_scalar("UPDATE oauth_grants SET read_only=? WHERE id=? AND user_id=? AND revoked_at IS NULL RETURNING client_name")
        .bind(b.read_only)
        .bind(&id)
        .bind(&c.user.user_id)
        .fetch_optional(&c.hub.db)
        .await?;
    let name = name.ok_or_else(|| ApiError::not_found("Connected app"))?;
    c.hub.auth.invalidate();
    c.hub.gateway.notify_clients();
    Ok(audited(format!("{name}: {}", if b.read_only { "read-only" } else { "all tools" }), json!({"ok": true})))
}
async fn revoke_grant(c: Ctx, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let r = sqlx::query("UPDATE oauth_grants SET revoked_at=? WHERE id=? AND (? OR user_id=?) AND revoked_at IS NULL")
        .bind(now_ms())
        .bind(&id)
        .bind(c.admin())
        .bind(&c.user.user_id)
        .execute(&c.hub.db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::not_found("Connected app"));
    }
    c.hub.auth.invalidate();
    c.hub.mcp.close_for(&[format!("grant:{id}")]).await;
    Ok(done())
}

async fn pending(c: Ctx, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let p = c
        .hub
        .auth
        .pending_oauth
        .get(&id)
        .ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "expired", "This request has expired. Start again in the app."))?;
    let view = c.hub.gateway.access(c.hub.auth.session_principal(&c.user).await?, &p.group);
    let mut v = serde_json::to_value(&p)?;
    match view {
        Ok(a) => {
            v["group_name"] = json!(a.view.group.name);
            v["read_only"] = json!(a.read_only);
            (v["tools"], v["read_only_tools"]) = {
                let (all, safe) = c.hub.gateway.count_tools(&a);
                (json!(all), json!(safe))
            };
        }
        Err(e) => v["denied"] = json!(e),
    }
    Ok(Json(v))
}
#[derive(Deserialize, JsonSchema)]
struct Decide {
    id: String,
    approve: bool,
    #[serde(default)]
    read_only: bool,
}
async fn decide(c: Ctx, Body(b): Body<Decide>) -> ApiResult<Response> {
    let p = c.hub.auth.pending_oauth.get(&b.id).ok_or_else(|| ApiError::not_found("Request"))?;
    if b.approve {
        c.hub.gateway.access(c.hub.auth.session_principal(&c.user).await?, &p.group).map_err(ApiError::forbidden)?;
    }
    let to = oauth::decide(&c.hub, &b.id, &c.user.user_id, b.approve, b.read_only).await.ok_or_else(|| ApiError::not_found("Request"))?;
    Ok(audited(format!("{} {}", if b.approve { "approved" } else { "refused" }, p.client_name), json!({"redirect": to})))
}
