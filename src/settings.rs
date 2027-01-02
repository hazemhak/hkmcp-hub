//! Everything the dashboard can configure. Stored as one JSON document in the database.
use crate::{
    bail,
    error::anyhow_lite::{Context, Result},
    native::{Manager, Mode, ops::Category},
};
use ipnet::IpNet;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::{collections::BTreeSet, net::IpAddr};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub general: General,
    pub network: Network,
    pub security: Security,
    pub gateway: Gateway,
    pub marketplace: Marketplace,
    pub logs: Logs,
    pub backup: Backup,
    pub updates: Updates,
    pub tools: Tools,
    pub native: Native,
    pub computer: Computer,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct General {
    pub server_name: String,
    /// Default dashboard language: "en" or "ar".
    pub language: String,
    /// Default theme: "system", "light" or "dark".
    pub theme: String,
}
impl Default for General {
    fn default() -> Self {
        Self { server_name: "HKMCP Hub".into(), language: "en".into(), theme: "system".into() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Network {
    pub bind: String,
    pub port: u16,
    /// Serve MCP on its own port. 0 shares the dashboard port.
    pub mcp_port: u16,
    pub mcp_path: String,
    /// Public address, such as https://hub.example.com. Empty means "use the request's Host".
    pub public_url: String,
    pub tls: Tls,
    /// Reverse proxies whose X-Forwarded-* headers are believed.
    pub trusted_proxies: Vec<String>,
    /// Client addresses that may connect. Empty means any.
    pub allowed_ips: Vec<String>,
    /// Extra browser origins that may call the API and MCP endpoints.
    pub allowed_origins: Vec<String>,
}
impl Default for Network {
    fn default() -> Self {
        Self {
            bind: "0.0.0.0".into(),
            port: 8030,
            mcp_port: 0,
            mcp_path: "/mcp".into(),
            public_url: String::new(),
            tls: Tls::Off,
            trusted_proxies: vec![],
            allowed_ips: vec![],
            allowed_origins: vec![],
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Tls {
    #[default]
    Off,
    /// A certificate this hub generates.
    SelfSigned,
    /// A certificate uploaded in the dashboard.
    Custom,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Security {
    pub session_hours: u32,
    pub login_attempts_per_minute: u32,
    /// Executables that connected servers may use, by name or absolute path.
    pub allowed_commands: Vec<String>,
    /// Package names that may be installed. `*` wildcards work. Empty means any approved package.
    pub allowed_packages: Vec<String>,
    /// Private networks that servers marked "allow LAN" may reach.
    pub lan_allowlist: Vec<String>,
    /// Let MCP clients such as ChatGPT and Claude sign in through OAuth.
    pub oauth_enabled: bool,
}
impl Default for Security {
    fn default() -> Self {
        Self {
            session_hours: 12,
            login_attempts_per_minute: 10,
            allowed_commands: ["npx", "node", "uvx", "uv", "python", "python3", "docker"].map(String::from).to_vec(),
            allowed_packages: vec![],
            lan_allowlist: ["127.0.0.0/8", "::1/128", "10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "fc00::/7"].map(String::from).to_vec(),
            oauth_enabled: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Gateway {
    pub connect_timeout_secs: u64,
    pub call_timeout_secs: u64,
    /// How long tool lists are trusted before the hub asks the server again.
    pub cache_secs: u64,
    pub max_concurrency: u32,
    /// Requests allowed to wait for a free slot before the hub answers "busy".
    pub max_queue: u32,
    pub per_server_concurrency: u32,
    /// Stop lazy servers after this much idle time. 0 keeps them running.
    pub idle_shutdown_secs: u64,
    pub health_interval_secs: u64,
    /// Consecutive transport failures that open a server's circuit breaker.
    pub breaker_threshold: u32,
    pub breaker_cooldown_secs: u64,
    pub max_body_mb: u32,
    pub tool_prefix: ToolPrefix,
}
impl Default for Gateway {
    fn default() -> Self {
        Self {
            connect_timeout_secs: 60,
            call_timeout_secs: 120,
            cache_secs: 300,
            max_concurrency: 512,
            max_queue: 1024,
            per_server_concurrency: 64,
            idle_shutdown_secs: 600,
            health_interval_secs: 60,
            breaker_threshold: 5,
            breaker_cooldown_secs: 30,
            max_body_mb: 16,
            tool_prefix: ToolPrefix::Always,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToolPrefix {
    /// `server__tool` for every tool. Names stay stable when servers are added.
    #[default]
    Always,
    /// Only tools whose names collide get a prefix.
    OnConflict,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Marketplace {
    pub auto_sync: bool,
    pub interval_minutes: u32,
    /// Upgrade installed servers without asking. Off by default.
    pub auto_upgrade: bool,
    /// Load logos from publishers' sites. This reveals your address to them.
    pub load_icons: bool,
}
impl Default for Marketplace {
    fn default() -> Self {
        Self { auto_sync: true, interval_minutes: 60, auto_upgrade: false, load_icons: true }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Logs {
    /// error, warn, info, debug
    pub level: String,
    pub request_log_days: u32,
    pub audit_log_days: u32,
    pub file_days: u32,
}
impl Default for Logs {
    fn default() -> Self {
        Self { level: "info".into(), request_log_days: 14, audit_log_days: 180, file_days: 14 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Backup {
    pub scheduled: bool,
    pub interval_hours: u32,
    pub keep: u32,
}
impl Default for Backup {
    fn default() -> Self {
        Self { scheduled: true, interval_hours: 24, keep: 7 }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Updates {
    pub check: bool,
    /// A GitHub repository or the address of a signed `latest.json`. Empty means the hub's own repository.
    pub feed_url: String,
}

/// How the hub's own services show their tools to AI apps.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Tools {
    /// For every service that has no mode of its own. Custom needs a choice, so it is not possible here.
    pub mode: Mode,
    pub ssh: Exposure,
    pub windows: Exposure,
    pub computer: Exposure,
    pub esxi: Exposure,
    pub synology: Exposure,
    pub infrastructure: Exposure,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Exposure {
    pub mode: Choice,
    /// What the Custom mode shows: names of grouped or single tools.
    pub picked: BTreeSet<String>,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Choice {
    /// The mode that is set for all services.
    #[default]
    Default,
    Compact,
    Full,
    Both,
    Custom,
}
impl Tools {
    pub const SERVICES: [&str; 6] = ["ssh", "windows", "computer", "esxi", "synology", "infrastructure"];
    fn of(&self, service: &str) -> &Exposure {
        match service {
            "ssh" => &self.ssh,
            "windows" => &self.windows,
            "computer" => &self.computer,
            "esxi" => &self.esxi,
            "synology" => &self.synology,
            _ => &self.infrastructure,
        }
    }
    pub fn mode(&self, service: &str) -> Mode {
        match self.of(service).mode {
            Choice::Default => self.mode,
            Choice::Compact => Mode::Compact,
            Choice::Full => Mode::Full,
            Choice::Both => Mode::Both,
            Choice::Custom => Mode::Custom,
        }
    }
    pub fn picked(&self, service: &str) -> &BTreeSet<String> {
        &self.of(service).picked
    }
}
/// Brings what older versions stored into today's form.
fn upgrade(v: &mut serde_json::Value) {
    if !v.is_object() || !v["tools"].is_null() {
        return;
    }
    let mut tools = serde_json::json!({});
    for m in ["ssh", "windows"] {
        if let Some(mode @ ("full" | "both")) = v["native"][format!("{m}_mode")].as_str() {
            tools[m] = serde_json::json!({"mode": mode});
        }
    }
    if v["computer"]["advanced_tools"] == true {
        tools["computer"] = serde_json::json!({"mode": "full"});
    }
    v["tools"] = tools;
}

/// The services that the hub manages itself.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Native {
    /// Kinds of operations that are turned off for everyone.
    pub ssh_categories_off: Vec<Category>,
    pub windows_categories_off: Vec<Category>,
    pub esxi_categories_off: Vec<Category>,
    pub synology_categories_off: Vec<Category>,
    pub connect_timeout_secs: u64,
    pub command_timeout_secs: u64,
    pub keepalive_secs: u64,
    /// 0 keeps connections open.
    pub idle_minutes: u64,
    /// How long an unused PowerShell session stays open. 0 keeps it as long as the connection.
    pub shell_idle_minutes: u64,
    pub refresh_secs: u32,
    pub max_parallel: u32,
    pub max_output_kb: u32,
    pub max_transfer_mb: u32,
    pub approval_minutes: u32,
    /// How long a tool call waits for a decision before it answers "approval needed".
    pub approval_wait_secs: u64,
    pub activity_days: u32,
}
impl Default for Native {
    fn default() -> Self {
        Self {
            ssh_categories_off: vec![],
            windows_categories_off: vec![],
            esxi_categories_off: vec![],
            synology_categories_off: vec![],
            connect_timeout_secs: 10,
            command_timeout_secs: 60,
            keepalive_secs: 30,
            idle_minutes: 10,
            shell_idle_minutes: 5,
            refresh_secs: 15,
            max_parallel: 4,
            max_output_kb: 1024,
            max_transfer_mb: 1024,
            approval_minutes: 15,
            approval_wait_secs: 25,
            activity_days: 90,
        }
    }
}
impl Native {
    pub fn categories_off(&self, m: Manager) -> &[Category] {
        match m {
            Manager::Ssh => &self.ssh_categories_off,
            Manager::Windows => &self.windows_categories_off,
            Manager::Esxi => &self.esxi_categories_off,
            Manager::Synology => &self.synology_categories_off,
            Manager::Infrastructure => &[],
        }
    }
}

/// The Computer Use Manager.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Computer {
    /// How long one request may work.
    pub execute_timeout_secs: u64,
    /// How long a request waits while another one uses the same computer.
    pub queue_secs: u64,
    /// Longest side of a picture for AI apps.
    pub shot_side: u32,
    pub shot_quality: u8,
    /// How long a pairing code is valid.
    pub pairing_minutes: u32,
}
impl Default for Computer {
    fn default() -> Self {
        Self { execute_timeout_secs: 120, queue_secs: 30, shot_side: 1280, shot_quality: 70, pairing_minutes: 10 }
    }
}

fn parse_nets(items: &[String], what: &str) -> Result<Vec<IpNet>> {
    items.iter().map(|s| parse_net(s).with_what(what, s)).collect()
}
trait WithWhat<T> {
    fn with_what(self, what: &str, s: &str) -> Result<T>;
}
impl<T> WithWhat<T> for Option<T> {
    fn with_what(self, what: &str, s: &str) -> Result<T> {
        self.context(format!("{what}: \"{s}\" is not an IP address or network"))
    }
}
pub fn parse_net(s: &str) -> Option<IpNet> {
    let s = s.trim();
    s.parse::<IpNet>().ok().or_else(|| s.parse::<IpAddr>().ok().map(IpNet::from))
}

impl Network {
    /// The address of the dashboard on this machine.
    pub fn local_url(&self) -> String {
        let host = match self.bind.as_str() {
            "0.0.0.0" => "127.0.0.1".to_string(),
            "::" => "[::1]".into(),
            b if b.contains(':') => format!("[{b}]"),
            b => b.into(),
        };
        format!("{}://{host}:{}", if self.tls == Tls::Off { "http" } else { "https" }, self.port)
    }
}

impl Settings {
    pub async fn load(pool: &SqlitePool) -> Result<Self> {
        let row: Option<(String,)> = sqlx::query_as("SELECT value FROM settings WHERE key='settings'").fetch_optional(pool).await?;
        match row {
            Some((v,)) => {
                // Unknown fields come from a newer version or an old backup; drop them instead of refusing to start.
                let mut stored: serde_json::Value = serde_json::from_str(&v)?;
                upgrade(&mut stored);
                let mut base = serde_json::to_value(Self::default())?;
                merge_known(&mut base, &stored);
                Ok(serde_json::from_value(base)?)
            }
            None => Ok(Self::default()),
        }
    }

    pub async fn save(&self, pool: &SqlitePool, user: Option<&str>) -> Result<()> {
        let v = serde_json::to_string(self)?;
        let mut tx = crate::db::write(pool).await?;
        sqlx::query(
            "INSERT INTO settings_history(created_at,user,value)
             SELECT ?,?,value FROM settings WHERE key='settings' AND value<>?",
        )
        .bind(now_ms())
        .bind(user)
        .bind(&v)
        .execute(&mut *tx)
        .await?;
        sqlx::query("INSERT INTO settings(key,value) VALUES('settings',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
            .bind(&v)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM settings_history WHERE id NOT IN (SELECT id FROM settings_history ORDER BY id DESC LIMIT 50)").execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    pub fn validate(&self) -> Result<()> {
        let n = &self.network;
        n.bind.parse::<IpAddr>().context(format!("\"{}\" is not an IP address", n.bind))?;
        if n.port == 0 {
            bail!("The dashboard port must be between 1 and 65535");
        }
        if n.mcp_port == n.port {
            bail!("Use 0 to share the dashboard port, or choose a different MCP port");
        }
        let p = &n.mcp_path;
        let ok_path = p.starts_with('/')
            && p.len() > 1
            && !p.ends_with('/')
            && p.split('/').skip(1).all(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')));
        if !ok_path {
            bail!("The MCP path must look like /mcp, using letters, digits, - and _");
        }
        if ["/api", "/health", "/oauth", "/assets", "/.well-known"].iter().any(|r| p == r || p.starts_with(&format!("{r}/"))) {
            bail!("{p} is reserved by the hub");
        }
        if !n.public_url.is_empty() {
            let u = url::Url::parse(&n.public_url).context("Public URL")?;
            if !matches!(u.scheme(), "http" | "https") || u.host().is_none() || u.path() != "/" || u.query().is_some() {
                bail!("The public URL must look like https://hub.example.com, with no path");
            }
        }
        parse_nets(&n.trusted_proxies, "Trusted proxies")?;
        parse_nets(&n.allowed_ips, "Allowed IPs")?;
        parse_nets(&self.security.lan_allowlist, "LAN allowlist")?;
        for o in &n.allowed_origins {
            let u = url::Url::parse(o).context(format!("Origin \"{o}\""))?;
            if u.origin().ascii_serialization() != *o {
                bail!("Origin \"{o}\" must look like https://app.example.com");
            }
        }
        for c in &self.security.allowed_commands {
            if c.trim().is_empty() || c.contains(['\0', '\n']) {
                bail!("Allowed commands cannot be empty");
            }
        }
        let g = &self.gateway;
        let range = |v: u64, lo: u64, hi: u64, what: &str| -> Result<()> {
            if v < lo || v > hi {
                bail!("{what} must be between {lo} and {hi}");
            }
            Ok(())
        };
        range(g.connect_timeout_secs, 1, 600, "Connection timeout")?;
        range(g.call_timeout_secs, 1, 86400, "Execution timeout")?;
        range(g.cache_secs, 5, 86400, "Cache duration")?;
        range(g.max_concurrency.into(), 1, 100_000, "Maximum concurrency")?;
        range(g.max_queue.into(), 0, 100_000, "Queue length")?;
        range(g.per_server_concurrency.into(), 1, 10_000, "Concurrency per server")?;
        range(g.idle_shutdown_secs, 0, 604_800, "Idle shutdown")?;
        range(g.health_interval_secs, 5, 86400, "Health check interval")?;
        range(g.breaker_threshold.into(), 1, 1000, "Circuit breaker threshold")?;
        range(g.breaker_cooldown_secs, 1, 3600, "Circuit breaker cooldown")?;
        range(g.max_body_mb.into(), 1, 512, "Maximum request size")?;
        range(self.security.session_hours.into(), 1, 720, "Session length")?;
        range(self.security.login_attempts_per_minute.into(), 1, 1000, "Login attempts")?;
        range(self.marketplace.interval_minutes.into(), 15, 10_080, "Marketplace refresh interval")?;
        range(self.logs.request_log_days.into(), 1, 3650, "Request log retention")?;
        range(self.logs.audit_log_days.into(), 1, 3650, "Audit log retention")?;
        range(self.logs.file_days.into(), 1, 365, "Log file retention")?;
        range(self.backup.interval_hours.into(), 1, 8760, "Backup interval")?;
        range(self.backup.keep.into(), 1, 365, "Backups to keep")?;
        if self.tools.mode == Mode::Custom {
            bail!("Choose the Custom mode for one service, not as the default of all");
        }
        for s in Tools::SERVICES {
            for name in self.tools.picked(s) {
                let known = match Manager::parse(s) {
                    Some(m) => crate::native::ops::known_tool(m, name),
                    None => crate::computer::tools::all().iter().any(|t| t.name == *name),
                };
                if !known && !crate::native::ops::gone(name) {
                    bail!("\"{name}\" is not a tool of this service");
                }
            }
        }
        let n = &self.native;
        range(n.connect_timeout_secs, 1, 300, "Connection timeout")?;
        range(n.command_timeout_secs, 1, 3600, "Command timeout")?;
        range(n.keepalive_secs, 0, 3600, "Keep-alive")?;
        range(n.idle_minutes, 0, 10_080, "Idle disconnect")?;
        range(n.shell_idle_minutes, 0, 10_080, "PowerShell session idle time")?;
        range(n.refresh_secs.into(), 5, 3600, "Dashboard refresh")?;
        range(n.max_parallel.into(), 1, 64, "Parallel operations")?;
        range(n.max_output_kb.into(), 16, 16_384, "Command output")?;
        range(n.max_transfer_mb.into(), 1, 102_400, "File size limit")?;
        range(n.approval_minutes.into(), 1, 1440, "Time to approve")?;
        range(n.approval_wait_secs, 0, 300, "Waiting for approval")?;
        range(n.activity_days.into(), 1, 3650, "History retention")?;
        let c = &self.computer;
        range(c.execute_timeout_secs, 5, 3600, "Time limit of a request")?;
        range(c.queue_secs, 0, 600, "Waiting for a busy computer")?;
        range(c.shot_side.into(), 320, 7680, "Size of a picture")?;
        range(c.shot_quality.into(), 20, 100, "Quality of a picture")?;
        range(c.pairing_minutes.into(), 1, 60, "Time to pair")?;
        if !["error", "warn", "info", "debug"].contains(&self.logs.level.as_str()) {
            bail!("Log level must be error, warn, info or debug");
        }
        if !["en", "ar"].contains(&self.general.language.as_str()) {
            bail!("Language must be en or ar");
        }
        if !["system", "light", "dark"].contains(&self.general.theme.as_str()) {
            bail!("Theme must be system, light or dark");
        }
        if self.general.server_name.trim().is_empty() || self.general.server_name.len() > 80 {
            bail!("The server name must have 1 to 80 characters");
        }
        if !self.updates.feed_url.is_empty() {
            let u = url::Url::parse(&self.updates.feed_url).context("Update feed")?;
            let local = matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
            if u.scheme() != "https" && !local {
                bail!("The update feed must use https");
            }
        }
        Ok(())
    }

    pub fn trusted_proxies(&self) -> Vec<IpNet> {
        parse_nets(&self.network.trusted_proxies, "").unwrap_or_default()
    }
    pub fn allowed_ips(&self) -> Vec<IpNet> {
        parse_nets(&self.network.allowed_ips, "").unwrap_or_default()
    }
    pub fn lan_allowlist(&self) -> Vec<IpNet> {
        parse_nets(&self.security.lan_allowlist, "").unwrap_or_default()
    }
}

/// Copies values from `from` into `into` where `into` already has the key.
fn merge_known(into: &mut serde_json::Value, from: &serde_json::Value) {
    use serde_json::Value::Object;
    if let (Object(a), Object(b)) = (into, from) {
        for (k, v) in a.iter_mut() {
            match b.get(k) {
                Some(n) if v.is_object() && n.is_object() => merge_known(v, n),
                Some(n) if std::mem::discriminant(v) == std::mem::discriminant(n) => *v = n.clone(),
                _ => {}
            }
        }
    }
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid() {
        let s = Settings::default();
        s.validate().unwrap();
        assert_eq!((s.network.bind.as_str(), s.network.port), ("0.0.0.0", 8030));
    }

    #[test]
    fn rejects_bad_network() {
        for f in [
            |n: &mut Network| n.bind = "nope".into(),
            |n: &mut Network| n.port = 0,
            |n: &mut Network| n.mcp_port = 8030,
            |n: &mut Network| n.mcp_path = "/api/x".into(),
            |n: &mut Network| n.mcp_path = "/a/../b".into(),
            |n: &mut Network| n.public_url = "https://x.com/path".into(),
            |n: &mut Network| n.allowed_ips = vec!["300.1.1.1".into()],
            |n: &mut Network| n.allowed_origins = vec!["https://a.com/".into()],
        ] {
            let mut s = Settings::default();
            f(&mut s.network);
            assert!(s.validate().is_err(), "{:?}", s.network);
        }
    }

    #[test]
    fn old_tool_settings_are_kept() {
        let mut v = serde_json::json!({"native": {"ssh_mode": "full", "windows_mode": "compact"}, "computer": {"advanced_tools": true}});
        upgrade(&mut v);
        let mut base = serde_json::to_value(Settings::default()).unwrap();
        merge_known(&mut base, &v);
        let s: Settings = serde_json::from_value(base).unwrap();
        assert_eq!(["ssh", "windows", "computer", "esxi"].map(|m| s.tools.mode(m)), [Mode::Full, Mode::Compact, Mode::Full, Mode::Compact]);
        let mut s = Settings::default();
        s.tools.ssh = Exposure { mode: Choice::Custom, picked: ["ssh_files".to_string(), "ssh_cpu_usage".into()].into() };
        s.validate().unwrap();
        // Synology Photos was only in 0.15.0.
        s.tools.synology.picked.insert("synology_photos_list".into());
        s.native.synology_categories_off = serde_json::from_str("[\"photos\"]").unwrap();
        s.validate().unwrap();
        s.tools.ssh.picked.insert("windows_files".into());
        assert!(s.validate().is_err());
    }

    #[test]
    fn merge_ignores_unknown_and_mistyped() {
        let mut a = serde_json::json!({"x": {"p": 1}, "s": "a"});
        merge_known(&mut a, &serde_json::json!({"x": {"p": 2, "q": 3}, "s": 5, "z": 1}));
        assert_eq!(a, serde_json::json!({"x": {"p": 2}, "s": "a"}));
    }
}
