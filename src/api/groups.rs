//! Groups: the MCP endpoints clients connect to.
use super::*;
use crate::settings::now_ms;
use axum::extract::Path;
use serde::{Deserialize, Serialize};

pub(super) fn routes(a: &mut Api) {
    a.tag = "groups";
    a.get("/groups", VIEWER, "List endpoints", list);
    a.post::<Save, _, _>("/groups", ADMIN, "group.create", "Create an endpoint", create);
    a.write::<Save, _, _>(Method::PUT, "/groups/{id}", ADMIN, "group.update", "Change an endpoint", update);
    a.delete("/groups/{id}", ADMIN, "group.delete", "Delete an endpoint", delete);
}

#[derive(Deserialize, JsonSchema)]
struct Save {
    /// The last part of the address: `home` gives /mcp/home. Empty only for the default endpoint.
    slug: String,
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default = "yes")]
    enabled: bool,
    /// Offer every enabled server. Servers listed below then only narrow their tools.
    #[serde(default)]
    include_all: bool,
    /// Offer only tools an administrator confirmed as read-only.
    #[serde(default)]
    read_only: bool,
    #[serde(default = "yes")]
    expose_resources: bool,
    #[serde(default = "yes")]
    expose_prompts: bool,
    /// Only listed users and administrators may use this endpoint.
    #[serde(default)]
    restrict_users: bool,
    #[serde(default)]
    rate_limit_per_min: u32,
    #[serde(default)]
    max_concurrency: u32,
    #[serde(default)]
    timeout_secs: u32,
    #[serde(default)]
    servers: Vec<Member>,
    #[serde(default)]
    users: Vec<UserAccess>,
}
fn yes() -> bool {
    true
}
#[derive(Deserialize, Serialize, JsonSchema)]
struct Member {
    server_id: String,
    /// Null offers every enabled tool.
    tools: Option<Vec<String>>,
}
#[derive(Deserialize, Serialize, JsonSchema)]
struct UserAccess {
    user_id: String,
    #[serde(default)]
    read_only: bool,
}

#[derive(sqlx::FromRow, Serialize)]
struct Row {
    id: String,
    slug: String,
    name: String,
    description: String,
    enabled: bool,
    include_all: bool,
    read_only: bool,
    expose_resources: bool,
    expose_prompts: bool,
    restrict_users: bool,
    rate_limit_per_min: i64,
    max_concurrency: i64,
    timeout_secs: i64,
    created_at: i64,
}

async fn list(c: Ctx) -> ApiResult<Json<Value>> {
    let rows: Vec<Row> = sqlx::query_as("SELECT * FROM groups ORDER BY slug").fetch_all(&c.hub.db).await?;
    let servers: Vec<(String, String, Option<String>)> = sqlx::query_as("SELECT group_id,server_id,tools FROM group_servers").fetch_all(&c.hub.db).await?;
    let users: Vec<(String, String, bool)> = sqlx::query_as("SELECT group_id,user_id,read_only FROM group_users").fetch_all(&c.hub.db).await?;
    let table = c.hub.gateway.table.load();
    let s = c.hub.settings.load();
    let base = format!("{}{}", c.info.url_for(&s.network, true), s.network.mcp_path);
    let me = c.hub.auth.session_principal(&c.user).await?;
    let mut out = vec![];
    for g in rows {
        let access = c.hub.gateway.access(me.clone(), &g.slug);
        // Others only learn about endpoints they can use.
        if !c.admin() && access.is_err() {
            continue;
        }
        let mut v = serde_json::to_value(&g)?;
        v["url"] = json!(if g.slug.is_empty() { base.clone() } else { format!("{base}/{}", g.slug) });
        v["tools"] = json!(table.groups.get(&g.slug).map_or(0, |x| x.tool_count()));
        v["my_tools"] = json!(access.map(|a| c.hub.gateway.list_tools(&a).len()).unwrap_or(0));
        v["servers"] = json!(
            servers
                .iter()
                .filter(|m| m.0 == g.id)
                .map(|m| Member { server_id: m.1.clone(), tools: m.2.as_deref().and_then(|t| serde_json::from_str(t).ok()) })
                .collect::<Vec<_>>()
        );
        if c.admin() {
            v["users"] = json!(users.iter().filter(|m| m.0 == g.id).map(|m| UserAccess { user_id: m.1.clone(), read_only: m.2 }).collect::<Vec<_>>());
        }
        out.push(v);
    }
    Ok(Json(json!(out)))
}

fn check(b: &Save, id: Option<&str>) -> ApiResult<()> {
    if b.name.trim().is_empty() || b.name.chars().count() > 80 {
        return Err(ApiError::bad("The name must have 1 to 80 characters"));
    }
    if id == Some("default") {
        if !b.slug.is_empty() {
            return Err(ApiError::bad("The default endpoint keeps its address"));
        }
        return Ok(());
    }
    let ok = (1..=40).contains(&b.slug.len())
        && b.slug.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !b.slug.starts_with('-')
        && !b.slug.ends_with('-');
    if ok { Ok(()) } else { Err(ApiError::bad("The address uses 1 to 40 lowercase letters, digits and dashes")) }
}

async fn write(c: &Ctx, id: &str, b: &Save, new: bool) -> ApiResult<()> {
    let mut tx = crate::db::write(&c.hub.db).await?;
    if new {
        sqlx::query("INSERT INTO groups(id,slug,name,created_at) VALUES(?,?,?,?)")
            .bind(id)
            .bind(&b.slug)
            .bind(&b.name)
            .bind(now_ms())
            .execute(&mut *tx)
            .await?;
    }
    let r = sqlx::query(
        "UPDATE groups SET slug=?,name=?,description=?,enabled=?,include_all=?,read_only=?,expose_resources=?,expose_prompts=?,restrict_users=?,rate_limit_per_min=?,max_concurrency=?,timeout_secs=? WHERE id=?",
    )
    .bind(&b.slug)
    .bind(b.name.trim())
    .bind(&b.description)
    .bind(b.enabled)
    .bind(b.include_all)
    .bind(b.read_only)
    .bind(b.expose_resources)
    .bind(b.expose_prompts)
    .bind(b.restrict_users)
    .bind(b.rate_limit_per_min)
    .bind(b.max_concurrency)
    .bind(b.timeout_secs)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::not_found("Endpoint"));
    }
    sqlx::query("DELETE FROM group_servers WHERE group_id=?").bind(id).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM group_users WHERE group_id=?").bind(id).execute(&mut *tx).await?;
    for m in &b.servers {
        let tools = m.tools.as_ref().map(serde_json::to_string).transpose()?;
        sqlx::query("INSERT INTO group_servers(group_id,server_id,tools) VALUES(?,?,?)").bind(id).bind(&m.server_id).bind(tools).execute(&mut *tx).await?;
    }
    for u in &b.users {
        sqlx::query("INSERT INTO group_users(group_id,user_id,read_only) VALUES(?,?,?)").bind(id).bind(&u.user_id).bind(u.read_only).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    c.hub.auth.invalidate();
    c.hub.gateway.reload().await?;
    Ok(())
}

async fn create(c: Ctx, Body(b): Body<Save>) -> ApiResult<Response> {
    check(&b, None)?;
    let id = crypto::new_id();
    write(&c, &id, &b, true).await?;
    Ok(audited(b.name, json!({"id": id})))
}
async fn update(c: Ctx, Path(id): Path<String>, Body(b): Body<Save>) -> ApiResult<Response> {
    check(&b, Some(&id))?;
    write(&c, &id, &b, false).await?;
    Ok(audited(b.name, json!({"ok": true})))
}
async fn delete(c: Ctx, Path(id): Path<String>) -> ApiResult<Response> {
    if id == "default" {
        return Err(ApiError::conflict("The default endpoint cannot be deleted. Turn it off instead."));
    }
    let name: String =
        sqlx::query_scalar("SELECT name FROM groups WHERE id=?").bind(&id).fetch_optional(&c.hub.db).await?.ok_or_else(|| ApiError::not_found("Endpoint"))?;
    // A key limited to only this endpoint must not turn into one without limits.
    let r = sqlx::query("DELETE FROM groups WHERE id=?").bind(&id).execute(&c.hub.db).await?;
    if r.rows_affected() > 0 {
        c.hub.auth.invalidate();
        c.hub.gateway.reload().await?;
    }
    Ok(audited(name, json!({"ok": true})))
}
