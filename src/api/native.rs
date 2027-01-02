//! The services with devices in the dashboard: SSH, Windows, VMware ESXi, Synology NAS and the work between them.
use super::*;
use crate::{
    auth::Role,
    crypto,
    native::{
        Caller, ClientRule, Fail, From, Manager, Mode, Native, Note, Reach, Rule, conn,
        conn::Host,
        esxi, files, infra,
        ops::{self, Category, OPS, On},
        policy, posix, remote, synology,
        target::{AuthKind, Secret, Target, TargetConfig},
        transfer::Source,
        windows,
    },
    settings::now_ms,
};
use axum::extract::{Path, Query};
use futures::{StreamExt, TryStreamExt};
use rmcp::model::JsonObject;
use serde::Deserialize;
use std::{collections::BTreeSet, sync::atomic::Ordering, time::Duration};
use tokio_util::sync::CancellationToken;

pub fn routes(a: &mut Api) {
    a.tag = "native";
    a.get("/native/catalog", VIEWER, "Operations of the SSH Manager and the Windows Manager", catalog);
    a.get("/native/overview", VIEWER, "Counts, connections and recent activity of a manager", overview);
    a.get("/native/targets", VIEWER, "Configured servers or computers", list);
    a.get("/native/targets/{id}", VIEWER, "One server or computer", show);
    a.post::<SaveTarget, _, _>("/native/targets", ADMIN, "native.target.add", "Add a server or computer", create);
    a.write::<SaveTarget, _, _>(Method::PUT, "/native/targets/{id}", ADMIN, "native.target.change", "Change a server or computer", update);
    a.delete("/native/targets/{id}", ADMIN, "native.target.delete", "Delete a server or computer", remove);
    a.post::<(), _, _>("/native/targets/{id}/duplicate", ADMIN, "native.target.duplicate", "Copy a server without its secrets", duplicate);
    a.post::<Import, _, _>("/native/import", ADMIN, "native.target.import", "Use an SSH server as a Windows computer, with the same credential", import);
    a.post::<Switch, _, _>("/native/targets/{id}/enabled", ADMIN, "native.target.switch", "Turn a server on or off", set_enabled);
    a.post::<Permissions, _, _>("/native/targets/{id}/permissions", ADMIN, "native.target.permissions", "Change what clients may do on a server", permissions);
    a.post::<FullControl, _, _>(
        "/native/targets/{id}/full-control",
        ADMIN,
        "native.target.full_control",
        "Let AI apps do everything on a server without approval, or stop that",
        full_control,
    );
    a.post::<TestTarget, _, _>("/native/test", ADMIN, "native.target.test", "Try connection settings without saving them", test);
    a.post::<HostKey, _, _>("/native/targets/{id}/host-key", ADMIN, "native.host_key", "Trust or dismiss the host key a server offered", host_key);
    a.post::<Code, _, _>("/native/targets/{id}/code", ADMIN, "native.target.code", "Sign in to a NAS once with a code of its 2-factor authentication", code);
    a.get("/native/tasks", OPERATOR, "Installations, transfers and backups, running and earlier", tasks);
    a.get("/native/tasks/{id}", OPERATOR, "One piece of background work with its steps and report", task);
    a.post::<(), _, _>("/native/tasks/{id}/cancel", OPERATOR, "native.task.cancel", "Cancel background work", cancel_task);
    a.get("/native/images", OPERATOR, "Images of operating systems in the hub", images);
    a.post::<(), _, _>("/native/images", ADMIN, "native.image.add", "Add an installation image as the raw request body", add_image);
    a.post::<(), _, _>("/native/images/{id}/download", ADMIN, "native.image.download", "Download the newest official image of a system", fetch_image);
    a.delete("/native/images/{id}", ADMIN, "native.image.delete", "Delete an image", delete_image);
    a.get("/native/profiles", ADMIN, "Deployment profiles", profiles);
    a.post::<SaveProfile, _, _>("/native/profiles", ADMIN, "native.profile.add", "Add a deployment profile", add_profile);
    a.write::<SaveProfile, _, _>(Method::PUT, "/native/profiles/{id}", ADMIN, "native.profile.change", "Change a deployment profile", change_profile);
    a.delete("/native/profiles/{id}", ADMIN, "native.profile.delete", "Delete a deployment profile", delete_profile);
    a.get("/native/status", VIEWER, "CPU, memory and disk use of the connected servers", status);
    a.get("/native/connections", OPERATOR, "Open connections and background jobs", connections);
    a.post::<Run, _, _>("/native/run", VIEWER, "", "Run an operation. The history of the manager records it", run);
    a.get("/native/targets/{id}/download", OPERATOR, "Download a file", download);
    a.post::<(), _, _>("/native/targets/{id}/upload", OPERATOR, "", "Upload a file as the raw request body", upload);
    a.get("/native/credentials", ADMIN, "Stored credentials, without their secrets", credentials);
    a.post::<NewCredential, _, _>("/native/credentials", ADMIN, "native.credential.add", "Store a credential", add_credential);
    a.write::<ChangeCredential, _, _>(
        Method::PUT,
        "/native/credentials/{id}",
        ADMIN,
        "native.credential.change",
        "Rename or replace a credential",
        change_credential,
    );
    a.delete("/native/credentials/{id}", ADMIN, "native.credential.delete", "Delete a credential", delete_credential);
    a.get("/native/groups", VIEWER, "Server groups", groups);
    a.post::<SaveGroup, _, _>("/native/groups", ADMIN, "native.group.add", "Add a server group", add_group);
    a.write::<SaveGroup, _, _>(Method::PUT, "/native/groups/{id}", ADMIN, "native.group.change", "Change a server group", change_group);
    a.delete("/native/groups/{id}", ADMIN, "native.group.delete", "Delete a server group", delete_group);
    a.get("/native/clients", ADMIN, "What each API key and app may do with the managers", clients);
    a.write::<SaveClient, _, _>(Method::PUT, "/native/clients", ADMIN, "native.client.change", "Limit an API key or app", save_client);
    a.get("/native/presets", VIEWER, "Prepared commands", presets);
    a.post::<SavePreset, _, _>("/native/presets", ADMIN, "native.preset.add", "Add a prepared command", add_preset);
    a.write::<SavePreset, _, _>(Method::PUT, "/native/presets/{id}", ADMIN, "native.preset.change", "Change a prepared command", change_preset);
    a.delete("/native/presets/{id}", ADMIN, "native.preset.delete", "Delete a prepared command", delete_preset);
    a.get("/native/approvals", OPERATOR, "Requests that wait for approval, and earlier ones", approvals);
    a.get("/native/approvals/{id}", OPERATOR, "One request with its exact parameters", approval);
    a.post::<Decision, _, _>("/native/approvals/{id}/decide", ADMIN, "native.approval", "Approve a request once, or reject it", decide);
    a.get("/native/activity", OPERATOR, "What was done with the managers", activity);
}

type Reply = ApiResult<Response>;

pub(super) fn said(e: crate::error::anyhow_lite::Error) -> ApiError {
    ApiError::bad(e.to_string())
}
fn native(c: &Ctx) -> &Arc<Native> {
    &c.hub.gateway.shared.native
}
fn caller(c: &Ctx, confirmed: bool) -> Caller {
    Caller {
        from: match c.user.role {
            Role::Admin => From::Admin,
            Role::Operator => From::Operator,
            Role::Viewer => From::Viewer,
        },
        user_id: c.user.user_id.clone(),
        user: c.user.username.clone(),
        client_id: format!("user:{}", c.user.user_id),
        client: "Dashboard".into(),
        confirmed: confirmed && c.admin(),
    }
}

#[derive(Deserialize)]
struct Which {
    manager: Option<Manager>,
}

fn of_computers(compact: bool) -> Vec<String> {
    use crate::{computer::tools, native::Mode};
    tools::all().iter().map(|t| t.name.to_string()).filter(|n| tools::shown(n, Mode::Compact, &Default::default()) == compact).collect()
}
async fn catalog(c: Ctx) -> Json<Value> {
    let ops: Vec<Value> = OPS
        .iter()
        .map(|o| {
            json!({"name": o.name, "manager": o.manager, "category": o.category, "level": o.level, "read": o.read, "approval": o.approval, "risk": o.risk,
                "help": o.help, "target": o.target_param().map(|p| p.name), "many": o.on == On::Many,
                "params": o.params.iter().map(|p| p.name).collect::<Vec<_>>(),
                "grouped": o.compact.iter().map(|g| json!({"tool": g.0, "action": g.1})).collect::<Vec<_>>()})
        })
        .collect();
    let n = native(&c);
    let s = c.hub.settings.load();
    Json(json!({
        "ops": ops, "categories": Category::ALL, "local": cfg!(windows), "hub_os": std::env::consts::OS,
        "refresh_secs": s.native.refresh_secs, "max_transfer_mb": s.native.max_transfer_mb,
        "enabled": Manager::ALL.iter().map(|m| (m.as_str().to_string(), json!(n.on(*m)))).collect::<Map<_, _>>(),
        "grouped": Manager::ALL.iter().map(|m| (m.as_str().to_string(), json!(ops::compact(*m, |_| true).iter().map(|t| t.name.to_string()).collect::<Vec<_>>())))
            .chain([("computer".to_string(), json!(of_computers(true)))]).collect::<Map<_, _>>(),
        "single": Manager::ALL.iter().map(|m| (m.as_str().to_string(), json!(OPS.iter().filter(|o| o.manager == *m).map(|o| o.name).collect::<Vec<_>>())))
            .chain([("computer".to_string(), json!(of_computers(false)))]).collect::<Map<_, _>>(),
    }))
}

// ---- servers and computers ----

#[derive(sqlx::FromRow)]
struct More {
    id: String,
    last_connected_at: Option<i64>,
    created_at: i64,
    facts: Option<String>,
    credential: Option<String>,
    credential_shared: Option<bool>,
    group_name: Option<String>,
    group_rule: Option<String>,
    fingerprint: Option<String>,
    trusted_by: Option<String>,
    trusted_at: Option<i64>,
    seen_fingerprint: Option<String>,
    seen_at: Option<i64>,
}
const MORE: &str = "SELECT t.id,t.last_connected_at,t.created_at,t.facts,c.name AS credential,c.shared AS credential_shared,g.name AS group_name,g.rule AS group_rule,k.fingerprint,k.trusted_by,k.trusted_at,k.seen_fingerprint,k.seen_at
 FROM native_targets t LEFT JOIN native_credentials c ON c.id=t.credential_id LEFT JOIN native_groups g ON g.id=t.group_id LEFT JOIN native_host_keys k ON k.target_id=t.id";

fn limits(m: Manager, facts: &Value) -> Vec<String> {
    match m {
        _ if facts.is_null() => vec![],
        Manager::Ssh => posix::limits(facts).into_iter().map(String::from).collect(),
        Manager::Windows => windows::limits(facts).into_iter().map(String::from).collect(),
        Manager::Esxi => esxi::limits(facts),
        _ => synology::limits(facts),
    }
}
fn view(c: &Ctx, t: &Target, m: &More) -> Value {
    let n = native(c);
    let host = n.host(&t.id);
    let facts: Value = match &host {
        Some(h) => json!(**h.facts.load()),
        None => m.facts.as_deref().and_then(|f| serde_json::from_str(f).ok()).unwrap_or_default(),
    };
    let group: Rule = m.group_rule.as_deref().and_then(|r| serde_json::from_str(r).ok()).unwrap_or_default();
    let mut v = json!({
        "id": t.id, "manager": t.manager, "name": t.name, "description": t.description, "local": t.local, "host": t.host, "port": t.port, "username": t.username,
        "auth": t.auth, "group_id": t.group_id, "group": m.group_name, "tags": t.tags, "config": t.config, "rule": t.rule, "enabled": t.enabled, "mcp_enabled": t.mcp,
        "profile": t.rule.profile.or(group.profile).unwrap_or(crate::native::Profile::Monitoring), "facts": facts, "created_at": m.created_at, "updated_at": t.updated_at,
        "last_connected_at": m.last_connected_at, "fingerprint": m.fingerprint,
        "limits": limits(t.manager, &facts),
        "connection": host.as_ref().map(|h| n.connection(h)),
        "sample": host.as_ref().and_then(|h| h.sample.lock().unwrap().clone()).map(|(at, v)| json!({"at": at, "values": v})),
    });
    if c.admin() {
        v["credential_id"] = json!(t.credential_id);
        v["credential"] = json!(m.credential);
        v["credential_shared"] = json!(m.credential_shared);
        v["trusted_by"] = json!(m.trusted_by);
        v["trusted_at"] = json!(m.trusted_at);
        v["seen_fingerprint"] = json!(m.seen_fingerprint.as_ref().filter(|s| Some(*s) != m.fingerprint.as_ref()));
        v["seen_at"] = json!(m.seen_at);
    }
    v
}
async fn list(c: Ctx, Query(q): Query<Which>) -> ApiResult<Json<Value>> {
    let more: Vec<More> = sqlx::query_as(MORE).fetch_all(&c.hub.db).await?;
    let all = native(&c).load_targets().await?;
    let all = all.iter().filter(|(t, _)| q.manager.is_none_or(|m| m == t.manager));
    Ok(Json(json!(all.filter_map(|(t, _)| Some(view(&c, t, more.iter().find(|m| m.id == t.id)?))).collect::<Vec<_>>())))
}
pub(super) async fn find(c: &Ctx, id: &str) -> ApiResult<Target> {
    let all = native(c).load_targets().await?;
    all.into_iter().map(|x| x.0).find(|t| t.id == id).ok_or_else(|| ApiError::not_found("Server"))
}
pub(super) async fn shown(c: &Ctx, id: &str) -> ApiResult<Value> {
    let t = find(c, id).await?;
    let more: Vec<More> = sqlx::query_as(MORE).fetch_all(&c.hub.db).await?;
    let m = more.iter().find(|m| m.id == id).ok_or_else(|| ApiError::not_found("Server"))?;
    Ok(view(c, &t, m))
}
async fn show(c: Ctx, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    Ok(Json(shown(&c, &id).await?))
}

/// A secret on its way in. It is never sent back.
#[derive(Deserialize, JsonSchema, Default)]
struct NewSecret {
    #[serde(default)]
    password: Option<String>,
    /// A private key in OpenSSH or PEM format.
    #[serde(default)]
    key: Option<String>,
    #[serde(default)]
    passphrase: Option<String>,
}
impl NewSecret {
    fn secret(self) -> Secret {
        let some = |v: Option<String>| v.filter(|s| !s.is_empty());
        Secret { password: some(self.password), key: some(self.key), passphrase: some(self.passphrase), device: None }
    }
}

#[derive(Deserialize, JsonSchema)]
struct SaveTarget {
    manager: Manager,
    name: String,
    #[serde(default)]
    description: String,
    /// The computer that runs the hub, without SSH. Only on Windows.
    #[serde(default)]
    local: bool,
    #[serde(default)]
    host: String,
    /// Missing means the usual one of the service.
    #[serde(default)]
    port: Option<u16>,
    #[serde(default)]
    username: String,
    #[serde(default)]
    auth: AuthKind,
    /// A stored credential. Leave out both this and `secret` to keep the current one.
    #[serde(default)]
    credential_id: Option<String>,
    #[serde(default)]
    secret: Option<NewSecret>,
    /// Offer the new credential for other servers too.
    #[serde(default)]
    share: bool,
    #[serde(default)]
    group_id: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    config: TargetConfig,
    #[serde(default)]
    rule: Rule,
    #[serde(default = "yes")]
    enabled: bool,
    /// Whether AI apps may know about it and use it. Missing keeps what is set; a new one starts without.
    #[serde(default)]
    mcp_enabled: Option<bool>,
    /// The host key, or the SHA-256 fingerprint of the certificate, that the administrator has just confirmed.
    #[serde(default)]
    host_key: Option<String>,
}
fn usual_port(m: Manager) -> u16 {
    match m {
        Manager::Esxi => 443,
        Manager::Synology => 5001,
        _ => 22,
    }
}
fn connection(t: &Target) -> &'static str {
    match t.manager {
        _ if t.local => "local",
        m if m.api() => "https",
        _ => "ssh",
    }
}
fn yes() -> bool {
    true
}

impl SaveTarget {
    fn target(&self, id: &str) -> Target {
        let mut tags: Vec<String> = vec![];
        for t in &self.tags {
            if !tags.iter().any(|x| x.eq_ignore_ascii_case(t.trim())) {
                tags.push(t.trim().to_string());
            }
        }
        Target {
            id: id.into(),
            name: self.name.trim().into(),
            description: self.description.trim().into(),
            local: self.local,
            host: if self.local { String::new() } else { self.host.trim().into() },
            port: self.port.filter(|_| !self.local).unwrap_or(usual_port(self.manager)),
            username: if self.local { String::new() } else { self.username.trim().into() },
            auth: self.auth,
            group_id: self.group_id.clone().filter(|g| !g.is_empty()),
            tags,
            config: self.config.clone(),
            rule: self.rule.clone(),
            enabled: self.enabled,
            mcp: self.mcp_enabled.unwrap_or(false),
            host_key: self.host_key.clone().filter(|k| !k.is_empty()),
            ..Target::blank(self.manager)
        }
    }
}

/// Checks what only makes sense together, and that a stored credential is of the right kind.
async fn check(c: &Ctx, t: &Target, has_secret: bool) -> ApiResult<()> {
    t.validate().map_err(said)?;
    if t.manager == Manager::Infrastructure {
        return Err(ApiError::bad("This service has no devices of its own"));
    }
    if t.manager.api() && t.auth != AuthKind::Password {
        return Err(ApiError::bad("This service signs in with a username and a password"));
    }
    if t.config.elevation == crate::native::Elevation::SudoPassword && t.auth != AuthKind::Password {
        return Err(ApiError::bad("sudo with the account's password needs a server that signs in with that password. Choose sudo without a password instead."));
    }
    if let Some(g) = &t.group_id {
        let m: Option<String> = sqlx::query_scalar("SELECT manager FROM native_groups WHERE id=?").bind(g).fetch_optional(&c.hub.db).await?;
        if m.as_deref() != Some(t.manager.as_str()) {
            return Err(ApiError::bad("This group no longer exists"));
        }
    }
    if t.local || t.auth == AuthKind::Agent || has_secret {
        return Ok(());
    }
    let kind: Option<String> = match &t.credential_id {
        Some(id) => sqlx::query_scalar("SELECT kind FROM native_credentials WHERE id=?").bind(id).fetch_optional(&c.hub.db).await?,
        None => None,
    };
    match kind {
        Some(k) if k == t.auth.as_str() => Ok(()),
        None if !t.enabled => Ok(()),
        _ if t.auth == AuthKind::Key => Err(ApiError::bad("Paste a private key, or choose a stored one")),
        _ => Err(ApiError::bad("Enter the password, or choose a stored one")),
    }
}

async fn insert_credential(c: &Ctx, db: impl sqlx::SqliteExecutor<'_>, name: &str, s: &Secret, shared: bool) -> ApiResult<String> {
    let fingerprint = s.check()?;
    let id = crypto::new_id();
    sqlx::query("INSERT INTO native_credentials(id,name,kind,secret,fingerprint,shared,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?)")
        .bind(&id)
        .bind(name)
        .bind(s.kind())
        .bind(s.seal(&c.hub.key, &id)?)
        .bind(fingerprint)
        .bind(shared)
        .bind(now_ms())
        .bind(now_ms())
        .execute(db)
        .await?;
    Ok(id)
}
/// Removes credentials that belonged to one server only.
async fn sweep(db: impl sqlx::SqliteExecutor<'_>) -> ApiResult<()> {
    sqlx::query("DELETE FROM native_credentials WHERE shared=0 AND id NOT IN (SELECT credential_id FROM native_targets WHERE credential_id IS NOT NULL)")
        .execute(db)
        .await?;
    Ok(())
}

async fn write(c: &Ctx, t: &mut Target, b: SaveTarget, new: bool) -> ApiResult<()> {
    let mut secret = b.secret.map(NewSecret::secret).filter(|s| s.password.is_some() || s.key.is_some());
    if let Some(s) = &mut secret {
        s.check()?;
        // The same password again: the NAS still knows the hub.
        if t.manager == Manager::Synology
            && !new
            && let Ok(old) = native(c).secret(&find(c, &t.id).await?).await
            && old.password == s.password
        {
            s.device = old.device;
        }
        if s.kind() != t.auth.as_str() {
            return Err(ApiError::bad("The credential does not match the sign-in method"));
        }
    }
    if t.local || t.auth == AuthKind::Agent {
        t.credential_id = None;
    }
    // A certificate is known by its fingerprint alone.
    let key = match t.host_key.as_deref() {
        Some(k) if t.manager.api() => {
            let f = remote::parse_fingerprint(k)?;
            Some((f.clone(), f))
        }
        Some(k) => Some((k.to_string(), conn::fingerprint(&conn::parse_host_key(k)?))),
        None => None,
    };
    check(c, t, secret.is_some()).await?;
    let now = now_ms();
    t.updated_at = now;
    // The secret and what uses it are stored together, so that nobody else's change finds it unused and removes it.
    let mut tx = crate::db::write(&c.hub.db).await?;
    let taken: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM native_targets WHERE manager=? AND name=? AND id<>?)")
        .bind(t.manager.as_str())
        .bind(&t.name)
        .bind(&t.id)
        .fetch_one(&mut *tx)
        .await?;
    if taken {
        return Err(ApiError::conflict("That name is already in use"));
    }
    if let Some(s) = secret.filter(|_| !t.local) {
        t.credential_id = Some(insert_credential(c, &mut *tx, &t.name, &s, b.share).await?);
    }
    if new {
        sqlx::query("INSERT INTO native_targets(id,manager,name,created_at,updated_at) VALUES(?,?,?,?,?)")
            .bind(&t.id)
            .bind(t.manager.as_str())
            .bind(&t.name)
            .bind(now)
            .bind(now)
            .execute(&mut *tx)
            .await?;
    }
    sqlx::query("UPDATE native_targets SET name=?,description=?,connection=?,host=?,port=?,username=?,auth=?,credential_id=?,group_id=?,tags=?,config=?,rule=?,enabled=?,mcp_enabled=?,updated_at=? WHERE id=?")
        .bind(&t.name)
        .bind(&t.description)
        .bind(connection(t))
        .bind(&t.host)
        .bind(t.port)
        .bind(&t.username)
        .bind(t.auth.as_str())
        .bind(&t.credential_id)
        .bind(&t.group_id)
        .bind(serde_json::to_string(&t.tags)?)
        .bind(serde_json::to_string(&t.config)?)
        .bind(serde_json::to_string(&t.rule)?)
        .bind(t.enabled)
        .bind(t.mcp)
        .bind(now)
        .bind(&t.id)
        .execute(&mut *tx)
        .await?;
    if let Some((k, f)) = key {
        trust(&mut tx, &t.id, &k, &f, &c.user.username).await?;
    }
    sweep(&mut *tx).await?;
    tx.commit().await?;
    c.hub.gateway.reload().await?;
    Ok(())
}
async fn trust(tx: &mut sqlx::SqliteConnection, id: &str, key: &str, fingerprint: &str, by: &str) -> ApiResult<()> {
    sqlx::query(
        "INSERT INTO native_host_keys(target_id,host_key,fingerprint,trusted_by,trusted_at) VALUES(?,?,?,?,?)
         ON CONFLICT(target_id) DO UPDATE SET host_key=excluded.host_key,fingerprint=excluded.fingerprint,trusted_by=excluded.trusted_by,trusted_at=excluded.trusted_at,seen_key=NULL,seen_fingerprint=NULL,seen_at=NULL",
    )
    .bind(id)
    .bind(key)
    .bind(fingerprint)
    .bind(by)
    .bind(now_ms())
    .execute(tx)
    .await?;
    Ok(())
}

async fn create(c: Ctx, Body(b): Body<SaveTarget>) -> Reply {
    let mut t = b.target(&crypto::new_id());
    t.credential_id = b.credential_id.clone();
    t.config.full_control = false;
    t.config.screens = false;
    write(&c, &mut t, b, true).await?;
    Ok(audited(format!("{}: {}{}", t.manager.as_str(), t.name, if t.mcp { ", AI access on" } else { "" }), shown(&c, &t.id).await?))
}
async fn update(c: Ctx, Path(id): Path<String>, Body(b): Body<SaveTarget>) -> Reply {
    let old = find(&c, &id).await?;
    if old.manager != b.manager {
        return Err(ApiError::bad("A server cannot move to the other manager"));
    }
    let mut t = b.target(&id);
    t.mcp = b.mcp_enabled.unwrap_or(old.mcp);
    if old.mcp && !t.mcp {
        native(&c).gate.close(&id);
    }
    let access = if old.mcp == t.mcp {
        ""
    } else if t.mcp {
        ", AI access on"
    } else {
        ", AI access off"
    };
    t.credential_id = b.credential_id.clone().or(old.credential_id.filter(|_| old.auth == b.auth));
    // Has its own request with its own warning. Another machine or account is not the one that was given away.
    let same = (old.local, &old.host, old.port, &old.username) == (t.local, &t.host, t.port, &t.username);
    t.config.full_control = old.config.full_control && same;
    t.config.screens = old.config.screens && same;
    write(&c, &mut t, b, false).await?;
    if !access.is_empty() {
        c.hub.gateway.notify_clients();
    }
    Ok(audited(format!("{}{access}", t.name), shown(&c, &id).await?))
}
async fn remove(c: Ctx, Path(id): Path<String>) -> Reply {
    let t = find(&c, &id).await?;
    native(&c).gate.close(&id);
    native(&c).jobs.cancel_target(&id);
    native(&c).tasks.cancel_target(&id);
    sqlx::query("DELETE FROM native_targets WHERE id=?").bind(&id).execute(&c.hub.db).await?;
    sweep(&c.hub.db).await?;
    c.hub.gateway.reload().await?;
    Ok(audited(t.name, json!({"ok": true})))
}

async fn free_name(c: &Ctx, m: Manager, name: &str) -> ApiResult<String> {
    let used: Vec<String> = sqlx::query_scalar("SELECT name FROM native_targets WHERE manager=?").bind(m.as_str()).fetch_all(&c.hub.db).await?;
    let base: String = name.chars().take(70).collect();
    Ok((1..)
        .map(|i| if i == 1 { base.clone() } else { format!("{} {i}", base.trim_end()) })
        .find(|n| !used.iter().any(|u| u.eq_ignore_ascii_case(n)))
        .unwrap_or(base))
}
async fn store_copy(c: &Ctx, t: &Target) -> ApiResult<()> {
    sqlx::query("INSERT INTO native_targets(id,manager,name,description,connection,host,port,username,auth,credential_id,group_id,tags,config,rule,enabled,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)")
        .bind(&t.id)
        .bind(t.manager.as_str())
        .bind(&t.name)
        .bind(&t.description)
        .bind(connection(t))
        .bind(&t.host)
        .bind(t.port)
        .bind(&t.username)
        .bind(t.auth.as_str())
        .bind(&t.credential_id)
        .bind(&t.group_id)
        .bind(serde_json::to_string(&t.tags)?)
        .bind(serde_json::to_string(&t.config)?)
        .bind(serde_json::to_string(&t.rule)?)
        .bind(t.enabled)
        .bind(now_ms())
        .bind(now_ms())
        .execute(&c.hub.db)
        .await?;
    Ok(())
}
async fn duplicate(c: Ctx, Path(id): Path<String>) -> Reply {
    let old = find(&c, &id).await?;
    // Off until someone enters a credential. A local or agent sign-in has none to enter, but the copy still needs a look.
    let config = TargetConfig { full_control: false, screens: false, ..old.config.clone() };
    let t = Target {
        id: crypto::new_id(),
        name: free_name(&c, old.manager, &old.name).await?,
        credential_id: None,
        enabled: false,
        mcp: false,
        host_key: None,
        config,
        ..old
    };
    store_copy(&c, &t).await?;
    c.hub.gateway.reload().await?;
    Ok(audited(t.name.clone(), shown(&c, &t.id).await?))
}

#[derive(Deserialize, JsonSchema)]
struct Import {
    /// A server of the SSH Manager.
    from: String,
}
async fn import(c: Ctx, Body(b): Body<Import>) -> Reply {
    let s = find(&c, &b.from).await?;
    if s.manager != Manager::Ssh {
        return Err(ApiError::bad("Choose a server of the SSH Manager"));
    }
    let config = TargetConfig {
        connect_timeout_secs: s.config.connect_timeout_secs,
        command_timeout_secs: s.config.command_timeout_secs,
        keepalive_secs: s.config.keepalive_secs,
        idle_minutes: s.config.idle_minutes,
        max_parallel: s.config.max_parallel,
        reconnect: s.config.reconnect,
        monitor: s.config.monitor,
        ..Default::default()
    };
    // Permissions and folders are named differently there, so the computer starts with the safe ones.
    let t = Target {
        id: crypto::new_id(),
        manager: Manager::Windows,
        name: free_name(&c, Manager::Windows, &s.name).await?,
        group_id: None,
        rule: Rule::default(),
        config,
        mcp: false,
        ..s.clone()
    };
    store_copy(&c, &t).await?;
    if let Some(k) = &t.credential_id {
        sqlx::query("UPDATE native_credentials SET shared=1 WHERE id=?").bind(k).execute(&c.hub.db).await?;
    }
    sqlx::query("INSERT INTO native_host_keys(target_id,host_key,fingerprint,trusted_by,trusted_at) SELECT ?,host_key,fingerprint,trusted_by,trusted_at FROM native_host_keys WHERE target_id=? AND host_key IS NOT NULL")
        .bind(&t.id)
        .bind(&s.id)
        .execute(&c.hub.db)
        .await?;
    c.hub.gateway.reload().await?;
    Ok(audited(t.name.clone(), shown(&c, &t.id).await?))
}

#[derive(Deserialize, JsonSchema)]
struct Switch {
    enabled: bool,
}
async fn set_enabled(c: Ctx, Path(id): Path<String>, Body(b): Body<Switch>) -> Reply {
    let mut t = find(&c, &id).await?;
    t.enabled = b.enabled;
    check(&c, &t, false).await?;
    sqlx::query("UPDATE native_targets SET enabled=?,updated_at=? WHERE id=?").bind(b.enabled).bind(now_ms()).bind(&id).execute(&c.hub.db).await?;
    if !b.enabled {
        native(&c).jobs.cancel_target(&id);
        native(&c).tasks.cancel_target(&id);
    }
    c.hub.gateway.reload().await?;
    Ok(audited(format!("{}: {}", t.name, if b.enabled { "on" } else { "off" }), json!({"ok": true})))
}

#[derive(Deserialize, JsonSchema)]
struct Permissions {
    rule: Rule,
    #[serde(default)]
    allowed_paths: Option<Vec<String>>,
}
async fn permissions(c: Ctx, Path(id): Path<String>, Body(b): Body<Permissions>) -> Reply {
    let mut t = find(&c, &id).await?;
    t.rule = b.rule;
    if let Some(p) = b.allowed_paths {
        t.config.allowed_paths = p;
    }
    t.validate().map_err(said)?;
    sqlx::query("UPDATE native_targets SET rule=?,config=?,updated_at=? WHERE id=?")
        .bind(serde_json::to_string(&t.rule)?)
        .bind(serde_json::to_string(&t.config)?)
        .bind(now_ms())
        .bind(&id)
        .execute(&c.hub.db)
        .await?;
    c.hub.gateway.reload().await?;
    Ok(audited(format!("{}: {}", t.name, serde_json::to_string(&t.rule)?), shown(&c, &id).await?))
}

#[derive(Deserialize, JsonSchema)]
struct FullControl {
    on: bool,
    /// The administrator has read what this allows. Needed to turn it on.
    #[serde(default)]
    understood: bool,
    /// How the hub becomes root there, on an SSH server. Leave it out to keep what is set.
    #[serde(default)]
    elevation: Option<crate::native::Elevation>,
}
async fn full_control(c: Ctx, Path(id): Path<String>, Body(b): Body<FullControl>) -> Reply {
    let mut t = find(&c, &id).await?;
    if b.on && !b.understood {
        return Err(ApiError::conflict("Read the warning and confirm it first"));
    }
    t.config.full_control = b.on;
    if let Some(e) = b.elevation.filter(|_| b.on) {
        t.config.elevation = e;
    }
    check(&c, &t, false).await?;
    sqlx::query("UPDATE native_targets SET config=?,updated_at=? WHERE id=?")
        .bind(serde_json::to_string(&t.config)?)
        .bind(now_ms())
        .bind(&id)
        .execute(&c.hub.db)
        .await?;
    c.hub.gateway.reload().await?;
    Ok(audited(format!("{}: {}", t.name, if b.on { "on" } else { "off" }), shown(&c, &id).await?))
}

#[derive(Deserialize, JsonSchema)]
struct TestTarget {
    #[serde(flatten)]
    target: SaveTarget,
    /// The saved server these settings belong to, whose credential and host key are used unless new ones are given.
    #[serde(default)]
    id: Option<String>,
}
async fn test(c: Ctx, Body(b): Body<TestTarget>) -> Reply {
    let mut t = b.target.target("");
    if t.name.is_empty() {
        t.name = if t.local { "This computer".into() } else { t.host.clone() };
    }
    t.credential_id = b.target.credential_id.clone();
    if let Some(id) = &b.id {
        let old = find(&c, id).await?;
        t.credential_id = t.credential_id.or(old.credential_id.filter(|_| old.auth == t.auth));
        t.host_key = t.host_key.or(old.host_key);
    }
    let given = b.target.secret.map(NewSecret::secret).filter(|s| s.password.is_some() || s.key.is_some());
    if let Some(s) = &given {
        s.check()?;
    }
    t.enabled = true;
    check(&c, &t, given.is_some()).await?;
    let n = native(&c);
    let secret = match given {
        Some(s) => s,
        None => n.secret(&t).await?,
    };
    let (name, m) = (t.name.clone(), t.manager);
    let h = Host::trial(t, secret);
    let r = {
        let (ct, who) = (CancellationToken::new(), caller(&c, true));
        let timeout = n.times(&h.target.load()).1;
        let ctx = crate::native::Ctx { n, h: &h, caller: &who, reach: Reach::Unlisted, ct: &ct, timeout };
        n.open(&ctx).await
    };
    let (latency, facts) = (h.status.lock().unwrap().latency_ms, h.facts.load_full());
    h.closed.cancel();
    h.disconnect().await;
    r?;
    let facts = json!(*facts);
    let limits = limits(m, &facts);
    Ok(audited(name, json!({"latency_ms": latency, "facts": facts, "limits": limits})))
}

#[derive(Deserialize, JsonSchema)]
struct HostKey {
    /// The fingerprint the administrator has compared. Trusts it when `trust` is true.
    fingerprint: String,
    trust: bool,
}
async fn host_key(c: Ctx, Path(id): Path<String>, Body(b): Body<HostKey>) -> Reply {
    let t = find(&c, &id).await?;
    let seen: Option<(Option<String>, Option<String>)> =
        sqlx::query_as("SELECT seen_key,seen_fingerprint FROM native_host_keys WHERE target_id=?").bind(&id).fetch_optional(&c.hub.db).await?;
    let Some((Some(key), Some(fingerprint))) = seen else { return Err(ApiError::conflict("There is no key to review. Connect again first.")) };
    if fingerprint != b.fingerprint {
        return Err(ApiError::conflict("The server has offered another key in the meantime. Look at the new fingerprint first."));
    }
    if b.trust {
        let mut tx = crate::db::write(&c.hub.db).await?;
        trust(&mut tx, &id, &key, &fingerprint, &c.user.username).await?;
        tx.commit().await?;
    } else {
        sqlx::query("UPDATE native_host_keys SET seen_key=NULL,seen_fingerprint=NULL,seen_at=NULL WHERE target_id=?").bind(&id).execute(&c.hub.db).await?;
    }
    native(&c).reload().await?;
    Ok(audited(format!("{}: {} {fingerprint}", t.name, if b.trust { "trusted" } else { "dismissed" }), json!({"ok": true})))
}

// ---- watching and working ----

#[derive(Deserialize)]
struct One {
    manager: Manager,
}
async fn overview(c: Ctx, Query(q): Query<One>) -> ApiResult<Json<Value>> {
    let n = native(&c);
    let (total, on): (i64, i64) =
        sqlx::query_as("SELECT count(*),coalesce(sum(enabled),0) FROM native_targets WHERE manager=?").bind(q.manager.as_str()).fetch_one(&c.hub.db).await?;
    let hosts = n.hosts(q.manager);
    let count = |s: conn::State| hosts.iter().filter(|h| h.status.lock().unwrap().state == s).count();
    let recent = if c.user.role >= Role::Operator {
        let own = if c.admin() { "" } else { "AND user=?" };
        let mut bind = vec![q.manager.as_str().to_string()];
        bind.extend((!c.admin()).then(|| c.user.username.clone()));
        rows(&c, &format!("WHERE manager=? {own} ORDER BY id DESC LIMIT 8"), &bind).await?
    } else {
        vec![]
    };
    let waiting: i64 = sqlx::query_scalar("SELECT count(*) FROM native_approvals WHERE state='pending' AND expires_at>? AND manager=?")
        .bind(now_ms())
        .bind(q.manager.as_str())
        .fetch_one(&c.hub.db)
        .await?;
    let review: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM native_host_keys k JOIN native_targets t ON t.id=k.target_id WHERE t.manager=? AND k.seen_key IS NOT NULL AND k.seen_key IS NOT k.host_key",
    )
    .bind(q.manager.as_str())
    .fetch_one(&c.hub.db)
    .await?;
    Ok(Json(json!({
        "enabled": n.on(q.manager), "total": total, "turned_off": total - on, "connected": count(conn::State::Connected), "failed": count(conn::State::Failed),
        "disconnected": hosts.len() - count(conn::State::Connected) - count(conn::State::Failed),
        "active_operations": hosts.iter().map(|h| h.active.load(Ordering::Relaxed)).sum::<u32>(),
        "sessions": hosts.iter().map(|h| { let (idle, busy) = h.shells.count(); idle as u32 + busy }).sum::<u32>(),
        "jobs": n.jobs.all().iter().filter(|j| j.manager == q.manager && j.running()).count(),
        "waiting": waiting, "host_keys": review, "recent": recent,
    })))
}

/// Asks the servers for their load, but never keeps the page waiting for one that does not answer.
async fn status(c: Ctx, Query(q): Query<One>) -> Json<Value> {
    let n = native(&c);
    let who = caller(&c, false);
    let hosts = n.hosts(q.manager);
    let work = hosts.iter().filter(|h| h.target.load().config.monitor).map(|h| {
        let (n, h, who) = (n.clone(), h.clone(), who.clone());
        tokio::spawn(async move { n.sample(&h, &who).await.is_some() })
    });
    let _ = tokio::time::timeout(Duration::from_secs(2), futures::future::join_all(work)).await;
    let mut out = Map::new();
    for h in hosts {
        let mut v = n.connection(&h);
        v["sample"] = json!(h.sample.lock().unwrap().clone().map(|(at, v)| json!({"at": at, "values": v})));
        out.insert(h.target.load().id.clone(), v);
    }
    Json(json!(out))
}
async fn connections(c: Ctx, Query(q): Query<One>) -> Json<Value> {
    let n = native(&c);
    let open: Vec<Value> = n
        .hosts(q.manager)
        .iter()
        .filter(|h| h.status.lock().unwrap().state != conn::State::Disconnected)
        .map(|h| {
            let mut v = n.connection(h);
            let t = h.target.load();
            v["host"] = json!(t.host);
            v["port"] = json!(t.port);
            v["username"] = json!(t.username);
            v["local"] = json!(t.local);
            v
        })
        .collect();
    let all = c.admin();
    let jobs: Vec<Value> = n.jobs.all().iter().filter(|j| j.manager == q.manager && (all || j.user_id == c.user.user_id)).map(|j| j.view()).collect();
    Json(json!({"connections": open, "jobs": jobs}))
}

#[derive(Deserialize, JsonSchema)]
struct Run {
    /// Name of an operation from the catalog.
    op: String,
    /// Its parameters, with `server_id` or `computer_id`.
    #[serde(default)]
    params: Map<String, Value>,
    /// An administrator has seen what will happen and wants it.
    #[serde(default)]
    confirm: bool,
}
async fn run(c: Ctx, Body(b): Body<Run>) -> ApiResult<Json<Value>> {
    let op = ops::find(&b.op).ok_or_else(|| ApiError::bad("There is no such operation"))?;
    let ct = CancellationToken::new();
    // Closing the page cancels what is still running.
    let _stop = ct.clone().drop_guard();
    let (n, who, params) = (native(&c).clone(), caller(&c, b.confirm), b.params);
    let work = tokio::spawn(async move { n.call(&who, op, params, &ct).await });
    Ok(Json(work.await.map_err(ApiError::internal)??))
}

fn host(c: &Ctx, id: &str) -> ApiResult<Arc<Host>> {
    native(c).host(id).ok_or_else(|| ApiError::new(StatusCode::CONFLICT, "disabled", "This server is turned off or does not exist"))
}
fn file_op(h: &Host, upload: bool) -> &'static ops::Op {
    let m = h.target.load().manager;
    let name = format!("{}_{}{}", m.as_str(), if upload { "upload" } else { "download" }, if m.api() { "_file" } else { "" });
    ops::find(&name).expect("in the table")
}
fn target_args(h: &Host, path: &str) -> JsonObject {
    let mut a = JsonObject::new();
    let t = h.target.load();
    let id = match t.manager {
        Manager::Ssh => "server_id",
        Manager::Windows => "computer_id",
        _ => "device_id",
    };
    a.insert(id.into(), json!(t.id));
    a.insert("path".into(), json!(path));
    a
}
fn note(h: &Host, who: &Caller, asked: bool) -> Note {
    let t = h.target.load();
    let approval = if asked && who.from == From::Admin { "confirmed in the dashboard".into() } else { String::new() };
    Note { targets: vec![(Some(t.id.clone()), t.name.clone())], approval }
}
async fn slot(h: &Host) -> ApiResult<tokio::sync::OwnedSemaphorePermit> {
    let p = tokio::time::timeout(Duration::from_secs(30), h.ops.clone().acquire_owned()).await;
    p.ok().and_then(Result::ok).ok_or_else(|| ApiError::conflict("The server is busy with other requests. Try again shortly."))
}

#[derive(Deserialize)]
struct FilePath {
    path: String,
    /// Only open the file and say its name and size, so that the page can show an error before the browser takes over.
    #[serde(default)]
    check: bool,
}
async fn download(c: Ctx, Path(id): Path<String>, Query(q): Query<FilePath>) -> Reply {
    let started = std::time::Instant::now();
    let (n, h, who) = (native(&c), host(&c, &id)?, caller(&c, true));
    let args = target_args(&h, &q.path);
    let max = u64::from(c.hub.settings.load().native.max_transfer_mb) << 20;
    let ct = CancellationToken::new();
    let permit = slot(&h).await?;
    let busy = h.begin();
    let r = async {
        let reach = n.transfer(&who, &h, false, &args).await?;
        let ctx = crate::native::Ctx { n, h: &h, caller: &who, reach, ct: &ct, timeout: Duration::from_secs(60) };
        let path = files::parse(h.target.load().manager, &q.path)?;
        let data = infra::open(&ctx, &path).await?;
        // Images and disks are what these devices are for, so the limit is not for them.
        if data.size > max && !h.target.load().manager.api() {
            return Err(Fail::new("too_large", format!("The file is larger than the limit of {} MB.", max >> 20)));
        }
        Ok((path, data.size, data.stream))
    }
    .await;
    let said = r.as_ref().map(|(p, size, _)| json!({"path": p, "size": size})).map_err(Clone::clone);
    if !q.check || said.is_err() {
        n.record(&who, file_op(&h, false), &args, &note(&h, &who, false), started.elapsed(), &said).await;
    }
    let (path, size, stream) = r?;
    let name = infra::base(&path).to_string();
    if q.check {
        return Ok(Json(json!({"name": name, "size": size})).into_response());
    }
    let stream = stream.inspect(move |_| {
        // The server's slot and connection stay taken until the last byte is out.
        let _ = (&permit, &busy);
    });
    let plain: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') { c } else { '_' }).collect();
    let encoded = percent_encoding::utf8_percent_encode(&name, percent_encoding::NON_ALPHANUMERIC);
    let headers = [
        (header::CONTENT_TYPE, "application/octet-stream".to_string()),
        (header::CONTENT_LENGTH, size.to_string()),
        (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{plain}\"; filename*=UTF-8''{encoded}")),
    ];
    // A file can grow or shrink while it is read; the declared length must stay true.
    Ok((headers, axum::body::Body::from_stream(limited(stream, size))).into_response())
}
/// At most `size` bytes. A file that got shorter ends the response with an error instead of looking complete.
fn limited(
    s: impl futures::Stream<Item = std::io::Result<bytes::Bytes>> + Send + 'static,
    size: u64,
) -> impl futures::Stream<Item = std::io::Result<bytes::Bytes>> + Send {
    futures::stream::unfold((Box::pin(s), size), |(mut s, left)| async move {
        if left == 0 {
            return None;
        }
        match s.next().await {
            Some(Ok(mut b)) => {
                b.truncate(usize::try_from(left).unwrap_or(usize::MAX));
                let n = left - b.len() as u64;
                Some((Ok(b), (s, n)))
            }
            Some(Err(e)) => Some((Err(e), (s, 0))),
            None => Some((Err(std::io::ErrorKind::UnexpectedEof.into()), (s, 0))),
        }
    })
}

#[derive(Deserialize)]
struct Upload {
    path: String,
    #[serde(default)]
    overwrite: bool,
    #[serde(default)]
    backup: bool,
    #[serde(default)]
    confirm: bool,
}
async fn upload(c: Ctx, Path(id): Path<String>, Query(q): Query<Upload>, h: HeaderMap, body: axum::body::Body) -> ApiResult<Json<Value>> {
    let size = length(&h);
    let started = std::time::Instant::now();
    let (n, h, who) = (native(&c).clone(), host(&c, &id)?, caller(&c, q.confirm));
    let mut args = target_args(&h, &q.path);
    args.insert("overwrite".into(), json!(q.overwrite));
    args.insert("backup".into(), json!(q.backup));
    let max = u64::from(c.hub.settings.load().native.max_transfer_mb) << 20;
    let ct = CancellationToken::new();
    let _stop = ct.clone().drop_guard();
    // On its own, so that it can clean up when the browser goes away.
    let work = tokio::spawn(async move {
        let r = async {
            let reach = n.transfer(&who, &h, true, &args).await?;
            let _slot = slot(&h).await.map_err(|e| crate::native::Fail::new("busy", e.message))?;
            let _busy = h.begin();
            if h.target.load().manager.api() {
                let size = size.ok_or_else(|| Fail::invalid("the size of the file is missing"))?;
                let ctx = crate::native::Ctx { n: &n, h: &h, caller: &who, reach, ct: &ct, timeout: Duration::from_secs(120) };
                return infra::store(&ctx, &q.path, q.overwrite, Source { size, stream: body.into_data_stream().map_err(std::io::Error::other).boxed() }).await;
            }
            let data = tokio_util::io::StreamReader::new(body.into_data_stream().map_err(std::io::Error::other));
            files::Files { n: &n, h: &h, reach, ct: &ct, timeout: Duration::from_secs(120) }.write(&q.path, q.overwrite, q.backup, Box::new(data), max).await
        }
        .await;
        n.record(&who, file_op(&h, true), &args, &note(&h, &who, q.overwrite), started.elapsed(), &r).await;
        r
    });
    Ok(Json(work.await.map_err(ApiError::internal)??))
}

// ---- signing in with a second factor ----

#[derive(Deserialize, JsonSchema)]
struct Code {
    /// The current code of the authenticator app.
    code: String,
}
async fn code(c: Ctx, Path(id): Path<String>, Body(b): Body<Code>) -> Reply {
    let t = find(&c, &id).await?;
    let Some(credential) = t.credential_id.clone().filter(|_| t.manager == Manager::Synology) else {
        return Err(ApiError::bad("Only a Synology NAS with a stored password takes a code here"));
    };
    if !c.hub.auth.allow_attempt(&format!("nas-code:{id}"), 5) {
        return Err(ApiError::new(StatusCode::TOO_MANY_REQUESTS, "slow_down", "Too many codes were tried. Wait a minute"));
    }
    let n = native(&c);
    let (connect, timeout, _) = n.times(&t);
    let secret = n.secret(&t).await?;
    let device = synology::Client::trust(&t, secret.clone(), b.code.trim(), connect, timeout).await?;
    let secret = Secret { device: Some(device), ..secret };
    sqlx::query("UPDATE native_credentials SET secret=?,updated_at=? WHERE id=?")
        .bind(secret.seal(&c.hub.key, &credential)?)
        .bind(now_ms())
        .bind(&credential)
        .execute(&c.hub.db)
        .await?;
    c.hub.gateway.reload().await?;
    if let Some(h) = n.host(&id) {
        h.disconnect().await;
    }
    Ok(audited(t.name, json!({"ok": true})))
}

// ---- background work ----

#[derive(Deserialize)]
struct TaskQuery {
    /// Such as `esxi_` or `synology_`.
    #[serde(default)]
    kind: String,
    #[serde(default)]
    target: String,
}
async fn tasks(c: Ctx, Query(q): Query<TaskQuery>) -> ApiResult<Json<Value>> {
    let plain = |s: &str| s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if !plain(&q.kind) || !plain(&q.target) {
        return Err(ApiError::bad("This is not a kind of work"));
    }
    Ok(Json(native(&c).show_tasks(&caller(&c, false), &q.kind, "", &q.target).await?))
}
async fn task(c: Ctx, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    Ok(Json(native(&c).show_tasks(&caller(&c, false), "", &id, "").await?))
}
async fn cancel_task(c: Ctx, Path(id): Path<String>) -> Reply {
    let who = caller(&c, true);
    let t = native(&c).show_tasks(&who, "", &id, "").await?;
    let v = native(&c).cancel_task(&who, "", &id).await?;
    Ok(audited(t["title"].as_str().unwrap_or(&id), v))
}

// ---- images and profiles for new machines ----

async fn images(c: Ctx) -> ApiResult<Json<Value>> {
    Ok(Json(native(&c).library_view().await?))
}
fn length(h: &HeaderMap) -> Option<u64> {
    h.get(header::CONTENT_LENGTH)?.to_str().ok()?.parse().ok()
}
#[derive(Deserialize)]
struct NewImage {
    name: String,
    /// The checksum from the maker, to compare with.
    #[serde(default)]
    sha256: String,
}
async fn add_image(c: Ctx, Query(q): Query<NewImage>, h: HeaderMap, body: axum::body::Body) -> Reply {
    let size = length(&h).ok_or_else(|| ApiError::bad("The size of the image is missing"))?;
    let name = credential_name(&q.name)?.to_string();
    let sum = q.sha256.trim().to_lowercase();
    if !sum.is_empty() && (sum.len() != 64 || !sum.bytes().all(|b| b.is_ascii_hexdigit())) {
        return Err(ApiError::bad("A SHA-256 checksum has 64 digits from 0 to f"));
    }
    let n = native(&c);
    let id = esxi::images::id_for(&name);
    if n.image(&id).await?.is_some_and(|e| e.id == id) {
        return Err(ApiError::conflict("The library has an image of this name already"));
    }
    let data = Source { size, stream: body.into_data_stream().map_err(std::io::Error::other).boxed() };
    let e = n.add_image(&id, &name, &c.user.username, Some(sum.as_str()).filter(|s| !s.is_empty()), data).await?;
    n.changed();
    Ok(audited(format!("{name}, SHA-256 {}", e.sha256), json!(e)))
}
async fn fetch_image(c: Ctx, Path(id): Path<String>) -> Reply {
    let v = native(&c).start_image_download(&caller(&c, true), &id).await?;
    Ok(audited(id, v))
}
async fn delete_image(c: Ctx, Path(id): Path<String>) -> Reply {
    native(&c).delete_image(&id).await?;
    native(&c).changed();
    Ok(audited(id, json!({"ok": true})))
}

async fn profiles(c: Ctx) -> ApiResult<Json<Value>> {
    let all = esxi::profiles(native(&c)).await?;
    Ok(Json(json!(
        all.iter()
            .map(|p| {
                let mut v = json!({"id": p.id, "name": p.name, "config": p.profile, "has_product_key": !p.profile.product_key.is_empty()});
                // It is never sent back, like every other secret.
                v["config"].as_object_mut().map(|o| o.remove("product_key"));
                v
            })
            .collect::<Vec<_>>()
    )))
}
#[derive(Deserialize, JsonSchema)]
struct SaveProfile {
    name: String,
    /// Without a product key, the stored one stays.
    config: esxi::Profile,
    #[serde(default)]
    remove_product_key: bool,
}
async fn save_profile(c: &Ctx, id: &str, mut b: SaveProfile, new: bool) -> ApiResult<String> {
    let name = credential_name(&b.name)?.to_string();
    let all = esxi::profiles(native(c)).await?;
    if all.iter().any(|p| p.id != id && p.name.eq_ignore_ascii_case(&name)) {
        return Err(ApiError::conflict("That name is already in use"));
    }
    if !new {
        let old = all.iter().find(|p| p.id == id).ok_or_else(|| ApiError::not_found("Profile"))?;
        if b.config.product_key.is_empty() && !b.remove_product_key {
            b.config.product_key = old.profile.product_key.clone();
        }
    }
    esxi::valid_profile(&b.config)?;
    // The script and the product key may be private, so the whole profile is stored like a credential.
    let sealed = c.hub.key.seal(&format!("profile:{id}"), &serde_json::to_vec(&b.config)?)?;
    sqlx::query("INSERT INTO esxi_profiles(id,name,config,created_by,updated_at) VALUES(?,?,?,?,?) ON CONFLICT(id) DO UPDATE SET name=excluded.name,config=excluded.config,updated_at=excluded.updated_at")
        .bind(id)
        .bind(&name)
        .bind(sealed)
        .bind(&c.user.username)
        .bind(now_ms())
        .execute(&c.hub.db)
        .await?;
    native(c).changed();
    Ok(name)
}
async fn add_profile(c: Ctx, Body(b): Body<SaveProfile>) -> Reply {
    let id = crypto::new_id();
    let name = save_profile(&c, &id, b, true).await?;
    Ok(audited(name, json!({"id": id})))
}
async fn change_profile(c: Ctx, Path(id): Path<String>, Body(b): Body<SaveProfile>) -> Reply {
    let name = save_profile(&c, &id, b, false).await?;
    Ok(audited(name, json!({"ok": true})))
}
async fn delete_profile(c: Ctx, Path(id): Path<String>) -> Reply {
    let name: Option<String> = sqlx::query_scalar("DELETE FROM esxi_profiles WHERE id=? RETURNING name").bind(&id).fetch_optional(&c.hub.db).await?;
    native(&c).changed();
    Ok(audited(name.ok_or_else(|| ApiError::not_found("Profile"))?, json!({"ok": true})))
}

// ---- credentials ----

async fn credentials(c: Ctx) -> ApiResult<Json<Value>> {
    type Row = (String, String, String, Option<String>, bool, i64, i64);
    let rows: Vec<Row> =
        sqlx::query_as("SELECT id,name,kind,fingerprint,shared,created_at,updated_at FROM native_credentials ORDER BY name").fetch_all(&c.hub.db).await?;
    let used: Vec<(String, String, String)> =
        sqlx::query_as("SELECT credential_id,name,manager FROM native_targets WHERE credential_id IS NOT NULL ORDER BY name").fetch_all(&c.hub.db).await?;
    Ok(Json(json!(
        rows.iter()
            .map(|r| {
                let by: Vec<Value> = used.iter().filter(|u| u.0 == r.0).map(|u| json!({"name": u.1, "manager": u.2})).collect();
                json!({"id": r.0, "name": r.1, "kind": r.2, "fingerprint": r.3, "shared": r.4, "created_at": r.5, "updated_at": r.6, "used_by": by})
            })
            .collect::<Vec<_>>()
    )))
}
fn credential_name(n: &str) -> ApiResult<&str> {
    let n = n.trim();
    if n.is_empty() || n.chars().count() > 80 || n.chars().any(char::is_control) {
        return Err(ApiError::bad("Enter a name of at most 80 characters"));
    }
    Ok(n)
}
#[derive(Deserialize, JsonSchema)]
struct NewCredential {
    name: String,
    secret: NewSecret,
}
async fn add_credential(c: Ctx, Body(b): Body<NewCredential>) -> Reply {
    let name = credential_name(&b.name)?.to_string();
    let id = insert_credential(&c, &c.hub.db, &name, &b.secret.secret(), true).await?;
    c.hub.gateway.reload().await?;
    Ok(audited(name, json!({"id": id})))
}
#[derive(Deserialize, JsonSchema)]
struct ChangeCredential {
    name: String,
    /// Leave out to keep the current secret.
    #[serde(default)]
    secret: Option<NewSecret>,
}
async fn change_credential(c: Ctx, Path(id): Path<String>, Body(b): Body<ChangeCredential>) -> Reply {
    let name = credential_name(&b.name)?.to_string();
    let kind: String = sqlx::query_scalar("SELECT kind FROM native_credentials WHERE id=?")
        .bind(&id)
        .fetch_optional(&c.hub.db)
        .await?
        .ok_or_else(|| ApiError::not_found("Credential"))?;
    let secret = b.secret.map(NewSecret::secret).filter(|s| s.password.is_some() || s.key.is_some());
    if let Some(s) = &secret {
        let fingerprint = s.check()?;
        if s.kind() != kind {
            return Err(ApiError::bad("A password cannot replace a key, or the other way round. Store a new credential instead."));
        }
        sqlx::query("UPDATE native_credentials SET secret=?,fingerprint=?,updated_at=? WHERE id=?")
            .bind(s.seal(&c.hub.key, &id)?)
            .bind(fingerprint)
            .bind(now_ms())
            .bind(&id)
            .execute(&c.hub.db)
            .await?;
    }
    sqlx::query("UPDATE native_credentials SET name=? WHERE id=?").bind(&name).bind(&id).execute(&c.hub.db).await?;
    c.hub.gateway.reload().await?;
    if secret.is_some() {
        // Open connections were made with the old secret.
        for m in Manager::ALL {
            for h in native(&c).hosts(m) {
                if h.target.load().credential_id.as_ref() == Some(&id) {
                    h.disconnect().await;
                }
            }
        }
    }
    Ok(audited(format!("{name}{}", if secret.is_some() { ": new secret" } else { "" }), json!({"ok": true})))
}
async fn delete_credential(c: Ctx, Path(id): Path<String>) -> Reply {
    let used: i64 = sqlx::query_scalar("SELECT count(*) FROM native_targets WHERE credential_id=?").bind(&id).fetch_one(&c.hub.db).await?;
    if used > 0 {
        return Err(ApiError::conflict("Servers still use this credential"));
    }
    let name: Option<String> = sqlx::query_scalar("DELETE FROM native_credentials WHERE id=? RETURNING name").bind(&id).fetch_optional(&c.hub.db).await?;
    let name = name.ok_or_else(|| ApiError::not_found("Credential"))?;
    c.hub.gateway.reload().await?;
    Ok(audited(name, json!({"ok": true})))
}

// ---- groups ----

async fn groups(c: Ctx, Query(q): Query<Which>) -> ApiResult<Json<Value>> {
    let rows: Vec<(String, String, String, String, i64)> = sqlx::query_as(
        "SELECT g.id,g.manager,g.name,g.rule,(SELECT count(*) FROM native_targets t WHERE t.group_id=g.id) FROM native_groups g ORDER BY g.name COLLATE NOCASE",
    )
    .fetch_all(&c.hub.db)
    .await?;
    let rows = rows.iter().filter(|r| q.manager.is_none_or(|m| m.as_str() == r.1));
    Ok(Json(json!(
        rows.map(|r| json!({"id": r.0, "manager": r.1, "name": r.2, "rule": serde_json::from_str::<Value>(&r.3).unwrap_or_default(), "servers": r.4}))
            .collect::<Vec<_>>()
    )))
}
#[derive(Deserialize, JsonSchema)]
struct SaveGroup {
    manager: Manager,
    name: String,
    /// Permissions for servers of the group that have none of their own.
    #[serde(default)]
    rule: Rule,
}
impl SaveGroup {
    fn check(&self) -> ApiResult<&str> {
        self.rule.validate().map_err(said)?;
        if !policy::fits(&self.rule, self.manager) {
            return Err(ApiError::bad("These permissions belong to another service"));
        }
        credential_name(&self.name)
    }
}
async fn add_group(c: Ctx, Body(b): Body<SaveGroup>) -> Reply {
    let (id, name) = (crypto::new_id(), b.check()?);
    sqlx::query("INSERT INTO native_groups(id,manager,name,rule) VALUES(?,?,?,?)")
        .bind(&id)
        .bind(b.manager.as_str())
        .bind(name)
        .bind(serde_json::to_string(&b.rule)?)
        .execute(&c.hub.db)
        .await?;
    native(&c).reload().await?;
    Ok(audited(name, json!({"id": id})))
}
async fn change_group(c: Ctx, Path(id): Path<String>, Body(b): Body<SaveGroup>) -> Reply {
    let name = b.check()?;
    let rule = serde_json::to_string(&b.rule)?;
    let r = sqlx::query("UPDATE native_groups SET name=?,rule=? WHERE id=? AND manager=?")
        .bind(name)
        .bind(&rule)
        .bind(&id)
        .bind(b.manager.as_str())
        .execute(&c.hub.db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::not_found("Group"));
    }
    native(&c).reload().await?;
    Ok(audited(format!("{name}: {rule}"), json!({"ok": true})))
}
async fn delete_group(c: Ctx, Path(id): Path<String>) -> Reply {
    let name: Option<String> = sqlx::query_scalar("DELETE FROM native_groups WHERE id=? RETURNING name").bind(&id).fetch_optional(&c.hub.db).await?;
    let name = name.ok_or_else(|| ApiError::not_found("Group"))?;
    native(&c).reload().await?;
    Ok(audited(name, json!({"ok": true})))
}

// ---- clients ----

async fn clients(c: Ctx) -> ApiResult<Json<Value>> {
    let keys: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT k.id,k.name,u.username FROM api_keys k JOIN users u ON u.id=k.user_id WHERE k.revoked_at IS NULL AND (k.expires_at IS NULL OR k.expires_at>?) ORDER BY k.name",
    )
    .bind(now_ms())
    .fetch_all(&c.hub.db)
    .await?;
    let apps: Vec<(String,)> = sqlx::query_as("SELECT DISTINCT client_name FROM oauth_grants WHERE revoked_at IS NULL ORDER BY client_name COLLATE NOCASE")
        .fetch_all(&c.hub.db)
        .await?;
    type Row = (String, String, String, Option<String>);
    let rules: Vec<Row> = sqlx::query_as("SELECT id,mode,rule,targets FROM native_clients").fetch_all(&c.hub.db).await?;
    let mut all: Vec<(String, String, &str, String)> = keys.into_iter().map(|k| (format!("key:{}", k.0), k.1, "key", k.2)).collect();
    all.extend(apps.into_iter().map(|a| (format!("app:{}", a.0), a.0, "app", String::new())));
    if !all.iter().any(|a| a.0 == "app:Dashboard") {
        all.push(("app:Dashboard".into(), "Dashboard".into(), "playground", String::new()));
    }
    // Limits stay visible when the key is gone, so that they can be removed.
    for r in &rules {
        if !all.iter().any(|a| a.0 == r.0) {
            all.push((r.0.clone(), r.0.split_once(':').map_or(r.0.clone(), |x| x.1.into()), "gone", String::new()));
        }
    }
    Ok(Json(json!(
        all.iter()
            .map(|(id, name, kind, user)| {
                let r = rules.iter().find(|r| r.0 == *id);
                json!({"id": id, "name": name, "kind": kind, "user": user, "limited": r.is_some(), "mode": r.map_or("", |r| &r.1),
                    "rule": r.and_then(|r| serde_json::from_str::<Rule>(&r.2).ok()).unwrap_or_default(),
                    "targets": r.and_then(|r| r.3.as_deref()).and_then(|t| serde_json::from_str::<Value>(t).ok())})
            })
            .collect::<Vec<_>>()
    )))
}
#[derive(Deserialize, JsonSchema)]
struct SaveClient {
    /// `key:<id>` or `app:<name>`.
    id: String,
    /// Which tools it sees. Missing follows the manager's setting.
    #[serde(default)]
    mode: Option<Mode>,
    #[serde(default)]
    rule: Rule,
    /// The only servers it may use. Missing means all.
    #[serde(default)]
    targets: Option<BTreeSet<String>>,
}
async fn save_client(c: Ctx, Body(b): Body<SaveClient>) -> Reply {
    if !(b.id.starts_with("key:") || b.id.starts_with("app:")) || b.id.len() > 300 {
        return Err(ApiError::bad("This is not an API key or an app"));
    }
    b.rule.validate().map_err(said)?;
    if !b.rule.auto.is_empty() || !b.rule.approve.is_empty() {
        return Err(ApiError::bad("Approvals are set on servers and groups, not on clients"));
    }
    let r = ClientRule { mode: b.mode, rule: b.rule, targets: b.targets };
    if r == ClientRule::default() {
        sqlx::query("DELETE FROM native_clients WHERE id=?").bind(&b.id).execute(&c.hub.db).await?;
    } else {
        let mode = r.mode.map(|m| json!(m)).and_then(|m| m.as_str().map(String::from)).unwrap_or_default();
        sqlx::query("INSERT INTO native_clients(id,mode,rule,targets) VALUES(?,?,?,?) ON CONFLICT(id) DO UPDATE SET mode=excluded.mode,rule=excluded.rule,targets=excluded.targets")
            .bind(&b.id)
            .bind(mode)
            .bind(serde_json::to_string(&r.rule)?)
            .bind(r.targets.as_ref().map(serde_json::to_string).transpose()?)
            .execute(&c.hub.db)
            .await?;
    }
    native(&c).reload().await?;
    // Clients keep the list of tools they were given until they are told.
    c.hub.gateway.reload().await?;
    Ok(audited(format!("{}: {}", b.id, serde_json::to_string(&r.rule)?), json!({"ok": true})))
}

// ---- presets ----

async fn presets(c: Ctx, Query(q): Query<Which>) -> ApiResult<Json<Value>> {
    let rows: Vec<(String, String, String, String, String, bool)> =
        sqlx::query_as("SELECT id,manager,name,description,command,approval FROM native_presets ORDER BY name COLLATE NOCASE").fetch_all(&c.hub.db).await?;
    let rows = rows.iter().filter(|r| q.manager.is_none_or(|m| m.as_str() == r.1));
    Ok(Json(json!(
        rows.map(|r| json!({"id": r.0, "manager": r.1, "name": r.2, "description": r.3, "command": r.4, "approval": r.5, "arguments": crate::native::placeholders(&r.4)}))
            .collect::<Vec<_>>()
    )))
}
#[derive(Deserialize, JsonSchema)]
struct SavePreset {
    manager: Manager,
    name: String,
    #[serde(default)]
    description: String,
    /// The command. `{name}` stands for a value that the caller gives; it can never become part of the command itself.
    command: String,
    /// Ask an administrator each time.
    #[serde(default)]
    approval: bool,
}
impl SavePreset {
    fn check(&self) -> ApiResult<&str> {
        if self.command.trim().is_empty() || self.command.len() > 65_536 {
            return Err(ApiError::bad("Enter a command"));
        }
        if self.description.chars().count() > 500 {
            return Err(ApiError::bad("The description is too long"));
        }
        credential_name(&self.name)
    }
}
async fn add_preset(c: Ctx, Body(b): Body<SavePreset>) -> Reply {
    let (id, name) = (crypto::new_id(), b.check()?);
    sqlx::query("INSERT INTO native_presets(id,manager,name,description,command,approval) VALUES(?,?,?,?,?,?)")
        .bind(&id)
        .bind(b.manager.as_str())
        .bind(name)
        .bind(b.description.trim())
        .bind(&b.command)
        .bind(b.approval)
        .execute(&c.hub.db)
        .await?;
    native(&c).changed();
    Ok(audited(name, json!({"id": id})))
}
async fn change_preset(c: Ctx, Path(id): Path<String>, Body(b): Body<SavePreset>) -> Reply {
    let name = b.check()?;
    let r = sqlx::query("UPDATE native_presets SET name=?,description=?,command=?,approval=? WHERE id=? AND manager=?")
        .bind(name)
        .bind(b.description.trim())
        .bind(&b.command)
        .bind(b.approval)
        .bind(&id)
        .bind(b.manager.as_str())
        .execute(&c.hub.db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::not_found("Preset"));
    }
    native(&c).changed();
    Ok(audited(name, json!({"ok": true})))
}
async fn delete_preset(c: Ctx, Path(id): Path<String>) -> Reply {
    let name: Option<String> = sqlx::query_scalar("DELETE FROM native_presets WHERE id=? RETURNING name").bind(&id).fetch_optional(&c.hub.db).await?;
    let name = name.ok_or_else(|| ApiError::not_found("Preset"))?;
    native(&c).changed();
    Ok(audited(name, json!({"ok": true})))
}

// ---- approvals ----

#[derive(sqlx::FromRow, serde::Serialize)]
struct Asked {
    id: String,
    created_at: i64,
    expires_at: i64,
    manager: String,
    target: String,
    op: String,
    user: String,
    client: String,
    risk: String,
    state: String,
    decided_by: Option<String>,
    decided_at: Option<i64>,
    used_at: Option<i64>,
    #[serde(skip)]
    params: Option<Vec<u8>>,
}
const ASKED: &str = "SELECT id,created_at,expires_at,manager,target,op,user,client,risk,CASE WHEN state IN ('pending','approved') AND expires_at<? THEN 'expired' ELSE state END AS state,decided_by,decided_at,used_at,params FROM native_approvals";
#[derive(Deserialize)]
struct ApprovalQuery {
    /// ssh, windows or computer
    manager: Option<String>,
    #[serde(default)]
    pending: bool,
}
async fn approvals(c: Ctx, Query(q): Query<ApprovalQuery>) -> ApiResult<Json<Value>> {
    let sql =
        format!("SELECT * FROM ({ASKED}) WHERE (? IS NULL OR manager=?) AND (NOT ? OR state='pending') AND (? OR user=?) ORDER BY created_at DESC LIMIT 200");
    let m = q.manager;
    let rows: Vec<Asked> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(now_ms())
        .bind(&m)
        .bind(&m)
        .bind(q.pending)
        .bind(c.admin())
        .bind(&c.user.username)
        .fetch_all(&c.hub.db)
        .await?;
    Ok(Json(json!(rows)))
}
async fn approval(c: Ctx, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let sql = format!("{ASKED} WHERE id=? AND (? OR user=?)");
    let r: Option<Asked> =
        sqlx::query_as(sqlx::AssertSqlSafe(sql)).bind(now_ms()).bind(&id).bind(c.admin()).bind(&c.user.username).fetch_optional(&c.hub.db).await?;
    let r = r.ok_or_else(|| ApiError::not_found("Request"))?;
    let mut v = json!(r);
    v["params"] = match &r.params {
        Some(p) => serde_json::from_slice(&c.hub.key.open(&format!("approval:{id}"), p)?)?,
        None => Value::Null,
    };
    v["help"] = json!(ops::find(&r.op).map(|o| o.help).or_else(|| crate::computer::tools::help(&r.op)));
    Ok(Json(v))
}
#[derive(Deserialize, JsonSchema)]
struct Decision {
    approve: bool,
}
async fn decide(c: Ctx, Path(id): Path<String>, Body(b): Body<Decision>) -> Reply {
    if !native(&c).decide(&id, b.approve, &c.user.username).await? {
        return Err(ApiError::conflict("This request has expired or was decided already"));
    }
    let (op, target, client): (String, String, String) =
        sqlx::query_as("SELECT op,target,client FROM native_approvals WHERE id=?").bind(&id).fetch_one(&c.hub.db).await?;
    Ok(audited(format!("{}: {op} on {target}, asked by {client}", if b.approve { "approved once" } else { "rejected" }), json!({"ok": true})))
}

// ---- history ----

#[derive(sqlx::FromRow, serde::Serialize)]
struct Entry {
    id: i64,
    ts: i64,
    manager: String,
    target_id: Option<String>,
    target: String,
    user: String,
    client: String,
    op: String,
    params: String,
    duration_ms: i64,
    exit_code: Option<i64>,
    approval: String,
    ok: bool,
    error: Option<String>,
}
async fn rows(c: &Ctx, rest: &str, bind: &[String]) -> ApiResult<Vec<Entry>> {
    let sql = format!("SELECT id,ts,manager,target_id,target,user,client,op,params,duration_ms,exit_code,approval,ok,error FROM native_activity {rest}");
    let mut q = sqlx::query_as(sqlx::AssertSqlSafe(sql));
    for b in bind {
        q = q.bind(b.clone());
    }
    Ok(q.fetch_all(&c.hub.db).await?)
}
#[derive(Deserialize)]
struct Search {
    /// ssh, windows or computer
    manager: Option<String>,
    target: Option<String>,
    #[serde(default)]
    q: String,
    /// `ok` or `failed`.
    #[serde(default)]
    result: String,
    /// Only older entries than this one.
    before: Option<i64>,
    #[serde(default)]
    limit: Option<u32>,
}
async fn activity(c: Ctx, Query(s): Query<Search>) -> ApiResult<Json<Value>> {
    let mut on = vec!["1=1".to_string()];
    let mut bind = vec![];
    if let Some(m) = s.manager {
        on.push("manager=?".into());
        bind.push(m);
    }
    if let Some(t) = s.target.filter(|t| !t.is_empty()) {
        on.push("target_id=?".into());
        bind.push(t);
    }
    if !s.q.trim().is_empty() {
        let like = format!("%{}%", s.q.trim().replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
        on.push(format!("({})", ["op", "target", "user", "client", "params", "coalesce(error,'')"].map(|c| format!("{c} LIKE ? ESCAPE '\\'")).join(" OR ")));
        bind.extend(std::iter::repeat_n(like, 6));
    }
    match s.result.as_str() {
        "ok" => on.push("ok=1".into()),
        "failed" => on.push("ok=0".into()),
        _ => {}
    }
    if let Some(b) = s.before {
        on.push(format!("id<{b}"));
    }
    if !c.admin() {
        on.push("user=?".into());
        bind.push(c.user.username.clone());
    }
    let limit = s.limit.unwrap_or(50).clamp(1, 200);
    let mut all = rows(&c, &format!("WHERE {} ORDER BY id DESC LIMIT {}", on.join(" AND "), limit + 1), &bind).await?;
    let more = all.len() > limit as usize;
    all.truncate(limit as usize);
    Ok(Json(json!({"entries": all, "more": more})))
}
