//! Users, dashboard sessions and MCP credentials.
pub mod oauth;

use crate::{
    bail,
    crypto::{self, MasterKey},
    error::{ApiError, ApiResult, anyhow_lite::Result},
    settings::now_ms,
};
use argon2::{
    Argon2,
    password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash},
};
use dashmap::DashMap;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::{
    collections::{HashMap, HashSet},
    net::IpAddr,
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Viewer,
    Operator,
    Admin,
}
impl Role {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "admin" => Some(Self::Admin),
            "operator" => Some(Self::Operator),
            "viewer" => Some(Self::Viewer),
            _ => None,
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::Operator => "operator",
            Self::Viewer => "viewer",
        }
    }
}

/// The signed-in dashboard user behind a request.
#[derive(Debug, Clone)]
pub struct Session {
    pub id_hash: String,
    pub user_id: String,
    pub username: String,
    pub role: Role,
    pub csrf: String,
    pub expires_at: i64,
}

/// Who an MCP request acts for, and what that credential may do.
#[derive(Debug, Clone)]
pub struct Principal {
    pub user_id: String,
    pub username: String,
    /// Stable id of the key, grant or dashboard session.
    pub credential_id: String,
    pub credential_label: String,
    pub read_only: bool,
    /// `None` means every group the user can reach.
    pub groups: Option<HashSet<String>>,
    pub rate_limit_per_min: u32,
    pub expires_at: Option<i64>,
    pub denies: Arc<HashSet<(String, String)>>,
    /// Groups that list this user, with their read-only flag.
    pub memberships: Arc<HashMap<String, bool>>,
    pub admin: bool,
}

pub struct Auth {
    db: SqlitePool,
    key: MasterKey,
    sessions: moka::future::Cache<String, Session>,
    principals: moka::future::Cache<String, Arc<Principal>>,
    attempts: DashMap<String, (Instant, u32)>,
    hashing: tokio::sync::Semaphore,
    pub setup_token: std::sync::Mutex<Option<String>>,
    /// Secrets shown during TOTP enrolment, not yet confirmed.
    pub pending_oauth: moka::sync::Cache<String, oauth::PendingAuthorization>,
    pub oauth_codes: moka::sync::Cache<String, oauth::IssuedCode>,
    used: DashMap<String, i64>,
}

/// Verified against when the user does not exist, so both cases take the same time.
static DUMMY: LazyLock<String> = LazyLock::new(|| Argon2::default().hash_password(b"no such user").expect("valid parameters").to_string());

pub const SESSION_COOKIE: &str = "hkmcp_session";

impl Auth {
    pub fn new(db: SqlitePool, key: MasterKey) -> Self {
        let ttl = |n, s| moka::future::Cache::builder().max_capacity(n).time_to_live(Duration::from_secs(s)).build();
        Self {
            db,
            key,
            sessions: ttl(2000, 30),
            principals: moka::future::Cache::builder().max_capacity(5000).time_to_live(Duration::from_secs(60)).build(),
            attempts: DashMap::new(),
            hashing: tokio::sync::Semaphore::new(2),
            setup_token: Default::default(),
            pending_oauth: moka::sync::Cache::builder().max_capacity(1000).time_to_live(Duration::from_secs(600)).build(),
            oauth_codes: moka::sync::Cache::builder().max_capacity(1000).time_to_live(Duration::from_secs(60)).build(),
            used: DashMap::new(),
        }
    }

    pub async fn needs_setup(&self) -> Result<bool> {
        let n: i64 = sqlx::query_scalar("SELECT count(*) FROM users").fetch_one(&self.db).await?;
        Ok(n == 0)
    }

    /// Call after any change to users, keys, groups or permissions.
    pub fn invalidate(&self) {
        self.sessions.invalidate_all();
        self.principals.invalidate_all();
    }

    pub async fn hash_password(&self, password: &str) -> Result<String> {
        let _p = self.hashing.acquire().await?;
        let pw = password.to_string();
        let h = tokio::task::spawn_blocking(move || Argon2::default().hash_password(pw.as_bytes()).map(|h| h.to_string())).await?;
        match h {
            Ok(h) => Ok(h),
            Err(e) => bail!("cannot hash the password: {e}"),
        }
    }

    pub async fn verify_password(&self, password: &str, hash: &str) -> Result<bool> {
        let _p = self.hashing.acquire().await?;
        let (pw, hash) = (password.to_string(), hash.to_string());
        Ok(tokio::task::spawn_blocking(move || PasswordHash::new(&hash).is_ok_and(|h| Argon2::default().verify_password(pw.as_bytes(), &h).is_ok())).await?)
    }

    /// Counts one attempt. Returns false once the caller is over the limit for this minute.
    pub fn allow_attempt(&self, key: &str, limit: u32) -> bool {
        if self.attempts.len() > 10_000 {
            self.attempts.retain(|_, (t, _)| t.elapsed() < Duration::from_secs(60));
        }
        let mut e = self.attempts.entry(key.to_string()).or_insert((Instant::now(), 0));
        if e.0.elapsed() >= Duration::from_secs(60) {
            *e = (Instant::now(), 0);
        }
        e.1 += 1;
        e.1 <= limit
    }

    pub async fn login(&self, username: &str, password: &str, code: Option<&str>, ip: IpAddr, limit: u32) -> ApiResult<(String, String, Role)> {
        let by_ip = self.allow_attempt(&format!("ip:{ip}"), limit);
        let by_user = self.allow_attempt(&format!("user:{}", username.to_lowercase()), limit);
        if !by_ip || !by_user {
            return Err(ApiError::new(
                axum::http::StatusCode::TOO_MANY_REQUESTS,
                "too_many_attempts",
                "Too many sign-in attempts. Wait a minute and try again.",
            ));
        }
        type Row = (String, String, String, String, bool, Option<Vec<u8>>, bool, i64);
        let row: Option<Row> =
            sqlx::query_as("SELECT id,username,password_hash,role,disabled,totp_secret,totp_enabled,totp_last_step FROM users WHERE username=?")
                .bind(username)
                .fetch_optional(&self.db)
                .await?;
        let wrong = || ApiError::unauthorized("Wrong username or password");
        let Some((id, name, hash, role, disabled, secret, totp_on, last_step)) = row else {
            self.verify_password(password, &DUMMY).await?;
            return Err(wrong());
        };
        if !self.verify_password(password, &hash).await? || disabled {
            return Err(wrong());
        }
        if totp_on {
            let Some(code) = code.filter(|c| !c.is_empty()) else {
                return Err(ApiError::new(axum::http::StatusCode::UNAUTHORIZED, "totp_required", "Enter the code from your authenticator app"));
            };
            let secret = self.key.open(&format!("totp:{id}"), &secret.unwrap_or_default())?;
            let step = check_totp(&secret, code).filter(|s| *s > last_step);
            let Some(step) = step else {
                return Err(ApiError::new(axum::http::StatusCode::UNAUTHORIZED, "totp_invalid", "That code is wrong or was already used"));
            };
            // The condition makes a code single use even when two sign-ins race.
            let r = sqlx::query("UPDATE users SET totp_last_step=? WHERE id=? AND totp_last_step<?").bind(step).bind(&id).bind(step).execute(&self.db).await?;
            if r.rows_affected() == 0 {
                return Err(ApiError::new(axum::http::StatusCode::UNAUTHORIZED, "totp_invalid", "That code was already used"));
            }
        }
        Ok((id, name, Role::parse(&role).unwrap_or(Role::Viewer)))
    }

    /// Returns the cookie value and the CSRF token.
    pub async fn create_session(&self, user_id: &str, hours: u32, ip: IpAddr, agent: &str) -> Result<(String, String)> {
        let (token, csrf) = (crypto::random_token(), crypto::random_token());
        let now = now_ms();
        sqlx::query("INSERT INTO sessions(id_hash,user_id,csrf,created_at,expires_at,last_seen_at,ip,user_agent) VALUES(?,?,?,?,?,?,?,?)")
            .bind(crypto::sha256_hex(&token))
            .bind(user_id)
            .bind(&csrf)
            .bind(now)
            .bind(now + i64::from(hours) * 3_600_000)
            .bind(now)
            .bind(ip.to_string())
            .bind(agent.chars().take(200).collect::<String>())
            .execute(&self.db)
            .await?;
        sqlx::query("UPDATE users SET last_login_at=? WHERE id=?").bind(now).bind(user_id).execute(&self.db).await?;
        Ok((token, csrf))
    }

    pub async fn session(&self, token: &str) -> Option<Session> {
        let hash = crypto::sha256_hex(token);
        if let Some(s) = self.sessions.get(&hash).await {
            return (s.expires_at > now_ms()).then_some(s);
        }
        let row: (String, String, String, String, i64) = sqlx::query_as(
            "SELECT u.id,u.username,u.role,s.csrf,s.expires_at FROM sessions s JOIN users u ON u.id=s.user_id
             WHERE s.id_hash=? AND s.expires_at>? AND u.disabled=0",
        )
        .bind(&hash)
        .bind(now_ms())
        .fetch_optional(&self.db)
        .await
        .ok()??;
        let _ = sqlx::query("UPDATE sessions SET last_seen_at=? WHERE id_hash=?").bind(now_ms()).bind(&hash).execute(&self.db).await;
        let s = Session { id_hash: hash.clone(), user_id: row.0, username: row.1, role: Role::parse(&row.2)?, csrf: row.3, expires_at: row.4 };
        self.sessions.insert(hash, s.clone()).await;
        Some(s)
    }

    pub async fn end_session(&self, id_hash: &str) -> Result<()> {
        sqlx::query("DELETE FROM sessions WHERE id_hash=?").bind(id_hash).execute(&self.db).await?;
        self.sessions.invalidate(id_hash).await;
        Ok(())
    }

    /// Resolves an MCP bearer token: an API key (`hkm_`) or an OAuth access token (`hko_`).
    pub async fn principal(&self, token: &str) -> Option<Arc<Principal>> {
        let hash = crypto::sha256_hex(token);
        let p = match self.principals.get(&hash).await {
            Some(p) => p,
            None => {
                let p = Arc::new(self.load_principal(token, &hash).await.ok()??);
                self.principals.insert(hash, p.clone()).await;
                p
            }
        };
        if p.expires_at.is_some_and(|e| e <= now_ms()) {
            return None;
        }
        self.used.insert(p.credential_id.clone(), now_ms());
        Some(p)
    }

    async fn load_principal(&self, token: &str, hash: &str) -> Result<Option<Principal>> {
        let now = now_ms();
        if token.starts_with("hkm_") {
            type Row = (String, String, String, String, String, bool, Option<String>, i64, Option<i64>);
            let row: Option<Row> = sqlx::query_as(
                "SELECT k.id,k.name,u.id,u.username,u.role,k.read_only,k.groups,k.rate_limit_per_min,k.expires_at
                 FROM api_keys k JOIN users u ON u.id=k.user_id
                 WHERE k.hash=? AND k.revoked_at IS NULL AND (k.expires_at IS NULL OR k.expires_at>?) AND u.disabled=0",
            )
            .bind(hash)
            .bind(now)
            .fetch_optional(&self.db)
            .await?;
            let Some((id, name, uid, username, role, read_only, groups, rate, expires_at)) = row else { return Ok(None) };
            let groups = groups.map(|g| serde_json::from_str(&g)).transpose()?;
            return Ok(Some(self.build_principal(uid, username, &role, format!("key:{id}"), name, read_only, groups, rate as u32, expires_at).await?));
        }
        if token.starts_with("hko_") {
            type Row = (String, String, String, String, String, String, bool, i64);
            let row: Option<Row> = sqlx::query_as(
                "SELECT g.id,g.client_name,g.group_id,u.id,u.username,u.role,g.read_only,g.access_expires_at
                 FROM oauth_grants g JOIN users u ON u.id=g.user_id
                 WHERE g.access_hash=? AND g.revoked_at IS NULL AND g.access_expires_at>? AND u.disabled=0",
            )
            .bind(hash)
            .bind(now)
            .fetch_optional(&self.db)
            .await?;
            let Some((id, client, group, uid, username, role, read_only, exp)) = row else { return Ok(None) };
            return Ok(Some(self.build_principal(uid, username, &role, format!("grant:{id}"), client, read_only, Some([group].into()), 0, Some(exp)).await?));
        }
        Ok(None)
    }

    /// What an app that signed in may do, whether or not its access token is still valid.
    pub async fn grant_principal(&self, id: &str) -> Result<Option<Arc<Principal>>> {
        let row: Option<(String, String, String, String, String, bool)> = sqlx::query_as(
            "SELECT g.client_name,g.group_id,u.id,u.username,u.role,g.read_only FROM oauth_grants g JOIN users u ON u.id=g.user_id
             WHERE g.id=? AND g.revoked_at IS NULL",
        )
        .bind(id)
        .fetch_optional(&self.db)
        .await?;
        let Some((client, group, uid, username, role, read_only)) = row else { return Ok(None) };
        let p = self.build_principal(uid, username, &role, format!("grant:{id}"), client, read_only, Some([group].into()), 0, None).await?;
        Ok(Some(Arc::new(p)))
    }

    #[allow(clippy::too_many_arguments)]
    async fn build_principal(
        &self,
        user_id: String,
        username: String,
        role: &str,
        credential_id: String,
        credential_label: String,
        read_only: bool,
        groups: Option<HashSet<String>>,
        rate_limit_per_min: u32,
        expires_at: Option<i64>,
    ) -> Result<Principal> {
        let denies: Vec<(String, String)> =
            sqlx::query_as("SELECT server_id,tool FROM user_tool_denies WHERE user_id=?").bind(&user_id).fetch_all(&self.db).await?;
        let memberships: Vec<(String, bool)> =
            sqlx::query_as("SELECT group_id,read_only FROM group_users WHERE user_id=?").bind(&user_id).fetch_all(&self.db).await?;
        Ok(Principal {
            user_id,
            username,
            credential_id,
            credential_label,
            // A viewer never gets write access, whatever the key says.
            read_only: read_only || role == "viewer",
            groups,
            rate_limit_per_min,
            expires_at,
            denies: Arc::new(denies.into_iter().collect()),
            memberships: Arc::new(memberships.into_iter().collect()),
            admin: role == "admin",
        })
    }

    /// The principal for a dashboard user running a tool in the playground.
    pub async fn session_principal(&self, s: &Session) -> Result<Arc<Principal>> {
        let cache = format!("session:{}", s.id_hash);
        if let Some(p) = self.principals.get(&cache).await {
            return Ok(p);
        }
        let p = Arc::new(
            self.build_principal(
                s.user_id.clone(),
                s.username.clone(),
                s.role.as_str(),
                format!("session:{}", &s.id_hash[..12]),
                "Dashboard".into(),
                false,
                None,
                0,
                None,
            )
            .await?,
        );
        self.principals.insert(cache, p.clone()).await;
        Ok(p)
    }

    /// Writes "last used" times in one batch instead of on every request.
    pub async fn flush_usage(&self) -> Result<()> {
        let items: Vec<(String, i64)> = self.used.iter().map(|e| (e.key().clone(), *e.value())).collect();
        self.used.clear();
        for (id, ts) in items {
            let q = if let Some(id) = id.strip_prefix("key:") {
                sqlx::query("UPDATE api_keys SET last_used_at=? WHERE id=?").bind(ts).bind(id.to_string())
            } else if let Some(id) = id.strip_prefix("grant:") {
                sqlx::query("UPDATE oauth_grants SET last_used_at=? WHERE id=?").bind(ts).bind(id.to_string())
            } else {
                continue;
            };
            q.execute(&self.db).await?;
        }
        Ok(())
    }

    pub async fn cleanup(&self) -> Result<()> {
        let now = now_ms();
        sqlx::query("DELETE FROM sessions WHERE expires_at<?").bind(now).execute(&self.db).await?;
        sqlx::query("DELETE FROM oauth_grants WHERE refresh_expires_at<? OR revoked_at<?").bind(now).bind(now - 30 * 86_400_000).execute(&self.db).await?;
        // Dynamic registration is open, so forget clients that nobody approved within a day.
        sqlx::query("DELETE FROM oauth_clients WHERE created_at<? AND id NOT IN (SELECT client_id FROM oauth_grants)")
            .bind(now - 86_400_000)
            .execute(&self.db)
            .await?;
        Ok(())
    }
}

pub fn check_password_rules(password: &str) -> ApiResult<()> {
    if password.chars().count() < 10 {
        return Err(ApiError::bad("Use a password with at least 10 characters"));
    }
    if password.len() > 256 {
        return Err(ApiError::bad("The password is too long"));
    }
    Ok(())
}

pub fn check_username(name: &str) -> ApiResult<()> {
    let ok = (2..=40).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '@'));
    if ok { Ok(()) } else { Err(ApiError::bad("Usernames have 2 to 40 letters, digits, or . - _ @")) }
}

pub fn totp(secret: &[u8]) -> Result<totp_rs::Totp> {
    match totp_rs::Builder::new().with_secret(secret.to_vec()).with_skew(1).build() {
        Ok(t) => Ok(t),
        Err(e) => bail!("TOTP: {e}"),
    }
}

/// Returns the matched time step.
pub fn check_totp(secret: &[u8], code: &str) -> Option<i64> {
    let code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    totp(secret).ok()?.check_current(&code).map(|s| s as i64)
}

/// Token buckets, one per credential or group.
#[derive(Default)]
pub struct RateLimiter {
    buckets: DashMap<String, (f64, Instant)>,
}
impl RateLimiter {
    pub fn allow(&self, key: &str, per_minute: u32) -> bool {
        if per_minute == 0 {
            return true;
        }
        if self.buckets.len() > 20_000 {
            self.buckets.retain(|_, (_, t)| t.elapsed() < Duration::from_secs(120));
        }
        let cap = f64::from(per_minute);
        let now = Instant::now();
        let mut b = self.buckets.entry(key.to_string()).or_insert((cap, now));
        let refill = now.duration_since(b.1).as_secs_f64() * cap / 60.0;
        b.0 = (b.0 + refill).min(cap);
        b.1 = now;
        if b.0 >= 1.0 {
            b.0 -= 1.0;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limiter_stops_after_burst() {
        let l = RateLimiter::default();
        assert_eq!((0..100).filter(|_| l.allow("k", 10)).count(), 10);
        assert!(l.allow("other", 10));
        assert!((0..100).all(|_| l.allow("k", 0)));
    }

    #[test]
    fn totp_accepts_current_code_only() {
        let secret = crypto::random_bytes::<20>();
        let code = totp(&secret).unwrap().generate_current().to_string();
        assert!(check_totp(&secret, &code).is_some());
        assert!(check_totp(&secret, "12").is_none());
    }
}
