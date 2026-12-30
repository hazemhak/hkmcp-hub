//! Connected servers, their tools, and the playground.
use super::*;
use crate::{
    gateway::{
        CallContext,
        config::{Kind, Secrets, ServerConfig},
        oauth::{self, Start},
        openapi,
        store::{self, NewServer},
        upstream::{ServerDef, Upstream},
    },
    net::ssrf,
};
use axum::extract::{Path, Query, RawQuery};
use rmcp::model::{CallToolRequestParams, GetPromptRequestParams, ReadResourceRequestParams};
use serde::Deserialize;
use std::{collections::BTreeMap, time::Duration};

pub(super) fn routes(a: &mut Api) {
    a.tag = "servers";
    a.get("/servers", VIEWER, "List connected servers", list);
    a.post::<Save, _, _>("/servers", ADMIN, "server.create", "Add a server", create);
    a.post::<Save, _, _>("/servers/test", ADMIN, "server.test", "Connect to a server without saving it", test);
    a.post::<Import, _, _>("/servers/import", ADMIN, "server.import", "Import an MCP JSON file", import);
    a.get("/servers/export", ADMIN, "Export servers as MCP JSON, with placeholders for secrets", export);
    a.get("/servers/{id}", VIEWER, "One server with its tools, prompts and resources", show);
    a.write::<Save, _, _>(Method::PUT, "/servers/{id}", ADMIN, "server.update", "Change a server", update);
    a.delete("/servers/{id}", ADMIN, "server.delete", "Remove a server", delete);
    a.post::<Enabled, _, _>("/servers/{id}/enabled", OPERATOR, "server.enabled", "Turn a server on or off", set_enabled);
    a.post::<(), _, _>("/servers/{id}/restart", OPERATOR, "server.restart", "Reconnect a server", restart);
    a.post::<(), _, _>("/servers/{id}/refresh", OPERATOR, "server.refresh", "Connect and read the tool list again", refresh);
    a.post::<(), _, _>("/servers/{id}/rollback", ADMIN, "server.rollback", "Return to the earlier version or configuration", rollback);
    a.post::<(), _, _>("/servers/{id}/oauth", ADMIN, "server.oauth", "Start signing in to a server", oauth_begin);
    a.delete("/servers/{id}/oauth", ADMIN, "server.oauth_forget", "Forget a server's sign-in", oauth_forget);
    a.get("/oauth/callback", VIEWER, "Where servers return after a sign-in", oauth_callback);
    a.post::<Finish, _, _>("/oauth/finish", ADMIN, "server.oauth_connected", "Finish a sign-in with the address the browser ended at", oauth_finish);
    a.post::<OpenApi, _, _>("/openapi/preview", ADMIN, "", "Read an OpenAPI document and list the tools it would give", openapi_preview);
    a.tag = "tools";
    a.get("/tools", VIEWER, "Every discovered tool", tools);
    a.write::<EditTools, _, _>(Method::PATCH, "/tools", OPERATOR, "tool.update", "Enable, disable or confirm tools as read-only", edit_tools);
    a.tag = "playground";
    a.get("/playground/{group_id}", OPERATOR, "What an endpoint offers you", playground);
    a.post::<Run, _, _>("/playground/{group_id}/run", OPERATOR, "playground.run", "Run a tool, prompt or resource", run);
}

/// New values for credentials. A missing name is removed; null keeps the stored value.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct SecretsPatch {
    env: BTreeMap<String, Option<String>>,
    headers: BTreeMap<String, Option<String>>,
    variables: BTreeMap<String, Option<String>>,
    oauth_client_secret: Option<String>,
}
impl SecretsPatch {
    fn apply(self, old: &Secrets) -> ApiResult<Secrets> {
        let merge = |new: BTreeMap<String, Option<String>>, old: &BTreeMap<String, String>| -> ApiResult<BTreeMap<String, String>> {
            new.into_iter()
                .map(|(k, v)| {
                    let v = v.or_else(|| old.get(&k).cloned()).ok_or_else(|| ApiError::bad(format!("Enter a value for {k}")))?;
                    Ok((k, v))
                })
                .collect()
        };
        Ok(Secrets {
            env: merge(self.env, &old.env)?,
            headers: merge(self.headers, &old.headers)?,
            variables: merge(self.variables, &old.variables)?,
            oauth_client_secret: self.oauth_client_secret.unwrap_or_else(|| old.oauth_client_secret.clone()),
        })
    }
}

#[derive(Deserialize, JsonSchema)]
struct Save {
    name: String,
    /// Short identifier used in tool names. Made from the name when missing.
    slug: Option<String>,
    #[serde(default)]
    description: String,
    kind: Kind,
    config: ServerConfig,
    #[serde(default)]
    secrets: SecretsPatch,
    #[serde(default = "yes")]
    enabled: bool,
    /// When testing changes to a saved server: whose stored credentials to use for null values.
    id: Option<String>,
}
fn yes() -> bool {
    true
}

#[derive(sqlx::FromRow)]
struct Row {
    id: String,
    slug: String,
    name: String,
    description: String,
    kind: String,
    enabled: bool,
    created_at: i64,
    updated_at: i64,
    registry_id: Option<String>,
    registry_name: Option<String>,
    installed_version: Option<String>,
    approved_by: Option<String>,
    has_previous: bool,
    has_oauth: bool,
}
const COLUMNS: &str = "SELECT id,slug,name,description,CASE WHEN native IS NULL THEN kind ELSE 'native' END AS kind,enabled,created_at,updated_at,registry_id,registry_name,installed_version,approved_by,previous IS NOT NULL AS has_previous,oauth IS NOT NULL AS has_oauth FROM servers";

fn describe(hub: &Hub, r: Row, full: bool) -> Value {
    let e = hub.gateway.server(&r.id);
    let mut v = json!({
        "id": r.id, "slug": r.slug, "name": r.name, "description": r.description, "kind": r.kind, "enabled": r.enabled,
        "created_at": r.created_at, "updated_at": r.updated_at, "registry_id": r.registry_id, "registry_name": r.registry_name,
        "installed_version": r.installed_version, "approved_by": r.approved_by, "can_rollback": r.has_previous, "signed_in": r.has_oauth,
        "status": null, "tools": 0, "tools_enabled": 0, "connections": 0,
    });
    if let Some(e) = e {
        v["status"] = serde_json::to_value(&**e.up.status.load()).unwrap_or_default();
        v["tools"] = json!(e.tools.len());
        v["tools_enabled"] = json!(e.tools.iter().filter(|t| t.enabled).count());
        v["prompts"] = json!(e.prompts.len());
        v["resources"] = json!(e.resources.len() + e.templates.len());
        v["connections"] = json!(e.up.connections().len());
        // Addresses and arguments can describe the private network, so viewers do not get them.
        if full {
            let d = &e.up.def;
            v["config"] = json!(d.config);
            v["secret_names"] = json!({
                "env": d.secrets.env.keys().collect::<Vec<_>>(), "headers": d.secrets.headers.keys().collect::<Vec<_>>(),
                "variables": d.secrets.variables.keys().collect::<Vec<_>>(), "oauth_client_secret": !d.secrets.oauth_client_secret.is_empty(),
            });
            if d.kind == Kind::Stdio {
                v["command_line"] = json!(crate::marketplace::install::command_line(&d.config));
            }
        }
    }
    v
}
fn full(c: &Ctx) -> bool {
    c.user.role >= Role::Operator
}

async fn list(c: Ctx) -> ApiResult<Json<Value>> {
    let rows: Vec<Row> =
        sqlx::query_as(sqlx::AssertSqlSafe(format!("{COLUMNS} WHERE native IS NULL OR enabled=1 ORDER BY name COLLATE NOCASE"))).fetch_all(&c.hub.db).await?;
    Ok(Json(json!(rows.into_iter().map(|r| describe(&c.hub, r, full(&c))).collect::<Vec<_>>())))
}
async fn find(hub: &Hub, id: &str) -> ApiResult<Row> {
    sqlx::query_as(sqlx::AssertSqlSafe(format!("{COLUMNS} WHERE id=?"))).bind(id).fetch_optional(&hub.db).await?.ok_or_else(|| ApiError::not_found("Server"))
}
/// For changes that make no sense for the hub's own managers.
async fn find_own(hub: &Hub, id: &str) -> ApiResult<Row> {
    let r = find(hub, id).await?;
    if r.kind == "native" {
        return Err(ApiError::bad("This service is part of the hub. Change it on its own page."));
    }
    Ok(r)
}
async fn show(c: Ctx, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let mut v = describe(&c.hub, find(&c.hub, &id).await?, full(&c));
    if let Some(e) = c.hub.gateway.server(&id) {
        v["tool_list"] = json!(e.tools.iter().map(|t| json!({"tool": t.tool, "enabled": t.enabled, "read_only": t.read_only})).collect::<Vec<_>>());
        v["prompt_list"] = json!(e.prompts);
        v["resource_list"] = json!(e.resources);
        v["template_list"] = json!(e.templates);
    }
    Ok(Json(v))
}

async fn create(c: Ctx, Body(b): Body<Save>) -> ApiResult<Response> {
    let secrets = b.secrets.apply(&Secrets::default())?;
    let label = format!("{} ({})", b.name, summary(b.kind, &b.config));
    let new = NewServer {
        name: b.name,
        slug: b.slug,
        description: b.description,
        kind: b.kind,
        config: b.config,
        secrets,
        enabled: b.enabled,
        source: None,
        approved_by: c.user.username.clone(),
    };
    let id = store::insert(&c.hub, new).await?;
    c.hub.gateway.reload().await?;
    Ok(audited(label, json!({"id": id})))
}
fn summary(kind: Kind, cfg: &ServerConfig) -> String {
    if kind == Kind::Stdio { crate::marketplace::install::command_line(cfg) } else { cfg.url.clone() }
}

async fn update(c: Ctx, Path(id): Path<String>, Body(b): Body<Save>) -> ApiResult<Response> {
    find_own(&c.hub, &id).await?;
    let secrets = b.secrets.apply(&store::secrets(&c.hub, &id).await?)?;
    if b.name.trim().is_empty() || b.name.chars().count() > 80 {
        return Err(ApiError::bad("The name must have 1 to 80 characters"));
    }
    store::update(&c.hub, &id, b.kind, &b.config, &secrets, None, &c.user.username).await?;
    let slug = b.slug.as_deref().map(crate::gateway::config::slugify).filter(|s| !s.is_empty());
    sqlx::query("UPDATE servers SET name=?,description=?,slug=coalesce(?,slug),enabled=? WHERE id=?")
        .bind(b.name.trim())
        .bind(&b.description)
        .bind(slug)
        .bind(b.enabled)
        .bind(&id)
        .execute(&c.hub.db)
        .await?;
    c.hub.gateway.reload().await?;
    Ok(audited(format!("{} ({})", b.name, summary(b.kind, &b.config)), json!({"ok": true})))
}

async fn delete(c: Ctx, Path(id): Path<String>) -> ApiResult<Response> {
    let r = find_own(&c.hub, &id).await?;
    sqlx::query("DELETE FROM servers WHERE id=?").bind(&id).execute(&c.hub.db).await?;
    c.hub.gateway.reload().await?;
    Ok(audited(r.name, json!({"ok": true})))
}

async fn test(c: Ctx, Body(b): Body<Save>) -> ApiResult<Response> {
    let old = match &b.id {
        Some(id) => store::secrets(&c.hub, id).await?,
        None => Secrets::default(),
    };
    let secrets = b.secrets.apply(&old)?;
    crate::gateway::config::validate(b.kind, &b.config, &secrets, &c.hub.settings.load()).map_err(|e| ApiError::bad(e.to_string()))?;
    let what = summary(b.kind, &b.config);
    let def = ServerDef {
        // A saved server's id lets the test use its OAuth sign-in.
        id: b.id.clone().unwrap_or_else(|| format!("test-{}", crypto::new_id())),
        slug: "test".into(),
        name: b.name,
        kind: b.kind,
        enabled: true,
        config: b.config,
        secrets,
    };
    let up = Upstream::new(def, c.hub.gateway.shared.clone());
    let r = up.discover().await;
    let st = up.status.load_full();
    up.stop().await;
    match r {
        Ok(d) => Ok(audited(
            what,
            json!({
                "server_name": st.server_name, "server_version": st.server_version, "protocol": st.protocol,
                "tools": d.tools.iter().map(|t| json!({"name": t.name, "description": t.description})).collect::<Vec<_>>(),
                "prompts": d.prompts.len(), "resources": d.resources.len() + d.templates.len(),
            }),
        )),
        Err(e) => Err(ApiError::upstream(e.to_string())),
    }
}

#[derive(Deserialize, JsonSchema)]
struct Enabled {
    enabled: bool,
}
async fn set_enabled(c: Ctx, Path(id): Path<String>, Body(b): Body<Enabled>) -> ApiResult<Response> {
    let r = find(&c.hub, &id).await?;
    if r.kind == "native" && !c.admin() {
        return Err(ApiError::forbidden("Only administrators turn this service on or off"));
    }
    sqlx::query("UPDATE servers SET enabled=? WHERE id=?").bind(b.enabled).bind(&id).execute(&c.hub.db).await?;
    c.hub.gateway.reload().await?;
    if r.kind == "native" && b.enabled {
        // Its tools are known without asking anyone. Store them now, so that an app that connects next sees them.
        c.hub.gateway.discover(&id).await?;
    }
    Ok(audited(format!("{} {}", r.name, if b.enabled { "on" } else { "off" }), json!({"ok": true})))
}
async fn restart(c: Ctx, Path(id): Path<String>) -> ApiResult<Response> {
    let r = find(&c.hub, &id).await?;
    c.hub.gateway.restart(&id).await?;
    Ok(audited(r.name, json!({"ok": true})))
}
async fn refresh(c: Ctx, Path(id): Path<String>) -> ApiResult<Response> {
    let r = find(&c.hub, &id).await?;
    if !r.enabled {
        return Err(ApiError::conflict("Turn the server on first"));
    }
    if let Some(e) = c.hub.gateway.server(&id) {
        e.up.reset_breaker();
    }
    let n = c.hub.gateway.discover(&id).await.map_err(|e| ApiError::upstream(e.to_string()))?;
    Ok(audited(r.name, json!({"tools": n})))
}
async fn rollback(c: Ctx, Path(id): Path<String>) -> ApiResult<Response> {
    let r = find_own(&c.hub, &id).await?;
    let v = store::rollback(&c.hub, &id, &c.user.username).await?;
    c.hub.gateway.reload().await?;
    Ok(audited(format!("{} back to {}", r.name, v.as_deref().unwrap_or("the earlier configuration")), json!({"version": v})))
}

const CALLBACK: &str = "/api/v1/oauth/callback";

/// The two addresses a login page can send the browser back to.
///
/// Most providers accept only https with a domain name, or localhost. A hub at `http://192.168.1.21:8030` has
/// neither, so the login returns to localhost on the person's own computer. Nothing answers there, and the
/// person copies the address into the dashboard.
pub(super) struct Ways {
    pub direct: String,
    pub pasted: String,
    /// The direct way will not work from here.
    pub paste: bool,
    /// The hub has a domain name and https.
    pub https: bool,
}
impl Ways {
    pub fn new(c: &Ctx) -> Self {
        let s = c.hub.settings.load();
        let base = c.info.url_for(&s.network, false);
        let (https, local) = match url::Url::parse(&base) {
            Ok(u) => (u.scheme() == "https" && u.domain().is_some_and(|d| d.contains('.')), oauth::is_loopback(&u)),
            Err(_) => (false, false),
        };
        Self { direct: format!("{base}{CALLBACK}"), pasted: format!("http://localhost:{}{CALLBACK}", s.network.port), paste: !https && !local, https }
    }
}

#[derive(Deserialize)]
struct Begin {
    /// Return to localhost and paste the address. The hub decides when missing.
    paste: Option<bool>,
    /// Come back to the library afterwards.
    #[serde(default)]
    library: bool,
}
async fn oauth_begin(c: Ctx, Path(id): Path<String>, Query(q): Query<Begin>) -> ApiResult<Response> {
    let e = c.hub.gateway.server(&id).ok_or_else(|| ApiError::not_found("Server"))?;
    Ok(audited(e.up.def.name.clone(), begin(&c, &id, q.paste, q.library).await?))
}
pub(super) async fn begin(c: &Ctx, id: &str, paste: Option<bool>, library: bool) -> ApiResult<Value> {
    let e = c.hub.gateway.server(id).ok_or_else(|| ApiError::not_found("Server"))?;
    let s = c.hub.settings.load_full();
    let ways = Ways::new(c);
    let paste = library::paste_only(&e.up.def.config.url) || paste.unwrap_or(ways.paste);
    let start = Start {
        redirect_uri: if paste { &ways.pasted } else { &ways.direct },
        user_id: &c.user.user_id,
        library,
        // Providers read this document over the internet, so it needs the hub's public address.
        client_document: (!paste && s.network.public_url.starts_with("https://")).then(|| crate::auth::oauth::client_document_url(&s.network)),
    };
    let url = c.hub.gateway.shared.oauth.begin(&e.up.def, &s, start).await.map_err(|e| ApiError::upstream(e.to_string()))?;
    Ok(json!({"url": url, "paste": paste}))
}

/// Exchanges the code in `url` for tokens and reconnects the server.
async fn complete(c: &Ctx, url: &str) -> Result<String, String> {
    let query: BTreeMap<String, String> = url::Url::parse(url).map(|u| u.query_pairs().into_owned().collect()).unwrap_or_default();
    if let Some(e) = query.get("error") {
        return Err(query.get("error_description").unwrap_or(e).clone());
    }
    let state = query.get("state").ok_or("the answer has no state")?;
    let id = c.hub.gateway.shared.oauth.finish(url, state, &c.user.user_id).await.map_err(|e| e.to_string())?;
    let _ = c.hub.gateway.restart(&id).await;
    Ok(id)
}
async fn oauth_callback(c: Ctx, RawQuery(q): RawQuery) -> Response {
    let url = format!("{}?{}", Ways::new(&c).direct, q.unwrap_or_default());
    // Looked up first, because finishing forgets the sign-in.
    let state = url::Url::parse(&url).ok().and_then(|u| u.query_pairs().find(|(k, _)| k == "state").map(|(_, v)| v.into_owned()));
    let library = c.hub.gateway.shared.oauth.from_library(state.as_deref().unwrap_or("")).await;
    let to = match complete(&c, &url).await {
        Ok(id) => {
            c.hub.audit(Some(&c.user.username), "server.oauth_connected", &id, "", Some(c.info.ip), true).await;
            if library { format!("/library?signed_in={id}") } else { format!("/servers/{id}?signed_in=1") }
        }
        Err(e) => {
            c.hub.audit(Some(&c.user.username), "server.oauth_connected", "", &e, Some(c.info.ip), false).await;
            let e: String = e.chars().take(300).collect();
            let page = if library { "library" } else { "servers" };
            format!("/{page}?oauth_error={}", percent_encoding::utf8_percent_encode(&e, percent_encoding::NON_ALPHANUMERIC))
        }
    };
    axum::response::Redirect::to(&to).into_response()
}
#[derive(Deserialize, JsonSchema)]
struct Finish {
    /// The whole address from the browser's address bar after the login.
    url: String,
}
async fn oauth_finish(c: Ctx, Body(b): Body<Finish>) -> ApiResult<Response> {
    let url = b.url.trim();
    if !url::Url::parse(url).is_ok_and(|u| u.path() == CALLBACK && u.query().is_some()) {
        return Err(ApiError::bad(format!("Paste the whole address. It contains {CALLBACK}")));
    }
    let id = complete(&c, url).await.map_err(ApiError::upstream)?;
    let name = c.hub.gateway.server(&id).map_or_else(String::new, |e| e.up.def.name.clone());
    Ok(audited(name, json!({"id": id})))
}
async fn oauth_forget(c: Ctx, Path(id): Path<String>) -> ApiResult<Response> {
    let r = find_own(&c.hub, &id).await?;
    sqlx::query("UPDATE servers SET oauth=NULL WHERE id=?").bind(&id).execute(&c.hub.db).await?;
    c.hub.gateway.restart(&id).await?;
    Ok(audited(r.name, json!({"ok": true})))
}

#[derive(Deserialize, JsonSchema)]
struct OpenApi {
    /// Address of the document. Give this or `text`.
    url: Option<String>,
    text: Option<String>,
    #[serde(default)]
    allow_lan: bool,
}
async fn openapi_preview(c: Ctx, Body(b): Body<OpenApi>) -> ApiResult<Json<Value>> {
    let bad = |e: crate::error::anyhow_lite::Error| ApiError::bad(e.to_string());
    let (text, source) = match (b.text.filter(|t| !t.trim().is_empty()), b.url) {
        (Some(t), _) => (t, None),
        (None, Some(u)) => {
            let u = url::Url::parse(&u).map_err(|_| ApiError::bad("That is not a web address"))?;
            let policy = ssrf::Policy { allow_lan: b.allow_lan, lan: c.hub.settings.load().lan_allowlist() };
            policy.check_url(&u).map_err(bad)?;
            let http = ssrf::client(policy, ssrf::Redirects::Any, Duration::from_secs(10))?;
            let fetch = async {
                let mut r = http.get(u.clone()).timeout(Duration::from_secs(30)).send().await?.error_for_status()?;
                let mut out = Vec::new();
                while let Some(x) = r.chunk().await? {
                    out.extend_from_slice(&x);
                    if out.len() > 16 << 20 {
                        crate::bail!("the document is larger than 16 MB");
                    }
                }
                Ok::<_, crate::error::anyhow_lite::Error>(String::from_utf8(out)?)
            };
            (fetch.await.map_err(|e| ApiError::upstream(e.to_string()))?, Some(u))
        }
        _ => return Err(ApiError::bad("Give the address or the text of an OpenAPI document")),
    };
    let r = openapi::convert(&text, source.as_ref()).map_err(bad)?;
    Ok(Json(serde_json::to_value(r)?))
}

// ---- MCP JSON ----

#[derive(Deserialize, JsonSchema)]
struct Import {
    /// The file's content: `mcpServers`, VS Code `servers`, or a bare map of servers.
    json: String,
    /// Only report what would be imported.
    #[serde(default)]
    dry_run: bool,
}
/// Names whose values are treated as credentials when a file does not say.
fn looks_secret(name: &str) -> bool {
    let n = name.to_lowercase();
    ["token", "key", "secret", "password", "passwd", "auth", "credential", "cookie"].iter().any(|w| n.contains(w))
}
fn from_mcp_json(name: &str, v: &Value) -> Result<(Kind, ServerConfig, SecretsPatch, bool), String> {
    let strings = |k: &str| -> BTreeMap<String, String> {
        v[k].as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| Some((k.clone(), v.as_str().map(String::from).or_else(|| (!v.is_null()).then(|| v.to_string()))?)))
            .collect()
    };
    let mut cfg = ServerConfig { lazy: true, ..Default::default() };
    let mut secrets = SecretsPatch::default();
    let kind = v["type"].as_str().or(v["transport"].as_str()).unwrap_or("");
    let url = v["url"].as_str().or(v["serverUrl"].as_str()).or(v["httpUrl"].as_str());
    let kind = if let Some(cmd) = v["command"].as_str() {
        cfg.command = cmd.into();
        cfg.args = v["args"].as_array().into_iter().flatten().filter_map(|a| a.as_str().map(String::from)).collect();
        Kind::Stdio
    } else if let Some(u) = url {
        cfg.url = u.into();
        cfg.lazy = false;
        if kind == "sse" || (kind.is_empty() && u.trim_end_matches('/').ends_with("/sse")) { Kind::Sse } else { Kind::Http }
    } else {
        return Err(format!("{name} has neither a command nor a url"));
    };
    for (k, val) in strings("env") {
        if looks_secret(&k) {
            secrets.env.insert(k, Some(val));
        } else {
            cfg.env.insert(k, val);
        }
    }
    for (k, val) in strings("headers") {
        if looks_secret(&k) {
            secrets.headers.insert(k, Some(val));
        } else {
            cfg.headers.insert(k, val);
        }
    }
    let on = v["disabled"] != true && v["enabled"] != false;
    Ok((kind, cfg, secrets, on))
}
async fn import(c: Ctx, Body(b): Body<Import>) -> ApiResult<Response> {
    let v: Value = serde_json::from_str(&b.json).map_err(|e| ApiError::bad(format!("The file is not valid JSON: {e}")))?;
    let map = ["mcpServers", "servers", "mcp_servers"].iter().find_map(|k| v[k].as_object()).or_else(|| v.as_object());
    let map = map.filter(|m| !m.is_empty()).ok_or_else(|| ApiError::bad("The file lists no servers"))?;
    let mut out = vec![];
    let mut added = 0;
    for (name, v) in map {
        let one = async {
            let (kind, config, secrets, enabled) = from_mcp_json(name, v)?;
            let secrets = secrets.apply(&Secrets::default()).map_err(|e| e.message)?;
            let command = summary(kind, &config);
            crate::gateway::config::validate(kind, &config, &secrets, &c.hub.settings.load()).map_err(|e| e.to_string())?;
            if !b.dry_run {
                let new = NewServer {
                    name: name.clone(),
                    slug: None,
                    description: String::new(),
                    kind,
                    config,
                    secrets,
                    enabled,
                    source: None,
                    approved_by: c.user.username.clone(),
                };
                store::insert(&c.hub, new).await.map_err(|e| e.message)?;
            }
            Ok::<_, String>((kind, command))
        };
        match one.await {
            Ok((kind, command)) => {
                added += 1;
                out.push(json!({"name": name, "ok": true, "kind": kind, "command": command}));
            }
            Err(e) => out.push(json!({"name": name, "ok": false, "error": e})),
        }
    }
    if !b.dry_run {
        c.hub.gateway.reload().await?;
    }
    Ok(audited(format!("{} {added} servers", if b.dry_run { "checked" } else { "added" }), json!({"servers": out})))
}
async fn export(c: Ctx) -> ApiResult<Json<Value>> {
    let mut out = Map::new();
    let mut skipped = vec![];
    for d in c.hub.gateway.load_defs().await? {
        let hole = |k: &String| (k.clone(), format!("${{{}}}", k.to_uppercase().replace(|c: char| !c.is_ascii_alphanumeric(), "_")));
        let env: BTreeMap<String, String> = d.config.env.clone().into_iter().chain(d.secrets.env.keys().map(hole)).collect();
        let headers: BTreeMap<String, String> = d.config.headers.clone().into_iter().chain(d.secrets.headers.keys().map(hole)).collect();
        let mut v = match d.kind {
            Kind::Stdio => json!({"command": d.config.command, "args": d.config.args, "env": env}),
            Kind::Http => json!({"type": "http", "url": d.config.url, "headers": headers}),
            Kind::Sse => json!({"type": "sse", "url": d.config.url, "headers": headers}),
            Kind::Native => continue,
            Kind::Rest => {
                // REST adapters live in the hub; other clients cannot run them.
                skipped.push(d.name);
                continue;
            }
        };
        if !d.enabled {
            v["disabled"] = json!(true);
        }
        for (name, url) in &d.config.services {
            v["url"] = json!(url);
            out.insert(format!("{}-{name}", d.slug), v.clone());
        }
        if d.config.services.is_empty() {
            out.insert(d.slug, v);
        }
    }
    Ok(Json(json!({"file": {"mcpServers": out}, "skipped": skipped})))
}

// ---- tools ----

async fn tools(c: Ctx) -> Json<Value> {
    let t = c.hub.gateway.table.load();
    let v: Vec<Value> = t
        .servers
        .values()
        .filter(|e| e.up.def.kind != Kind::Native || e.up.def.enabled)
        .flat_map(|e| {
            e.tools.iter().map(|t| {
                json!({
                    "server_id": e.up.def.id, "server": e.up.def.name, "slug": e.up.def.slug, "server_enabled": e.up.def.enabled,
                    "name": t.tool.name, "title": t.tool.title, "description": t.tool.description, "input_schema": t.tool.input_schema,
                    // What the server claims. Shown as a hint; it never grants anything.
                    "annotations": t.tool.annotations, "enabled": t.enabled, "read_only": t.read_only,
                })
            })
        })
        .collect();
    Json(json!(v))
}
#[derive(Deserialize, JsonSchema)]
struct EditTools {
    tools: Vec<ToolRef>,
    enabled: Option<bool>,
    /// Confirms that these tools only read. Read-only access is limited to confirmed tools. Administrators only.
    read_only: Option<bool>,
}
#[derive(Deserialize, JsonSchema)]
struct ToolRef {
    server_id: String,
    name: String,
}
async fn edit_tools(c: Ctx, Body(b): Body<EditTools>) -> ApiResult<Response> {
    if b.read_only.is_some() && !c.admin() {
        return Err(ApiError::forbidden("Only administrators confirm tools as read-only"));
    }
    if b.read_only.is_some() && b.tools.iter().any(|t| crate::native::Manager::of_server(&t.server_id).is_some()) {
        return Err(ApiError::bad("The hub knows itself which tools of its own managers only read"));
    }
    let mut tx = crate::db::write(&c.hub.db).await?;
    for t in &b.tools {
        sqlx::query("UPDATE tools SET enabled=coalesce(?,enabled),read_only=coalesce(?,read_only) WHERE server_id=? AND name=?")
            .bind(b.enabled)
            .bind(b.read_only)
            .bind(&t.server_id)
            .bind(&t.name)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    c.hub.gateway.reload().await?;
    let names: Vec<&str> = b.tools.iter().map(|t| t.name.as_str()).take(20).collect();
    let mut what = String::new();
    if let Some(e) = b.enabled {
        what += if e { "enabled " } else { "disabled " };
    }
    if let Some(r) = b.read_only {
        what += if r { "confirmed read-only " } else { "cleared read-only " };
    }
    Ok(audited(format!("{what}{} tools: {}", b.tools.len(), names.join(", ")), json!({"ok": true})))
}

// ---- playground ----

/// The playground goes through an endpoint like any client, with the signed-in user's own rights.
async fn endpoint(c: &Ctx, group_id: &str) -> ApiResult<crate::gateway::Access> {
    let slug: String = sqlx::query_scalar("SELECT slug FROM groups WHERE id=?")
        .bind(group_id)
        .fetch_optional(&c.hub.db)
        .await?
        .ok_or_else(|| ApiError::not_found("Endpoint"))?;
    c.hub.gateway.access(c.hub.auth.session_principal(&c.user).await?, &slug).map_err(ApiError::forbidden)
}
async fn playground(c: Ctx, Path(group_id): Path<String>) -> ApiResult<Json<Value>> {
    let a = endpoint(&c, &group_id).await?;
    let g = &c.hub.gateway;
    Ok(Json(
        json!({"tools": g.list_tools(&a), "prompts": g.list_prompts(&a), "resources": g.list_resources(&a), "templates": g.list_templates(&a), "read_only": a.read_only}),
    ))
}
#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum RunKind {
    Tool,
    Prompt,
    Resource,
}
#[derive(Deserialize, JsonSchema)]
struct Run {
    kind: RunKind,
    /// A tool or prompt name, or a resource address.
    name: String,
    #[serde(default)]
    arguments: Map<String, Value>,
}
async fn run(c: Ctx, Path(group_id): Path<String>, Body(b): Body<Run>) -> ApiResult<Response> {
    let a = endpoint(&c, &group_id).await?;
    let ct = tokio_util::sync::CancellationToken::new();
    // Closing the page or pressing Cancel drops this future, which cancels the call upstream.
    let _cancel = ct.clone().drop_guard();
    let ctx = CallContext { ct, session: Some(format!("playground-{}", &c.user.id_hash[..12])), client: Some("HKMCP Playground".into()), progress: None };
    let started = std::time::Instant::now();
    let g = &c.hub.gateway;
    // Servers may answer with a result or with a request for more input. Both are shown as they are.
    macro_rules! shown {
        ($t:ident, $call:expr) => {
            $call.await.map(|r| match r {
                rmcp::model::$t::Complete(r) => serde_json::to_value(r),
                rmcp::model::$t::InputRequired(r) => serde_json::to_value(r),
                _ => Ok(Value::Null),
            })
        };
    }
    let r = match b.kind {
        RunKind::Tool => shown!(CallToolResponse, g.call_tool(&a, CallToolRequestParams::new(b.name.clone()).with_arguments(b.arguments), ctx)),
        RunKind::Prompt => shown!(GetPromptResponse, g.get_prompt(&a, GetPromptRequestParams::new(b.name.clone()).with_arguments(b.arguments), ctx)),
        RunKind::Resource => shown!(ReadResourceResponse, g.read_resource(&a, ReadResourceRequestParams::new(b.name.clone()), ctx)),
    };
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    let v = match r {
        Ok(v) => json!({"ok": true, "result": v?, "duration_ms": ms}),
        Err(e) => json!({"ok": false, "error": {"code": e.code.0, "message": e.message, "data": e.data}, "duration_ms": ms}),
    };
    Ok(audited(b.name, v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_common_formats() {
        let (k, c, s, on) =
            from_mcp_json("a", &json!({"command": "npx", "args": ["-y", "x@1.0.0"], "env": {"API_KEY": "v", "MODE": "m"}, "disabled": true})).unwrap();
        assert_eq!((k, c.args.len(), c.env.len(), s.env.len(), on), (Kind::Stdio, 2, 1, 1, false));
        assert_eq!(from_mcp_json("a", &json!({"url": "https://x/sse"})).unwrap().0, Kind::Sse);
        assert_eq!(from_mcp_json("a", &json!({"type": "http", "url": "https://x/mcp", "headers": {"Authorization": "Bearer x"}})).unwrap().2.headers.len(), 1);
        assert!(from_mcp_json("a", &json!({})).is_err());
    }

    #[test]
    fn null_keeps_a_secret() {
        let old = Secrets { env: [("A".to_string(), "1".to_string()), ("B".to_string(), "2".to_string())].into(), ..Default::default() };
        let p = SecretsPatch { env: [("A".to_string(), None)].into(), ..Default::default() };
        let n = p.apply(&old).unwrap();
        assert_eq!((n.env.len(), n.env["A"].as_str()), (1, "1"));
        assert!(SecretsPatch { env: [("Z".to_string(), None)].into(), ..Default::default() }.apply(&old).is_err());
    }
}
