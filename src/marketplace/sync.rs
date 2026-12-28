//! Catalog synchronization. Each page is stored in one transaction with its checkpoint, so a
//! crash or lost connection resumes where it stopped.
use super::{Entry, OFFICIAL_META, Progress, from_docker, from_github, from_npm, from_pypi, normalize};
use crate::{
    app::Hub,
    bail,
    error::anyhow_lite::{Context, Result},
    gateway::Event,
    net::ssrf,
    settings::now_ms,
};
use serde_json::Value;
use sqlx::SqliteConnection;
use std::{sync::Arc, time::Duration};
use url::Url;

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Registry {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub url: String,
    pub auth: Option<Vec<u8>>,
    pub enabled: bool,
    pub allow_lan: bool,
    pub cursor: Option<String>,
    pub pass_since: Option<String>,
    pub pass_started: Option<String>,
    pub synced_until: Option<String>,
    pub last_sync_at: Option<i64>,
    pub last_ok_at: Option<i64>,
    pub failures: i64,
}

/// Runs scheduled and requested syncs until the hub stops. The official registry has its own lane, because
/// its first download takes minutes and must not hold up the others.
pub async fn run(hub: Arc<Hub>, official: bool) {
    // Startup work first; the catalog can wait a moment.
    tokio::time::sleep(Duration::from_secs(3)).await;
    loop {
        let s = hub.settings.load_full();
        let regs: Vec<Registry> =
            sqlx::query_as("SELECT * FROM registries WHERE enabled=1 ORDER BY id='official' DESC, id").fetch_all(&hub.db).await.unwrap_or_default();
        for r in regs.into_iter().filter(|r| (r.id == "official") == official) {
            let forced = {
                let mut q = hub.market.requested.lock().unwrap();
                let n = q.len();
                q.retain(|id| *id != r.id);
                q.len() < n
            };
            let interval = i64::from(s.marketplace.interval_minutes) * 60_000;
            // After failures wait 1, 2, 4 ... minutes, but never longer than the normal interval.
            let wait = if r.failures > 0 { (60_000i64 << (r.failures - 1).min(10)).min(interval) } else { interval };
            let due = s.marketplace.auto_sync && r.last_sync_at.is_none_or(|t| now_ms() - t >= wait);
            if !(forced || due) || r.kind == "pypi" {
                continue;
            }
            tokio::select! {
                () = hub.stop.cancelled() => return,
                res = sync_one(&hub, &r) => {
                    let (err, ok) = match res {
                        Ok(n) => { tracing::info!(target: "hub::marketplace", "{}: {n} entries updated", r.name); (None, true) }
                        Err(e) => { tracing::warn!(target: "hub::marketplace", "{}: {e}", r.name); (Some(e.to_string()), false) }
                    };
                    let _ = sqlx::query("UPDATE registries SET last_sync_at=?,last_ok_at=CASE WHEN ? THEN ? ELSE last_ok_at END,last_error=?,failures=CASE WHEN ? THEN 0 ELSE failures+1 END WHERE id=? AND enabled=1")
                        .bind(now_ms()).bind(ok).bind(now_ms()).bind(err).bind(ok).bind(&r.id).execute(&hub.db).await;
                }
            }
            hub.market.progress.lock().unwrap().take_if(|p| p.registry == r.name);
            let _ = hub.events.send(Event::Marketplace);
        }
        if official && s.marketplace.auto_upgrade {
            super::install::auto_upgrade(&hub).await;
        }
        tokio::select! {
            () = hub.stop.cancelled() => return,
            () = hub.market.wake[usize::from(official)].notified() => {}
            () = tokio::time::sleep(Duration::from_secs(60)) => {}
        }
    }
}

pub fn http(r: &Registry, hub: &Hub) -> Result<reqwest::Client> {
    let policy = ssrf::Policy { allow_lan: r.allow_lan, lan: hub.settings.load().lan_allowlist() };
    policy.check_url(&Url::parse(&r.url)?)?;
    ssrf::client(policy, if r.auth.is_some() { ssrf::Redirects::SameOrigin } else { ssrf::Redirects::Any }, Duration::from_secs(15))
}

async fn read_limited(mut res: reqwest::Response, max: usize) -> Result<Vec<u8>> {
    let mut b = Vec::new();
    while let Some(c) = res.chunk().await? {
        b.extend_from_slice(&c);
        if b.len() > max {
            bail!("the answer is larger than {} MB", max >> 20);
        }
    }
    Ok(b)
}

/// GET with retries: network errors, 429 and 5xx wait 1, 2, 4 ... seconds, or as long as the server asks.
pub async fn get(hub: &Hub, http: &reqwest::Client, r: &Registry, url: Url) -> Result<Vec<u8>> {
    let auth = match &r.auth {
        Some(a) => Some(String::from_utf8(hub.key.open(&format!("registry:{}", r.id), a)?).context("registry credential")?),
        None => None,
    };
    let mut attempt = 0u32;
    loop {
        let mut req = http.get(url.clone()).timeout(Duration::from_secs(60)).header("accept", "application/json, */*;q=0.5");
        if let Some(a) = &auth {
            req = req.header("authorization", a);
        }
        let (error, wait) = match req.send().await {
            Ok(res) if res.status().is_success() => return read_limited(res, 64 << 20).await,
            Ok(res) => {
                let st = res.status();
                let after = res.headers().get("retry-after").and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
                if !(st.is_server_error() || st.as_u16() == 429) {
                    bail!("{} answered HTTP {st}", url.host_str().unwrap_or(""));
                }
                (format!("HTTP {st}"), after)
            }
            Err(e) => (crate::error::anyhow_lite::Error::from(e).to_string(), None),
        };
        attempt += 1;
        if attempt >= 6 {
            bail!("gave up after {attempt} attempts: {error}");
        }
        let jitter = u64::from(crate::crypto::random_bytes::<1>()[0]) * 2;
        let ms = wait.map_or(1000 << (attempt - 1), |s| s.min(300) * 1000) + jitter;
        tokio::time::sleep(Duration::from_millis(ms)).await;
    }
}

async fn upsert(tx: &mut SqliteConnection, registry: &str, pass: &str, e: &Entry) -> Result<bool> {
    if e.status == "deleted" {
        let r = sqlx::query("DELETE FROM catalog WHERE registry_id=? AND name=? AND version=?")
            .bind(registry)
            .bind(&e.name)
            .bind(&e.version)
            .execute(&mut *tx)
            .await?;
        return Ok(r.rows_affected() > 0);
    }
    if e.is_latest == Some(false) {
        return Ok(false);
    }
    if e.is_latest.is_none() {
        // A registry that does not mark the latest version: keep the highest.
        let have: Option<String> = sqlx::query_scalar("SELECT version FROM catalog WHERE registry_id=? AND name=? AND pass=?")
            .bind(registry)
            .bind(&e.name)
            .bind(pass)
            .fetch_optional(&mut *tx)
            .await?;
        if have.is_some_and(|h| newer(&h, &e.version)) {
            return Ok(false);
        }
    }
    sqlx::query(
        "INSERT INTO catalog(registry_id,name,keywords,title,description,publisher,version,status,category,transports,packages,needs_auth,installable,icon,repo_url,dedupe_key,published_at,updated_at,pass,data)
         VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)
         ON CONFLICT(registry_id,name) DO UPDATE SET keywords=excluded.keywords,title=excluded.title,description=excluded.description,publisher=excluded.publisher,version=excluded.version,
           status=excluded.status,category=excluded.category,transports=excluded.transports,packages=excluded.packages,needs_auth=excluded.needs_auth,
           installable=excluded.installable,icon=excluded.icon,repo_url=excluded.repo_url,dedupe_key=excluded.dedupe_key,published_at=excluded.published_at,
           updated_at=excluded.updated_at,pass=excluded.pass,data=excluded.data",
    )
    .bind(registry)
    .bind(&e.name)
    .bind(&e.keywords)
    .bind(&e.title)
    .bind(&e.description)
    .bind(&e.publisher)
    .bind(&e.version)
    .bind(&e.status)
    .bind(e.category)
    .bind(e.transports.join(","))
    .bind(e.packages.join(","))
    .bind(e.needs_auth)
    .bind(e.installable)
    .bind(&e.icon)
    .bind(&e.repo_url)
    .bind(&e.dedupe_key)
    .bind(&e.published_at)
    .bind(&e.updated_at)
    .bind(pass)
    .bind(serde_json::to_string(&e.server)?)
    .execute(&mut *tx)
    .await?;
    Ok(true)
}

/// Whether version `a` is newer than `b`. Falls back to comparing number groups.
pub fn newer(a: &str, b: &str) -> bool {
    let sem = |s: &str| semver::Version::parse(s.trim_start_matches('v')).ok();
    match (sem(a), sem(b)) {
        (Some(a), Some(b)) => a > b,
        _ => {
            let nums = |s: &str| s.split(|c: char| !c.is_ascii_digit()).filter_map(|p| p.parse::<u64>().ok()).collect::<Vec<_>>();
            nums(a) > nums(b)
        }
    }
}

fn step(hub: &Hub, r: &Registry, fetched: u64, full: bool) {
    *hub.market.progress.lock().unwrap() = Some(Progress { registry: r.name.clone(), fetched, full });
    let _ = hub.events.send(Event::Marketplace);
}

pub async fn sync_one(hub: &Arc<Hub>, r: &Registry) -> Result<u64> {
    let http = http(r, hub)?;
    match r.kind.as_str() {
        "mcp" => sync_mcp(hub, r, &http).await,
        "npm" => {
            let mut all = vec![];
            for page in 0..4 {
                let mut u = Url::parse(&r.url)?.join("/-/v1/search")?;
                u.query_pairs_mut().append_pair("text", "keywords:mcp-server").append_pair("size", "250").append_pair("from", &(page * 250).to_string());
                let v: Value = serde_json::from_slice(&get(hub, &http, r, u).await?)?;
                let items = v["objects"].as_array().context("unexpected answer from npm")?;
                all.extend(items.iter().filter_map(from_npm));
                step(hub, r, all.len() as u64, true);
                if items.len() < 250 {
                    break;
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            replace_all(hub, r, all).await
        }
        "github" => {
            let mut all = vec![];
            for page in 1..=10 {
                let mut u = Url::parse(&r.url)?.join("/search/repositories")?;
                u.query_pairs_mut()
                    .append_pair("q", "topic:mcp-server")
                    .append_pair("sort", "stars")
                    .append_pair("per_page", "100")
                    .append_pair("page", &page.to_string());
                let v: Value = serde_json::from_slice(&get(hub, &http, r, u).await?)?;
                let items = v["items"].as_array().context("unexpected answer from GitHub")?;
                all.extend(items.iter().filter_map(from_github));
                step(hub, r, all.len() as u64, true);
                if items.len() < 100 {
                    break;
                }
                // Anonymous search allows 10 requests a minute, signed in 30.
                tokio::time::sleep(Duration::from_secs(if r.auth.is_some() { 2 } else { 7 })).await;
            }
            replace_all(hub, r, all).await
        }
        "docker" => {
            let body = get(hub, &http, r, Url::parse(&r.url)?).await?;
            let v: Value = serde_yaml_ng::from_slice(&body)?;
            let all = v["registry"].as_object().context("this is not a Docker MCP catalog")?.iter().filter_map(|(k, v)| from_docker(k, v)).collect();
            replace_all(hub, r, all).await
        }
        k => bail!("{k} registries are searched directly and need no sync"),
    }
}

/// Stores a complete listing and drops rows that are no longer in it.
async fn replace_all(hub: &Hub, r: &Registry, all: Vec<Entry>) -> Result<u64> {
    if all.is_empty() {
        bail!("the catalog came back empty; the local copy was kept");
    }
    let pass = crate::crypto::new_id();
    let mut tx = crate::db::write(&hub.db).await?;
    for e in &all {
        upsert(&mut tx, &r.id, &pass, e).await?;
    }
    sqlx::query("DELETE FROM catalog WHERE registry_id=? AND pass<>?").bind(&r.id).bind(&pass).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(all.len() as u64)
}

async fn sync_mcp(hub: &Arc<Hub>, r: &Registry, http: &reqwest::Client) -> Result<u64> {
    let base = Url::parse(&format!("{}/v0.1/servers", r.url.trim_end_matches('/').trim_end_matches("/v0.1/servers")))?;
    let resume = r.pass_started.is_some();
    let started = r.pass_started.clone().unwrap_or_else(|| chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
    let since = if resume {
        r.pass_since.clone()
    } else {
        // Ten minutes of overlap covers clock differences and entries published during the last pass.
        r.synced_until
            .as_deref()
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
            .map(|t| (t.to_utc() - chrono::Duration::minutes(10)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
    };
    let mut cursor = r.cursor.clone().filter(|_| resume);
    let (mut fetched, mut changed) = (0u64, 0u64);
    loop {
        let mut u = base.clone();
        {
            let mut q = u.query_pairs_mut();
            q.append_pair("limit", "100").append_pair("version", "latest");
            if let Some(s) = &since {
                q.append_pair("updated_since", s);
            }
            if let Some(c) = &cursor {
                q.append_pair("cursor", c);
            }
        }
        let v: Value = serde_json::from_slice(&get(hub, http, r, u).await?).context("the registry sent an answer that is not JSON")?;
        let items = v["servers"].as_array().context("the answer has no server list")?;
        let next = v["metadata"]["nextCursor"].as_str().filter(|c| !c.is_empty()).map(String::from);
        if next.is_some() && next == cursor {
            bail!("the registry repeated a page cursor");
        }
        let mut tx = crate::db::write(&hub.db).await?;
        // Turned off, moved or removed in the meantime. When it is turned on again, it goes on from the last page.
        if !sqlx::query_scalar::<_, bool>("SELECT enabled AND url=? FROM registries WHERE id=?")
            .bind(&r.url)
            .bind(&r.id)
            .fetch_optional(&mut *tx)
            .await?
            .unwrap_or(false)
        {
            return Ok(changed);
        }
        for i in items {
            if let Some(e) = normalize(&i["server"], &i["_meta"][OFFICIAL_META]) {
                changed += u64::from(upsert(&mut tx, &r.id, &started, &e).await?);
            }
        }
        if next.is_some() {
            sqlx::query("UPDATE registries SET cursor=?,pass_since=?,pass_started=? WHERE id=?")
                .bind(&next)
                .bind(&since)
                .bind(&started)
                .bind(&r.id)
                .execute(&mut *tx)
                .await?;
        } else {
            if since.is_none() {
                sqlx::query("DELETE FROM catalog WHERE registry_id=? AND pass<>?").bind(&r.id).bind(&started).execute(&mut *tx).await?;
            }
            sqlx::query("UPDATE registries SET cursor=NULL,pass_since=NULL,pass_started=NULL,synced_until=? WHERE id=?")
                .bind(&started)
                .bind(&r.id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        fetched += items.len() as u64;
        step(hub, r, fetched, since.is_none());
        cursor = next;
        if cursor.is_none() {
            return Ok(changed);
        }
    }
}

/// Looks one package up by its exact name. PyPI has no search API.
pub async fn lookup_pypi(hub: &Hub, name: &str) -> Result<Entry> {
    let r: Registry = sqlx::query_as("SELECT * FROM registries WHERE id='pypi'").fetch_one(&hub.db).await?;
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) {
        bail!("enter an exact PyPI package name");
    }
    let u = Url::parse(&r.url)?.join(&format!("/pypi/{name}/json"))?;
    let v: Value = serde_json::from_slice(&get(hub, &http(&r, hub)?, &r, u).await?)?;
    let e = from_pypi(&v).context("PyPI sent an unexpected answer")?;
    let mut c = hub.db.acquire().await?;
    upsert(&mut c, "pypi", "lookup", &e).await?;
    Ok(e)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(newer("1.10.0", "1.9.9") && newer("v2.0.0", "1.0.0") && newer("1.0.0", "1.0.0-beta.1"));
        assert!(!newer("1.0", "1.0") && newer("2025.4.24", "2025.4.9"));
    }
}
