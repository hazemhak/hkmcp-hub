//! The marketplace: browsing the local catalog, installing, and updating installed servers.
use super::*;
use crate::{
    gateway::{
        Event,
        store::{self, NewServer},
    },
    marketplace::{self, install, sync},
    settings::now_ms,
};
use axum::extract::{Path, Query};
use serde::Deserialize;
use sqlx::{AssertSqlSafe, QueryBuilder, Sqlite};
use std::collections::BTreeMap;

pub(super) fn routes(a: &mut Api) {
    a.tag = "marketplace";
    a.get("/marketplace", VIEWER, "Search the catalog", search);
    a.get("/marketplace/facets", VIEWER, "Counts per category, registry and package type", facets);
    a.get("/marketplace/entry", VIEWER, "One catalog entry with its install options", entry);
    a.get("/marketplace/versions", VIEWER, "Published versions of an entry", versions);
    a.post::<Favorite, _, _>("/marketplace/favorite", VIEWER, "", "Mark or unmark a favorite", favorite);
    a.post::<Lookup, _, _>("/marketplace/lookup", OPERATOR, "", "Find a PyPI package by its exact name", lookup);
    a.post::<Install, _, _>("/marketplace/preview", ADMIN, "", "Show exactly what an installation would run", preview);
    a.post::<Install, _, _>("/marketplace/install", ADMIN, "marketplace.install", "Install an approved entry", do_install);
    a.get("/registries", VIEWER, "Catalog sources and their sync state", registries);
    a.post::<NewRegistry, _, _>("/registries", ADMIN, "registry.create", "Add a registry", add_registry);
    a.write::<EditRegistry, _, _>(Method::PATCH, "/registries/{id}", ADMIN, "registry.update", "Change a registry", edit_registry);
    a.delete("/registries/{id}", ADMIN, "registry.delete", "Remove a registry and its catalog", delete_registry);
    a.post::<SyncOptions, _, _>("/registries/{id}/sync", OPERATOR, "registry.sync", "Sync a registry now", sync_now);
    a.tag = "updates";
    a.get("/updates", VIEWER, "Installed servers with a newer version", updates);
    a.post::<(), _, _>("/updates/{server_id}/preview", ADMIN, "", "Show what an update would change", update_preview);
    a.post::<Approve, _, _>(
        "/updates/{server_id}/apply",
        ADMIN,
        "server.upgrade",
        "Update a server. Returns to the old version when the new one does not start",
        update_apply,
    );
}

#[derive(Deserialize)]
#[serde(default)]
struct Search {
    q: String,
    category: String,
    registry: String,
    package: String,
    transport: String,
    status: String,
    favorites: bool,
    installed: bool,
    installable: bool,
    no_auth: bool,
    duplicates: bool,
    sort: String,
    page: u32,
    size: u32,
}
impl Default for Search {
    fn default() -> Self {
        Self {
            q: String::new(),
            category: String::new(),
            registry: String::new(),
            package: String::new(),
            transport: String::new(),
            status: String::new(),
            favorites: false,
            installed: false,
            installable: false,
            no_auth: false,
            duplicates: false,
            sort: String::new(),
            page: 0,
            size: 24,
        }
    }
}

/// Turns what a person typed into an FTS5 query. Every word becomes a quoted prefix, so nothing
/// they type can be read as query syntax.
fn fts(q: &str) -> Option<String> {
    let words: Vec<String> = q.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).take(12).map(|w| format!("\"{w}\"*")).collect();
    (!words.is_empty()).then(|| words.join(" "))
}

fn filter(b: &mut QueryBuilder<Sqlite>, f: &Search, user: &str) {
    b.push(" FROM catalog c JOIN registries r ON r.id=c.registry_id AND r.enabled=1");
    let words = fts(&f.q);
    if words.is_some() {
        b.push(" JOIN catalog_fts x ON x.rowid=c.id");
    }
    b.push(" WHERE 1=1");
    if let Some(w) = words {
        b.push(" AND catalog_fts MATCH ").push_bind(w);
    }
    if f.status.is_empty() {
        b.push(" AND c.status='active'");
    } else if f.status != "any" {
        b.push(" AND c.status=").push_bind(f.status.clone());
    }
    for (col, v) in [("c.category", &f.category), ("c.registry_id", &f.registry)] {
        if !v.is_empty() {
            b.push(format!(" AND {col}=")).push_bind(v.clone());
        }
    }
    for (col, v) in [("c.packages", &f.package), ("c.transports", &f.transport)] {
        if !v.is_empty() {
            b.push(format!(" AND instr(','||{col}||',',")).push_bind(format!(",{v},")).push(")>0");
        }
    }
    if f.installable {
        b.push(" AND c.installable=1");
    }
    if f.no_auth {
        b.push(" AND c.needs_auth=0");
    }
    if f.favorites {
        b.push(" AND EXISTS(SELECT 1 FROM favorites f WHERE f.registry_id=c.registry_id AND f.name=c.name AND f.user_id=")
            .push_bind(user.to_string())
            .push(")");
    }
    if f.installed {
        b.push(" AND EXISTS(SELECT 1 FROM servers s WHERE s.registry_id=c.registry_id AND s.registry_name=c.name)");
    }
    if !f.duplicates && f.registry.is_empty() {
        // The same package from a secondary catalog is hidden while the official registry has it.
        b.push(" AND (c.registry_id='official' OR NOT EXISTS(SELECT 1 FROM catalog d WHERE d.dedupe_key=c.dedupe_key AND d.registry_id='official' AND d.status='active'))");
    }
}

#[derive(sqlx::FromRow, serde::Serialize)]
struct Card {
    registry_id: String,
    registry: String,
    name: String,
    title: String,
    description: String,
    publisher: String,
    version: String,
    status: String,
    category: String,
    transports: String,
    packages: String,
    needs_auth: bool,
    installable: bool,
    icon: Option<String>,
    repo_url: Option<String>,
    published_at: Option<String>,
    updated_at: Option<String>,
    favorite: bool,
    installed_version: Option<String>,
    installed_id: Option<String>,
}
const CARD: &str = "SELECT c.registry_id,r.name AS registry,c.name,c.title,c.description,c.publisher,c.version,c.status,c.category,c.transports,c.packages,c.needs_auth,c.installable,c.icon,c.repo_url,c.published_at,c.updated_at,
  (SELECT installed_version FROM servers s WHERE s.registry_id=c.registry_id AND s.registry_name=c.name LIMIT 1) AS installed_version,
  (SELECT id FROM servers s WHERE s.registry_id=c.registry_id AND s.registry_name=c.name LIMIT 1) AS installed_id,
  EXISTS(SELECT 1 FROM favorites f WHERE f.registry_id=c.registry_id AND f.name=c.name AND f.user_id=";

fn card(c: Card) -> Value {
    let split = |s: &str| s.split(',').filter(|x| !x.is_empty()).map(String::from).collect::<Vec<_>>();
    let (t, p) = (split(&c.transports), split(&c.packages));
    let mut v = json!(c);
    v["transports"] = json!(t);
    v["packages"] = json!(p);
    v
}

async fn search(c: Ctx, Query(f): Query<Search>) -> ApiResult<Json<Value>> {
    let mut n = QueryBuilder::new("SELECT count(*)");
    filter(&mut n, &f, &c.user.user_id);
    let total: i64 = n.build_query_scalar().fetch_one(&c.hub.db).await?;
    let mut b = QueryBuilder::new(CARD);
    b.push_bind(c.user.user_id.clone()).push(") AS favorite");
    filter(&mut b, &f, &c.user.user_id);
    let order = match f.sort.as_str() {
        "name" => "c.title COLLATE NOCASE",
        "newest" => "c.published_at DESC",
        "updated" => "c.updated_at DESC",
        // Title and name matches count for more than words in a description.
        _ if fts(&f.q).is_some() => "bm25(catalog_fts,10.0,5.0,1.0,3.0)",
        _ => "c.updated_at DESC",
    };
    let size = f.size.clamp(1, 100);
    b.push(format!(" ORDER BY {order}, c.id LIMIT {size} OFFSET {}", u64::from(f.page) * u64::from(size)));
    let rows: Vec<Card> = b.build_query_as().fetch_all(&c.hub.db).await?;
    Ok(Json(json!({"total": total, "page": f.page, "size": size, "items": rows.into_iter().map(card).collect::<Vec<_>>()})))
}

async fn facets(c: Ctx) -> ApiResult<Json<Value>> {
    let on = "FROM catalog c JOIN registries r ON r.id=c.registry_id AND r.enabled=1 WHERE c.status='active'";
    let cats: Vec<(String, i64)> = sqlx::query_as(AssertSqlSafe(format!("SELECT c.category,count(*) {on} GROUP BY 1"))).fetch_all(&c.hub.db).await?;
    let regs: Vec<(String, String, i64)> = sqlx::query_as(AssertSqlSafe(format!("SELECT r.id,r.name,count(*) {on} GROUP BY 1,2"))).fetch_all(&c.hub.db).await?;
    let packs: Vec<(String, i64)> = sqlx::query_as(AssertSqlSafe(format!("SELECT c.packages,count(*) {on} GROUP BY 1"))).fetch_all(&c.hub.db).await?;
    let mut kinds: BTreeMap<String, i64> = BTreeMap::new();
    for (p, n) in packs {
        for k in p.split(',').filter(|k| !k.is_empty()) {
            *kinds.entry(k.into()).or_default() += n;
        }
    }
    let cats: BTreeMap<_, _> = cats.into_iter().collect();
    Ok(Json(json!({
        "categories": marketplace::category_names().iter().map(|k| json!({"id": k, "count": cats.get(*k).unwrap_or(&0)})).collect::<Vec<_>>(),
        "registries": regs.iter().map(|r| json!({"id": r.0, "name": r.1, "count": r.2})).collect::<Vec<_>>(),
        "packages": kinds.iter().map(|(k, n)| json!({"id": k, "count": n})).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
struct Key {
    registry: String,
    name: String,
    #[serde(default)]
    version: String,
}

/// Reads a specific published version straight from the registry it came from.
async fn published(hub: &Hub, k: &Key, path: &str) -> ApiResult<Value> {
    let r: sync::Registry = sqlx::query_as("SELECT * FROM registries WHERE id=?")
        .bind(&k.registry)
        .fetch_optional(&hub.db)
        .await?
        .ok_or_else(|| ApiError::not_found("Registry"))?;
    if r.kind != "mcp" {
        return Err(ApiError::bad("This catalog only lists the latest version"));
    }
    let enc = |s: &str| percent_encoding::utf8_percent_encode(s, percent_encoding::NON_ALPHANUMERIC).to_string();
    let base = r.url.trim_end_matches('/').trim_end_matches("/v0.1/servers");
    let url = url::Url::parse(&format!("{base}/v0.1/servers/{}/versions{path}", enc(&k.name))).map_err(ApiError::internal)?;
    let body = sync::get(hub, &sync::http(&r, hub)?, &r, url).await.map_err(|e| ApiError::upstream(e.to_string()))?;
    serde_json::from_slice(&body).map_err(|_| ApiError::upstream("The registry sent an unexpected answer"))
}
async fn load(hub: &Hub, k: &Key) -> ApiResult<Value> {
    let cached = install::entry(hub, &k.registry, &k.name).await?;
    if k.version.is_empty() || cached["version"] == k.version.as_str() {
        return Ok(cached);
    }
    let enc = percent_encoding::utf8_percent_encode(&k.version, percent_encoding::NON_ALPHANUMERIC).to_string();
    let v = published(hub, k, &format!("/{enc}")).await?;
    if v["_meta"][marketplace::OFFICIAL_META]["status"] == "deleted" {
        return Err(ApiError::conflict("The publisher deleted this version"));
    }
    if v["server"]["name"] != k.name.as_str() {
        return Err(ApiError::upstream("The registry answered with another entry"));
    }
    Ok(v["server"].clone())
}

async fn entry(c: Ctx, Query(k): Query<Key>) -> ApiResult<Json<Value>> {
    let server = load(&c.hub, &k).await?;
    let mut b = QueryBuilder::new(CARD);
    b.push_bind(c.user.user_id.clone())
        .push(") AS favorite FROM catalog c JOIN registries r ON r.id=c.registry_id WHERE c.registry_id=")
        .push_bind(k.registry.clone())
        .push(" AND c.name=")
        .push_bind(k.name.clone());
    let row: Card = b.build_query_as().fetch_one(&c.hub.db).await?;
    // Tool names are only known once somebody ran the server, or when the catalog lists them.
    let tools: Vec<String> = match &row.installed_id {
        Some(id) => sqlx::query_scalar("SELECT name FROM tools WHERE server_id=? ORDER BY name").bind(id).fetch_all(&c.hub.db).await?,
        None => server["_tools"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(String::from)).collect(),
    };
    let mut v = card(row);
    v["platforms"] = json!(marketplace::platforms(&server));
    v["choices"] = json!(install::choices(&server));
    v["website"] = server["websiteUrl"].clone();
    v["tools"] = json!(tools);
    v["shown_version"] = server["version"].clone();
    v["server"] = server;
    Ok(Json(v))
}
async fn versions(c: Ctx, Query(k): Query<Key>) -> ApiResult<Json<Value>> {
    let v = published(&c.hub, &k, "").await?;
    let list: Vec<Value> = v["servers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|s| {
            let m = &s["_meta"][marketplace::OFFICIAL_META];
            json!({"version": s["server"]["version"], "status": m["status"], "published_at": m["publishedAt"], "latest": m["isLatest"]})
        })
        .collect();
    Ok(Json(json!(list)))
}

#[derive(Deserialize, JsonSchema)]
struct Favorite {
    registry: String,
    name: String,
    favorite: bool,
}
async fn favorite(c: Ctx, Body(b): Body<Favorite>) -> ApiResult<Json<Value>> {
    let q = if b.favorite {
        "INSERT OR IGNORE INTO favorites(user_id,registry_id,name) VALUES(?,?,?)"
    } else {
        "DELETE FROM favorites WHERE user_id=? AND registry_id=? AND name=?"
    };
    sqlx::query(q).bind(&c.user.user_id).bind(&b.registry).bind(&b.name).execute(&c.hub.db).await?;
    Ok(done())
}

#[derive(Deserialize, JsonSchema)]
struct Lookup {
    name: String,
}
async fn lookup(c: Ctx, Body(b): Body<Lookup>) -> ApiResult<Json<Value>> {
    let on: bool = sqlx::query_scalar("SELECT enabled FROM registries WHERE id='pypi'").fetch_one(&c.hub.db).await?;
    if !on {
        return Err(ApiError::conflict("Turn on the PyPI source first"));
    }
    let e = sync::lookup_pypi(&c.hub, b.name.trim()).await.map_err(|e| ApiError::upstream(e.to_string()))?;
    Ok(Json(json!({"registry": "pypi", "name": e.name})))
}

#[derive(Deserialize, JsonSchema)]
struct Install {
    registry: String,
    name: String,
    /// Empty for the latest version.
    #[serde(default)]
    version: String,
    /// Which of the entry's install options to use.
    option: usize,
    /// Answers to the option's fields, by field id.
    #[serde(default)]
    values: BTreeMap<String, String>,
    /// Name to show in the dashboard.
    #[serde(default)]
    label: String,
    #[serde(default)]
    slug: Option<String>,
    /// The approval code from the preview. Needed to install.
    #[serde(default)]
    approval: String,
}
async fn ready(c: &Ctx, b: &Install) -> ApiResult<(install::Ready, Value)> {
    let server = load(&c.hub, &Key { registry: b.registry.clone(), name: b.name.clone(), version: b.version.clone() }).await?;
    let r = install::prepare(&c.hub, &server, b.option, &b.values).await.map_err(|e| ApiError::bad(e.to_string()))?;
    Ok((r, server))
}
async fn preview(c: Ctx, Body(b): Body<Install>) -> ApiResult<Json<Value>> {
    Ok(Json(json!(ready(&c, &b).await?.0.preview)))
}
async fn do_install(c: Ctx, Body(b): Body<Install>) -> ApiResult<Response> {
    let (r, server) = ready(&c, &b).await?;
    if let Some(p) = r.preview.problems.first() {
        return Err(ApiError::conflict(p.clone()));
    }
    if !crypto::ct_eq(&b.approval, &r.preview.approval) {
        return Err(ApiError::conflict("What would be installed is not what was approved. Review it again."));
    }
    let title = server["title"].as_str().unwrap_or_else(|| b.name.rsplit('/').next().unwrap_or(&b.name));
    let label = if b.label.trim().is_empty() { title.chars().take(80).collect() } else { b.label.clone() };
    let what = r.preview.command.clone().or(r.preview.url.clone()).unwrap_or_default();
    let new = NewServer {
        name: label.clone(),
        slug: b.slug,
        description: server["description"].as_str().unwrap_or("").into(),
        kind: r.kind,
        config: r.config,
        secrets: r.secrets,
        enabled: true,
        source: Some((b.registry, b.name, server["version"].as_str().unwrap_or("").into())),
        approved_by: c.user.username.clone(),
    };
    let id = store::insert(&c.hub, new).await?;
    c.hub.gateway.reload().await?;
    Ok(audited(format!("{label}: {what}"), json!({"id": id})))
}

async fn registries(c: Ctx) -> ApiResult<Json<Value>> {
    #[derive(sqlx::FromRow, serde::Serialize)]
    struct Row {
        id: String,
        name: String,
        kind: String,
        url: String,
        enabled: bool,
        builtin: bool,
        allow_lan: bool,
        has_auth: bool,
        syncing_since: Option<String>,
        synced_until: Option<String>,
        last_sync_at: Option<i64>,
        last_ok_at: Option<i64>,
        last_error: Option<String>,
        failures: i64,
        entries: i64,
    }
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id,name,kind,url,enabled,builtin,allow_lan,auth IS NOT NULL AS has_auth,pass_started AS syncing_since,synced_until,last_sync_at,last_ok_at,last_error,failures,
         (SELECT count(*) FROM catalog c WHERE c.registry_id=r.id) AS entries FROM registries r ORDER BY builtin DESC, rowid",
    )
    .fetch_all(&c.hub.db)
    .await?;
    let progress = c.hub.market.progress.lock().unwrap().clone();
    let s = c.hub.settings.load();
    Ok(Json(json!({"items": rows, "progress": progress, "auto_sync": s.marketplace.auto_sync, "interval_minutes": s.marketplace.interval_minutes})))
}

#[derive(Deserialize, JsonSchema)]
struct NewRegistry {
    name: String,
    /// Address of a registry that speaks the MCP Registry API.
    url: String,
    /// Value of the Authorization header, such as "Bearer abc".
    #[serde(default)]
    authorization: String,
    #[serde(default)]
    allow_lan: bool,
}
fn check_registry(hub: &Hub, url: &str, allow_lan: bool) -> ApiResult<()> {
    let u = url::Url::parse(url).map_err(|_| ApiError::bad("That is not a web address"))?;
    crate::net::ssrf::Policy { allow_lan, lan: hub.settings.load().lan_allowlist() }.check_url(&u).map_err(|e| ApiError::bad(e.to_string()))
}
fn seal_auth(hub: &Hub, id: &str, auth: &str) -> ApiResult<Option<Vec<u8>>> {
    if auth.trim().is_empty() {
        return Ok(None);
    }
    if header::HeaderValue::from_str(auth.trim()).is_err() {
        return Err(ApiError::bad("The authorization value has characters that are not allowed"));
    }
    Ok(Some(hub.key.seal(&format!("registry:{id}"), auth.trim().as_bytes())?))
}
async fn add_registry(c: Ctx, Body(b): Body<NewRegistry>) -> ApiResult<Response> {
    if b.name.trim().is_empty() || b.name.len() > 80 {
        return Err(ApiError::bad("The name must have 1 to 80 characters"));
    }
    check_registry(&c.hub, &b.url, b.allow_lan)?;
    let id = crypto::new_id();
    sqlx::query("INSERT INTO registries(id,name,kind,url,auth,allow_lan) VALUES(?,?,'mcp',?,?,?)")
        .bind(&id)
        .bind(b.name.trim())
        .bind(b.url.trim())
        .bind(seal_auth(&c.hub, &id, &b.authorization)?)
        .bind(b.allow_lan)
        .execute(&c.hub.db)
        .await?;
    request_sync(&c.hub, &id);
    Ok(audited(format!("{} ({})", b.name, b.url), json!({"id": id})))
}
#[derive(Deserialize, JsonSchema)]
struct EditRegistry {
    name: Option<String>,
    url: Option<String>,
    enabled: Option<bool>,
    allow_lan: Option<bool>,
    /// A new Authorization header value. An empty string removes it.
    authorization: Option<String>,
}
async fn edit_registry(c: Ctx, Path(id): Path<String>, Body(b): Body<EditRegistry>) -> ApiResult<Response> {
    let (builtin, url, lan, name, kind): (bool, String, bool, String, String) =
        sqlx::query_as("SELECT builtin,url,allow_lan,name,kind FROM registries WHERE id=?")
            .bind(&id)
            .fetch_optional(&c.hub.db)
            .await?
            .ok_or_else(|| ApiError::not_found("Registry"))?;
    if builtin && b.name.is_some() {
        return Err(ApiError::bad("Built-in sources keep their name"));
    }
    let new_url = b.url.clone().unwrap_or_else(|| url.clone());
    let moved = new_url != url;
    if moved || b.allow_lan.is_some() {
        check_registry(&c.hub, &new_url, b.allow_lan.unwrap_or(lan))?;
    }
    if moved && kind == "pypi" {
        return Err(ApiError::bad("The PyPI address cannot be changed"));
    }
    let mut tx = crate::db::write(&c.hub.db).await?;
    sqlx::query("UPDATE registries SET name=coalesce(?,name),url=?,enabled=coalesce(?,enabled),allow_lan=coalesce(?,allow_lan) WHERE id=?")
        .bind(&b.name)
        .bind(&new_url)
        .bind(b.enabled)
        .bind(b.allow_lan)
        .bind(&id)
        .execute(&mut *tx)
        .await?;
    if moved {
        // Another address is another catalog, and must not receive the old one's credential.
        sqlx::query("UPDATE registries SET cursor=NULL,pass_since=NULL,pass_started=NULL,synced_until=NULL,auth=NULL,failures=0 WHERE id=?")
            .bind(&id)
            .execute(&mut *tx)
            .await?;
    }
    if let Some(a) = &b.authorization {
        sqlx::query("UPDATE registries SET auth=? WHERE id=?").bind(seal_auth(&c.hub, &id, a)?).bind(&id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    if b.enabled == Some(true) || moved {
        request_sync(&c.hub, &id);
    }
    Ok(audited(name, json!({"ok": true})))
}
async fn delete_registry(c: Ctx, Path(id): Path<String>) -> ApiResult<Response> {
    let (builtin, name): (bool, String) = sqlx::query_as("SELECT builtin,name FROM registries WHERE id=?")
        .bind(&id)
        .fetch_optional(&c.hub.db)
        .await?
        .ok_or_else(|| ApiError::not_found("Registry"))?;
    if builtin {
        return Err(ApiError::conflict("Built-in sources can be turned off, not deleted"));
    }
    sqlx::query("DELETE FROM registries WHERE id=?").bind(&id).execute(&c.hub.db).await?;
    Ok(audited(name, json!({"ok": true})))
}
fn request_sync(hub: &Hub, id: &str) {
    hub.market.requested.lock().unwrap().push(id.into());
    hub.market.wake.iter().for_each(|w| w.notify_one());
}
#[derive(Deserialize, JsonSchema)]
struct SyncOptions {
    /// Read the whole catalog again instead of only the changes.
    #[serde(default)]
    full: bool,
}
async fn sync_now(c: Ctx, Path(id): Path<String>, Body(b): Body<SyncOptions>) -> ApiResult<Json<Value>> {
    let on: bool = sqlx::query_scalar("SELECT enabled FROM registries WHERE id=?")
        .bind(&id)
        .fetch_optional(&c.hub.db)
        .await?
        .ok_or_else(|| ApiError::not_found("Registry"))?;
    if !on {
        return Err(ApiError::conflict("Turn this source on first"));
    }
    if b.full {
        sqlx::query("UPDATE registries SET cursor=NULL,pass_since=NULL,pass_started=NULL,synced_until=NULL WHERE id=?").bind(&id).execute(&c.hub.db).await?;
    }
    request_sync(&c.hub, &id);
    let _ = c.hub.events.send(Event::Marketplace);
    Ok(Json(json!({"ok": true, "requested_at": now_ms()})))
}

async fn updates(c: Ctx) -> ApiResult<Json<Value>> {
    let u = install::updates(&c.hub).await?;
    Ok(Json(json!(
        u.iter()
            .map(|u| json!({"server_id": u.server_id, "server": u.server_name, "registry": u.registry_id, "name": u.registry_name, "installed": u.installed, "latest": u.latest}))
            .collect::<Vec<_>>()
    )))
}
async fn update_preview(c: Ctx, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let (r, u) = install::prepare_upgrade(&c.hub, &id).await?;
    let now = c
        .hub
        .gateway
        .server(&id)
        .map(|e| if e.up.def.config.command.is_empty() { e.up.def.config.url.clone() } else { install::command_line(&e.up.def.config) });
    Ok(Json(json!({"preview": r.preview, "installed": u.installed, "latest": u.latest, "current_command": now})))
}
#[derive(Deserialize, JsonSchema)]
struct Approve {
    /// The approval code from the preview.
    approval: String,
}
async fn update_apply(c: Ctx, Path(id): Path<String>, Body(b): Body<Approve>) -> ApiResult<Response> {
    let (r, u) = install::prepare_upgrade(&c.hub, &id).await?;
    if !crypto::ct_eq(&b.approval, &r.preview.approval) {
        return Err(ApiError::conflict("What would be installed is not what was approved. Review it again."));
    }
    let n = install::upgrade(&c.hub, &id, r, &u.latest, &c.user.username).await?;
    let _ = c.hub.events.send(Event::Marketplace);
    Ok(audited(format!("{} from {} to {}", u.server_name, u.installed, u.latest), json!({"tools": n, "version": u.latest})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_words_are_quoted() {
        assert_eq!(fts("git\" OR hub*").as_deref(), Some("\"git\"* \"OR\"* \"hub\"*"));
        assert_eq!(fts(" -- ").as_deref(), None);
    }
}
