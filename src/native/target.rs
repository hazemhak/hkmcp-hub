//! A configured server or computer, and the credentials vault.
use super::{Elevation, Fail, Manager, Native, Shell, policy::Rule};
use crate::{
    bail, crypto,
    error::anyhow_lite::{Context, Result},
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AuthKind {
    #[default]
    Password,
    Key,
    /// The SSH agent of the account that runs the hub.
    Agent,
}
impl AuthKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::Key => "key",
            Self::Agent => "agent",
        }
    }
}

/// Settings of one server. Missing numbers follow the manager's defaults.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct TargetConfig {
    /// Shown until the hub has detected it: ubuntu, debian, synology and so on. Empty detects it.
    pub os: String,
    pub connect_timeout_secs: Option<u64>,
    pub command_timeout_secs: Option<u64>,
    pub keepalive_secs: Option<u64>,
    /// 0 keeps the connection open.
    pub idle_minutes: Option<u64>,
    pub max_parallel: Option<u32>,
    pub reconnect: bool,
    /// Collect CPU, memory and disk use while someone looks at the dashboard.
    pub monitor: bool,
    pub default_dir: String,
    /// Folders the file tools may use.
    pub allowed_paths: Vec<String>,
    pub allowed_services: Vec<String>,
    /// Programs that may be started, or WinGet ids that may be installed and updated.
    pub allowed_apps: Vec<String>,
    pub allowed_tasks: Vec<String>,
    /// Event logs besides Application and System.
    pub event_logs: Vec<String>,
    pub elevation: Elevation,
    pub shell: Shell,
    /// AI apps may do everything here, as root too, and nothing asks first. Changed only through its own request.
    pub full_control: bool,
    /// ESXi: administrators may see and use the screens of the machines in the dashboard. Changed only through its own request.
    pub screens: bool,
    /// NAS: also use functions of DSM without a public guide from Synology.
    pub experimental: bool,
    /// NAS: AI apps may see camera pictures and recordings.
    pub media: bool,
    /// NAS: containers may get rights over the whole device.
    pub privileged_containers: bool,
    /// NAS: how long the list of its functions is kept.
    pub capability_hours: Option<u32>,
}
impl Default for TargetConfig {
    fn default() -> Self {
        Self {
            os: String::new(),
            connect_timeout_secs: None,
            command_timeout_secs: None,
            keepalive_secs: None,
            idle_minutes: None,
            max_parallel: None,
            reconnect: true,
            monitor: true,
            default_dir: String::new(),
            allowed_paths: vec![],
            allowed_services: vec![],
            allowed_apps: vec![],
            allowed_tasks: vec![],
            event_logs: vec![],
            elevation: Elevation::default(),
            shell: Shell::default(),
            full_control: false,
            screens: false,
            experimental: true,
            media: false,
            privileged_containers: false,
            capability_hours: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub id: String,
    pub manager: Manager,
    pub name: String,
    pub description: String,
    /// This computer, without SSH. Only on Windows.
    pub local: bool,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth: AuthKind,
    pub credential_id: Option<String>,
    pub group_id: Option<String>,
    pub tags: Vec<String>,
    pub config: TargetConfig,
    pub rule: Rule,
    pub enabled: bool,
    /// Whether AI apps may know about it and use it.
    pub mcp: bool,
    pub updated_at: i64,
    /// The trusted host key in OpenSSH format.
    pub host_key: Option<String>,
}

fn clean_text(s: &str, max: usize, what: &str) -> Result<()> {
    if s.chars().count() > max || s.chars().any(|c| c.is_control()) {
        bail!("{what} must have at most {max} characters and no line breaks");
    }
    Ok(())
}

impl Target {
    pub fn blank(manager: Manager) -> Self {
        Self {
            id: String::new(),
            manager,
            name: String::new(),
            description: String::new(),
            local: false,
            host: String::new(),
            port: 22,
            username: String::new(),
            auth: AuthKind::Password,
            credential_id: None,
            group_id: None,
            tags: vec![],
            config: TargetConfig::default(),
            rule: Rule::default(),
            enabled: true,
            mcp: false,
            updated_at: 0,
            host_key: None,
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.name.trim().is_empty() || self.name.trim() != self.name {
            bail!("Enter a name without spaces at its start or end");
        }
        clean_text(&self.name, 80, "The name")?;
        clean_text(&self.description, 500, "The description")?;
        if self.local {
            if self.manager != Manager::Windows {
                bail!("Only the Windows Manager has a local connection");
            }
            if !cfg!(windows) {
                bail!("The local connection needs the hub itself to run on Windows");
            }
        } else {
            valid_host(&self.host)?;
            if self.port == 0 {
                bail!("The port must be between 1 and 65535");
            }
            if self.username.trim().is_empty() {
                bail!("Enter a username");
            }
            clean_text(&self.username, 256, "The username")?;
        }
        if self.tags.len() > 20 || self.tags.iter().any(|t| t.trim().is_empty() || t.chars().count() > 40) {
            bail!("Use at most 20 tags of 1 to 40 characters");
        }
        let c = &self.config;
        let range = |v: Option<u64>, lo: u64, hi: u64, what: &str| match v {
            Some(v) if v < lo || v > hi => Err(crate::error::anyhow_lite::Error::msg(format!("{what} must be between {lo} and {hi}"))),
            _ => Ok(()),
        };
        range(c.connect_timeout_secs, 1, 300, "Connection timeout")?;
        range(c.command_timeout_secs, 1, 3600, "Command timeout")?;
        range(c.keepalive_secs, 0, 3600, "Keep-alive")?;
        range(c.idle_minutes, 0, 10_080, "Idle disconnect")?;
        range(c.max_parallel.map(u64::from), 1, 64, "Parallel operations")?;
        range(c.capability_hours.map(u64::from), 1, 720, "Hours to keep the list of functions")?;
        clean_text(&c.default_dir, 1024, "The working directory")?;
        clean_text(&c.os, 40, "The operating system")?;
        for (list, what) in [
            (&c.allowed_paths, "Allowed folders"),
            (&c.allowed_services, "Allowed services"),
            (&c.allowed_apps, "Allowed applications"),
            (&c.allowed_tasks, "Allowed tasks"),
            (&c.event_logs, "Event logs"),
        ] {
            if list.len() > 200 || list.iter().any(|s| s.trim().is_empty()) {
                bail!("{what}: use at most 200 entries and no empty ones");
            }
            for s in list {
                clean_text(s, 1024, what)?;
            }
        }
        for p in &c.allowed_paths {
            super::files::parse(self.manager, p).map_err(|e| crate::error::anyhow_lite::Error::msg(format!("Allowed folders: {}", e.message)))?;
        }
        if self.manager != Manager::Ssh && c.elevation != Elevation::None {
            bail!("sudo is only for the SSH Manager");
        }
        if !self.manager.can_be_given_away() && c.full_control {
            bail!("Full control is only for the SSH Manager and the Windows Manager");
        }
        if self.manager != Manager::Esxi && c.screens {
            bail!("Screens of virtual machines are only for ESXi");
        }
        self.rule.validate()?;
        if !super::policy::fits(&self.rule, self.manager) {
            bail!("These permissions belong to another service");
        }
        Ok(())
    }

    /// What approvals are tied to: a changed address, key or permission makes them void.
    pub fn revision(&self) -> String {
        format!("{}:{}:{}", self.id, self.updated_at, self.host_key.as_deref().map(crypto::sha256_hex).unwrap_or_default())
    }
    /// Whether this is still the same account on the same machine.
    pub fn same_login(&self, o: &Self) -> bool {
        (self.local, &self.host, self.port, &self.username, self.auth, &self.credential_id, &self.host_key, self.enabled)
            == (o.local, &o.host, o.port, &o.username, o.auth, &o.credential_id, &o.host_key, o.enabled)
    }
    /// Whether an open connection still fits after an edit.
    pub fn same_connection(&self, o: &Self) -> bool {
        let c = |t: &Self| (t.config.keepalive_secs, t.config.max_parallel, t.config.shell, t.config.default_dir.clone(), t.config.elevation);
        self.same_login(o) && c(self) == c(o)
    }
}

/// A DNS name or an IP address, never a URL or an option.
pub fn valid_host(h: &str) -> Result<()> {
    let ok = h.parse::<std::net::IpAddr>().is_ok()
        || (!h.is_empty() && h.len() <= 253 && !h.starts_with(['-', '.']) && h.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '.' | '_')));
    // An IPv6 link-local address with its interface, such as fe80::1%eth0.
    let zoned = h.split_once('%').is_some_and(|(a, z)| a.parse::<std::net::Ipv6Addr>().is_ok() && !z.is_empty() && z.chars().all(|c| c.is_alphanumeric()));
    if !ok && !zoned {
        bail!("Enter an IP address or a host name, without http:// or a port");
    }
    Ok(())
}

/// A secret while it is in use. Never serialized, and never printed.
#[derive(Clone, Default)]
pub struct Secret {
    pub password: Option<String>,
    pub key: Option<String>,
    pub passphrase: Option<String>,
    /// What makes the hub a trusted device for an account with 2-factor authentication.
    pub device: Option<String>,
}
impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(..)")
    }
}

#[derive(Serialize, Deserialize)]
struct Stored {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    password: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    passphrase: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    device: Option<String>,
}

impl Secret {
    /// Checks a new credential. Returns the fingerprint of a key.
    pub fn check(&self) -> Result<Option<String>, Fail> {
        match (&self.password, &self.key) {
            (Some(p), None) if !p.is_empty() && p.len() <= 1024 => Ok(None),
            (None, Some(k)) => super::conn::load_key(k, self.passphrase.as_deref()).map(|k| Some(super::conn::fingerprint(k.public_key()))),
            _ => Err(Fail::invalid("Enter a password or a private key")),
        }
    }
    pub fn kind(&self) -> &'static str {
        if self.key.is_some() { "key" } else { "password" }
    }
    pub fn seal(&self, key: &crypto::MasterKey, id: &str) -> Result<Vec<u8>> {
        let s = Stored { password: self.password.clone(), key: self.key.clone(), passphrase: self.passphrase.clone(), device: self.device.clone() };
        key.seal(&format!("credential:{id}"), &serde_json::to_vec(&s)?)
    }
    pub fn open(key: &crypto::MasterKey, id: &str, sealed: &[u8]) -> Result<Self> {
        let s: Stored = serde_json::from_slice(&key.open(&format!("credential:{id}"), sealed)?)?;
        Ok(Self { password: s.password, key: s.key, passphrase: s.passphrase, device: s.device })
    }
    /// Texts to remove from output and logs.
    pub fn known(&self) -> impl Iterator<Item = String> + '_ {
        self.password.iter().chain(&self.passphrase).chain(&self.device).cloned()
    }
}

impl Native {
    pub async fn secret(&self, t: &Target) -> Result<Secret> {
        let Some(id) = &t.credential_id else { return Ok(Secret::default()) };
        let (sealed,): (Vec<u8>,) = sqlx::query_as("SELECT secret FROM native_credentials WHERE id=?")
            .bind(id)
            .fetch_optional(&self.db)
            .await?
            .context("the stored credential is gone")?;
        Secret::open(&self.key, id, &sealed)
    }

    /// Every stored password, so that logs can hide them.
    pub async fn known_secrets(&self) -> Result<Vec<String>> {
        let rows: Vec<(String, Vec<u8>)> = sqlx::query_as(
            "SELECT id,secret FROM native_credentials UNION ALL SELECT 'desktop:'||target_id,secret FROM native_desktops WHERE secret IS NOT NULL",
        )
        .fetch_all(&self.db)
        .await?;
        let mut out = vec![];
        for (id, sealed) in rows {
            match Secret::open(&self.key, &id, &sealed) {
                Ok(s) => out.extend(s.known()),
                Err(e) => tracing::error!(target: "native", "credential {id}: {e}"),
            }
        }
        Ok(out)
    }

    pub async fn load_targets(&self) -> Result<Vec<(Target, Option<Value>)>> {
        #[derive(sqlx::FromRow)]
        struct Row {
            id: String,
            manager: String,
            name: String,
            description: String,
            connection: String,
            host: String,
            port: i64,
            username: String,
            auth: String,
            credential_id: Option<String>,
            group_id: Option<String>,
            tags: String,
            config: String,
            rule: String,
            enabled: bool,
            mcp_enabled: bool,
            facts: Option<String>,
            updated_at: i64,
            host_key: Option<String>,
        }
        let rows: Vec<Row> = sqlx::query_as("SELECT t.*,k.host_key FROM native_targets t LEFT JOIN native_host_keys k ON k.target_id=t.id ORDER BY t.name")
            .fetch_all(&self.db)
            .await?;
        rows.into_iter()
            .map(|r| {
                let t = Target {
                    manager: Manager::parse(&r.manager).context("unknown manager")?,
                    local: r.connection == "local",
                    port: r.port as u16,
                    auth: serde_json::from_value(Value::String(r.auth))?,
                    tags: serde_json::from_str(&r.tags)?,
                    config: serde_json::from_str(&r.config).context(format!("configuration of {}", r.name))?,
                    rule: serde_json::from_str(&r.rule).context(format!("permissions of {}", r.name))?,
                    id: r.id,
                    name: r.name,
                    description: r.description,
                    host: r.host,
                    username: r.username,
                    credential_id: r.credential_id,
                    group_id: r.group_id,
                    enabled: r.enabled,
                    mcp: r.mcp_enabled,
                    updated_at: r.updated_at,
                    host_key: r.host_key,
                };
                Ok((t, r.facts.and_then(|f| serde_json::from_str(&f).ok())))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts() {
        for h in ["192.168.1.21", "::1", "fe80::1%eth0", "nas", "server-1.example.com", "my_box.local"] {
            valid_host(h).unwrap();
        }
        for h in ["", "http://x", "a b", "x:22", "-oProxyCommand=x", "a/b", "user@host", "x;id", ".."] {
            assert!(valid_host(h).is_err(), "{h}");
        }
    }

    #[test]
    fn secrets_stay_sealed() {
        let key = crypto::MasterKey::from_hex(&"ab".repeat(32)).unwrap();
        let s = Secret { password: Some("correct horse".into()), ..Default::default() };
        let sealed = s.seal(&key, "one").unwrap();
        assert!(!sealed.windows(7).any(|w| w == b"correct"));
        assert_eq!(Secret::open(&key, "one", &sealed).unwrap().password.as_deref(), Some("correct horse"));
        assert!(Secret::open(&key, "two", &sealed).is_err(), "a secret cannot be moved to another credential");
        assert_eq!(format!("{s:?}"), "Secret(..)");
        assert!(Secret::default().check().is_err());
        assert_eq!(Secret { key: Some("nonsense".into()), ..Default::default() }.check().unwrap_err().code, "bad_key");
    }
}
