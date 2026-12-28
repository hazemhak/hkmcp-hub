//! Saving server definitions. Every change is validated here, whoever asks for it.
use super::config::{Kind, Secrets, ServerConfig, slugify, validate};
use crate::{
    app::Hub,
    crypto,
    error::{ApiError, ApiResult},
    settings::now_ms,
};
use serde::{Deserialize, Serialize};

pub struct NewServer {
    pub name: String,
    pub slug: Option<String>,
    pub description: String,
    pub kind: Kind,
    pub config: ServerConfig,
    pub secrets: Secrets,
    pub enabled: bool,
    /// Registry id, entry name and version.
    pub source: Option<(String, String, String)>,
    pub approved_by: String,
}

/// What a rollback returns to.
#[derive(Serialize, Deserialize)]
struct Previous {
    kind: Kind,
    config: ServerConfig,
    installed_version: Option<String>,
}

fn check_name(name: &str) -> ApiResult<()> {
    if name.trim().is_empty() || name.chars().count() > 80 {
        return Err(ApiError::bad("The name must have 1 to 80 characters"));
    }
    Ok(())
}
fn check(hub: &Hub, kind: Kind, c: &ServerConfig, s: &Secrets) -> ApiResult<()> {
    validate(kind, c, s, &hub.settings.load()).map_err(|e| ApiError::bad(e.to_string()))
}
fn seal(hub: &Hub, id: &str, s: &Secrets) -> ApiResult<Option<Vec<u8>>> {
    if s.is_empty() {
        return Ok(None);
    }
    Ok(Some(hub.key.seal(&format!("server:{id}"), &serde_json::to_vec(s)?)?))
}

pub async fn insert(hub: &Hub, n: NewServer) -> ApiResult<String> {
    check_name(&n.name)?;
    check(hub, n.kind, &n.config, &n.secrets)?;
    let explicit = n.slug.as_deref().is_some_and(|s| !s.is_empty());
    let base = slugify(n.slug.as_deref().filter(|s| !s.is_empty()).unwrap_or(&n.name));
    // Names written in another script may leave nothing to build an identifier from.
    let base = if base.is_empty() { "server".to_string() } else { base };
    let id = crypto::new_id();
    let secrets = seal(hub, &id, &n.secrets)?;
    let config = serde_json::to_string(&n.config)?;
    let (rid, rname, version) = match n.source {
        Some((a, b, c)) => (Some(a), Some(b), Some(c)),
        None => (None, None, None),
    };
    for i in 1..100 {
        let slug = if i == 1 { base.clone() } else { format!("{base}-{i}") };
        let r = sqlx::query(
            "INSERT INTO servers(id,slug,name,description,kind,config,secrets,enabled,created_at,updated_at,registry_id,registry_name,installed_version,approved_by)
             VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        )
        .bind(&id)
        .bind(&slug)
        .bind(n.name.trim())
        .bind(&n.description)
        .bind(n.kind.as_str())
        .bind(&config)
        .bind(&secrets)
        .bind(n.enabled)
        .bind(now_ms())
        .bind(now_ms())
        .bind(&rid)
        .bind(&rname)
        .bind(&version)
        .bind(&n.approved_by)
        .execute(&hub.db)
        .await;
        match r {
            Err(sqlx::Error::Database(d)) if d.is_unique_violation() && !explicit => {}
            Err(e) => return Err(e.into()),
            Ok(_) => return Ok(id),
        }
    }
    Err(ApiError::conflict("Choose another identifier"))
}

pub async fn secrets(hub: &Hub, id: &str) -> ApiResult<Secrets> {
    let row: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT secrets FROM servers WHERE id=?").bind(id).fetch_optional(&hub.db).await?.ok_or_else(|| ApiError::not_found("Server"))?;
    match row {
        Some(b) => Ok(serde_json::from_slice(&hub.key.open(&format!("server:{id}"), &b)?)?),
        None => Ok(Secrets::default()),
    }
}

/// Replaces a server's connection settings and keeps the old ones for a rollback.
pub async fn update(hub: &Hub, id: &str, kind: Kind, config: &ServerConfig, secrets: &Secrets, version: Option<&str>, by: &str) -> ApiResult<()> {
    check(hub, kind, config, secrets)?;
    let (old_kind, old_config, old_version, old_secrets): (String, String, Option<String>, Option<Vec<u8>>) =
        sqlx::query_as("SELECT kind,config,installed_version,secrets FROM servers WHERE id=?")
            .bind(id)
            .fetch_optional(&hub.db)
            .await?
            .ok_or_else(|| ApiError::not_found("Server"))?;
    let old = Previous { kind: serde_json::from_value(old_kind.into())?, config: serde_json::from_str(&old_config)?, installed_version: old_version.clone() };
    let new_version = version.map(String::from).or(old_version);
    let same_address = old.config.url == config.url;
    if old.kind == kind && old.config == *config && old.installed_version == new_version && self::secrets(hub, id).await? == *secrets {
        return Ok(());
    }
    sqlx::query(
        // OAuth tokens belong to one address and must not follow the server to another.
        "UPDATE servers SET kind=?,config=?,secrets=?,installed_version=?,previous=?,previous_secrets=?,updated_at=?,approved_by=?,oauth=CASE WHEN ? THEN oauth END WHERE id=?",
    )
    .bind(kind.as_str())
    .bind(serde_json::to_string(config)?)
    .bind(seal(hub, id, secrets)?)
    .bind(new_version)
    .bind(serde_json::to_string(&old)?)
    .bind(old_secrets)
    .bind(now_ms())
    .bind(by)
    .bind(same_address)
    .bind(id)
    .execute(&hub.db)
    .await?;
    Ok(())
}

/// Swaps the current and previous settings, so a rollback can itself be undone.
pub async fn rollback(hub: &Hub, id: &str, by: &str) -> ApiResult<Option<String>> {
    let (prev, prev_secrets): (Option<String>, Option<Vec<u8>>) = sqlx::query_as("SELECT previous,previous_secrets FROM servers WHERE id=?")
        .bind(id)
        .fetch_optional(&hub.db)
        .await?
        .ok_or_else(|| ApiError::not_found("Server"))?;
    let prev: Previous = serde_json::from_str(&prev.ok_or_else(|| ApiError::conflict("There is no earlier configuration to return to"))?)?;
    let secrets = match prev_secrets {
        Some(b) => serde_json::from_slice(&hub.key.open(&format!("server:{id}"), &b)?)?,
        None => Secrets::default(),
    };
    // update() keeps the current version when it gets none, so an empty one must be passed on as such.
    update(hub, id, prev.kind, &prev.config, &secrets, Some(prev.installed_version.as_deref().unwrap_or("")), by).await?;
    Ok(prev.installed_version)
}
