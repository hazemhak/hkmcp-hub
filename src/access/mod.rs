//! Secure Access: Tailscale and Cloudflare Tunnel on the computer the hub runs on.
//!
//! The hub has no system rights. What needs them is a fixed list of actions, `Op`, that a small root service
//! (`helper.rs`) carries out. Reading the state of both programs needs no rights and happens here.
pub mod cloudflare;
#[cfg(target_os = "linux")]
pub mod helper;
pub mod tailscale;

use crate::{
    app::Hub,
    bail, crypto,
    error::anyhow_lite::{Context, Result},
    settings::now_ms,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

/// Proves to the root service that a request comes from the hub. Programs that the hub starts for MCP servers run as the
/// same user, but they cannot open the hub's data folder.
pub const KEY_FILE: &str = "access.key";
pub const SOCKET: &str = "/run/hkmcp-hub-access.sock";
/// The service that runs the hub's own tunnel.
pub const TUNNEL_UNIT: &str = "hkmcp-hub-tunnel.service";
/// Where the hub's tunnel reports its state, on this computer only.
pub const TUNNEL_METRICS: &str = "127.0.0.1:20299";
/// Time to say that a risky change works, before it is undone.
pub const UNDO_SECS: u64 = 60;
pub const AT_REQUEST: &str = "at your request";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Program {
    Tailscale,
    Cloudflared,
}
impl Program {
    pub fn name(self) -> &'static str {
        match self {
            Self::Tailscale => "tailscale",
            Self::Cloudflared => "cloudflared",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    Tailscale,
    /// The tunnel that the hub made.
    Tunnel,
    /// A tunnel service that somebody installed by hand.
    OtherTunnel,
}
impl Unit {
    pub fn name(self) -> &'static str {
        match self {
            Self::Tailscale => "tailscaled.service",
            Self::Tunnel => TUNNEL_UNIT,
            Self::OtherTunnel => "cloudflared.service",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Start,
    Stop,
    Restart,
}

/// Settings of Tailscale on this computer. Only those that are present change.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Prefs {
    /// Empty uses the name of the computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
    /// Use the networks that other devices share.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accept_routes: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accept_dns: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offer_exit_node: Option<bool>,
    /// Networks around this computer that other devices may reach.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<Vec<String>>")]
    pub share_routes: Option<Vec<ipnet::IpNet>>,
    /// The address of an exit node. Empty uses none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_node: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_node_lan: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shields_up: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_update: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Mount {
    pub path: String,
    /// `http://127.0.0.1:<port>`, or `https+insecure` for a hub with its own certificate.
    pub target: String,
}

/// Everything the root service does. It checks each value again, because it cannot know who filled it in.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    Install {
        program: Program,
    },
    Update {
        program: Program,
    },
    /// `forget` also removes the sign-in of this computer.
    Uninstall {
        program: Program,
        forget: bool,
    },
    Service {
        unit: Unit,
        action: Action,
    },
    Log {
        unit: Unit,
        lines: u16,
    },
    Up {
        reauth: bool,
        auth_key: Option<String>,
    },
    Down,
    Logout,
    Accounts,
    Switch {
        account: String,
    },
    ForgetAccount {
        account: String,
    },
    Set {
        prefs: Prefs,
        forwarding: Option<bool>,
    },
    Serve {
        public: bool,
        port: u16,
        mounts: Vec<Mount>,
    },
    ServeOff {
        port: u16,
        paths: Vec<String>,
    },
    Tunnel {
        token: String,
    },
    TunnelRemove,
}

/// Lets the tests use stand-ins for both programs, the root service and the providers. Not part of release builds.
pub(crate) fn test_dir() -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    return std::env::var_os("HKMCP_TEST_ACCESS").map(PathBuf::from);
    #[cfg(not(debug_assertions))]
    None
}
pub(crate) fn base_url(_test: &str, real: &str) -> String {
    #[cfg(debug_assertions)]
    if let Ok(v) = std::env::var(_test) {
        return v;
    }
    real.into()
}
fn socket() -> PathBuf {
    test_dir().map_or_else(|| SOCKET.into(), |d| d.join("access.sock"))
}
pub(crate) fn search_path() -> String {
    let usual = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:/snap/bin";
    test_dir().map_or_else(|| usual.into(), |d| format!("{}:{usual}", d.join("bin").display()))
}
/// `None` on other systems too: nothing here can control the programs there, so the pages only explain what to do.
pub fn find(program: &str) -> Option<PathBuf> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    which::which_in(program, Some(search_path()), "/").ok()
}

#[derive(Debug, Clone, Serialize)]
pub struct Job {
    pub id: String,
    pub program: Program,
    /// install, update or uninstall
    pub action: &'static str,
    pub lines: Vec<String>,
    pub started_at: i64,
    pub done: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Undo {
    pub id: String,
    pub expires_at: i64,
    #[serde(skip)]
    op: Op,
}

#[derive(Debug, Clone, Serialize)]
pub struct Undone {
    pub at: i64,
    pub error: Option<String>,
}

pub struct Access {
    key: String,
    pub job: Mutex<Option<Job>>,
    pub undo: Mutex<Option<Undo>>,
    /// The last risky change went back by itself, or could not.
    pub undone: Mutex<Option<Undone>>,
    /// One change at a time.
    pub one: tokio::sync::Mutex<()>,
    pub(crate) oauth: Mutex<Option<(String, i64)>>,
}

impl Access {
    pub fn new(data_dir: &Path) -> Result<Self> {
        let key = crypto::random_token();
        if cfg!(target_os = "linux") {
            crypto::write_private(&data_dir.join(KEY_FILE), key.as_bytes())?;
        }
        Ok(Self { key, job: Default::default(), undo: Default::default(), undone: Default::default(), one: Default::default(), oauth: Default::default() })
    }

    /// The root service is there to be asked.
    pub fn ready(&self) -> bool {
        cfg!(target_os = "linux") && socket().exists()
    }

    /// Asks the root service. `line` gets what the programs print meanwhile.
    #[cfg(target_os = "linux")]
    pub async fn ask(&self, op: &Op, limit: Duration, mut line: impl FnMut(&str)) -> Result<String> {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        if !self.ready() {
            bail!("The service for system changes is not installed. Install the hub's .deb package once more");
        }
        let work = async {
            let s = tokio::net::UnixStream::connect(socket()).await.context("the service for system changes does not answer")?;
            let (r, mut w) = s.into_split();
            let mut ask = serde_json::to_vec(&json!({"key": self.key, "request": op}))?;
            ask.push(b'\n');
            w.write_all(&ask).await?;
            let mut r = BufReader::new(r).lines();
            while let Some(l) = r.next_line().await? {
                let v: Value = serde_json::from_str(&l)?;
                if let Some(l) = v["line"].as_str() {
                    line(l);
                } else if let Some(e) = v["error"].as_str() {
                    bail!("{e}");
                } else if let Some(o) = v["output"].as_str() {
                    return Ok(o.to_string());
                }
            }
            bail!("The service for system changes ended early. See: journalctl -u hkmcp-hub-access")
        };
        match tokio::time::timeout(limit, work).await {
            Ok(r) => r,
            Err(_) => bail!("This took too long. Load the page again to see what changed"),
        }
    }
    #[cfg(not(target_os = "linux"))]
    pub async fn ask(&self, _: &Op, _: Duration, _: impl FnMut(&str)) -> Result<String> {
        let _ = &self.key;
        bail!("This is available on Linux only")
    }

    /// Installs, updates or removes a program in the background.
    pub fn start_job(hub: &Arc<Hub>, program: Program, action: &'static str, op: Op) -> Result<Job> {
        let job = Job { id: crypto::new_id(), program, action, lines: vec![], started_at: now_ms(), done: false, error: None };
        {
            let mut j = hub.access.job.lock().unwrap();
            if j.as_ref().is_some_and(|j| !j.done) {
                bail!("Another installation is running");
            }
            *j = Some(job.clone());
        }
        let hub = hub.clone();
        tokio::spawn(async move {
            let _one = hub.access.one.lock().await;
            let r = hub
                .access
                .ask(&op, Duration::from_secs(900), |l| {
                    if let Some(j) = hub.access.job.lock().unwrap().as_mut() {
                        j.lines.push(l.chars().take(300).collect());
                        let extra = j.lines.len().saturating_sub(200);
                        j.lines.drain(..extra);
                    }
                })
                .await;
            if let Err(e) = &r {
                tracing::warn!(target: "hub::access", "{action} of {} failed: {e}", program.name());
            }
            if let Some(j) = hub.access.job.lock().unwrap().as_mut() {
                j.done = true;
                j.error = r.err().map(|e| e.to_string());
            }
        });
        Ok(job)
    }

    /// Undoes a change by itself unless somebody confirms it. The person may have lost the connection by it.
    pub fn undo_later(hub: &Arc<Hub>, op: Op) -> Undo {
        let u = Undo { id: crypto::random_token(), expires_at: now_ms() + UNDO_SECS as i64 * 1000, op };
        *hub.access.undo.lock().unwrap() = Some(u.clone());
        *hub.access.undone.lock().unwrap() = None;
        let (hub, id) = (hub.clone(), u.id.clone());
        tokio::spawn(async move {
            tokio::select! {
                () = tokio::time::sleep(Duration::from_secs(UNDO_SECS)) => {}
                // A hub that stops must not leave a change that nobody confirmed.
                () = hub.stop.cancelled() => {}
            }
            let _ = Self::undo_now(&hub, &id, "not confirmed within 60 seconds").await;
        });
        u
    }
    fn take_undo(&self, id: &str) -> Option<Undo> {
        let mut u = self.undo.lock().unwrap();
        if u.as_ref().is_some_and(|u| crypto::ct_eq(&u.id, id)) { u.take() } else { None }
    }
    pub fn keep(&self, id: &str) -> bool {
        self.take_undo(id).is_some()
    }
    pub async fn undo_now(hub: &Arc<Hub>, id: &str, why: &str) -> Result<bool> {
        let Some(u) = hub.access.take_undo(id) else { return Ok(false) };
        let _one = hub.access.one.lock().await;
        let r = hub.access.ask(&u.op, Duration::from_secs(60), |_| {}).await;
        match &r {
            Ok(_) => tracing::warn!(target: "hub::access", "the Tailscale change was undone: {why}"),
            Err(e) => tracing::error!(target: "hub::access", "the Tailscale change could not be undone: {e}"),
        }
        if r.is_err() || why != AT_REQUEST {
            *hub.access.undone.lock().unwrap() = Some(Undone { at: now_ms(), error: r.as_ref().err().map(ToString::to_string) });
        }
        hub.audit(None, "access.undo", "tailscale", why, None, r.is_ok()).await;
        r.map(|_| true)
    }
}

/// Runs a program that only reads. Its arguments are never text for a shell.
pub(crate) async fn read(program: &str, args: &[&str]) -> Result<String> {
    let Some(p) = find(program) else { bail!("{program} is not installed") };
    let run = tokio::process::Command::new(p).args(args).env("LC_ALL", "C").stdin(std::process::Stdio::null()).kill_on_drop(true).output();
    let Ok(o) = tokio::time::timeout(Duration::from_secs(15), run).await else { bail!("{program} does not answer") };
    let o = o?;
    if !o.status.success() {
        bail!("{}", String::from_utf8_lossy(&o.stderr).trim().chars().take(500).collect::<String>());
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

/// The version that apt offers. Without a ready cache apt reads all its lists, which takes seconds on some computers. So
/// the answer is kept for a while, and the page does not wait long for it: a later look at the page has it.
async fn offered(program: Program, package: &str) -> Option<String> {
    type Known = (std::time::Instant, String, Option<String>);
    static KNOWN: Mutex<[Option<Known>; 2]> = Mutex::new([None, None]);
    let slot = program as usize;
    {
        let mut known = KNOWN.lock().unwrap();
        if let Some((at, of, latest)) = &known[slot]
            && of == package
            && at.elapsed() < Duration::from_secs(600)
        {
            return latest.clone();
        }
        known[slot] = Some((std::time::Instant::now(), package.into(), None));
    }
    let of = package.to_string();
    let look = tokio::spawn(async move {
        let t = read("apt-cache", &["policy", program.name()]).await.ok()?;
        let latest = t.lines().find_map(|l| l.trim().strip_prefix("Candidate: ")).map(String::from);
        let mut known = KNOWN.lock().unwrap();
        // The program may have been updated in the meantime.
        if let Some(k) = known[slot].as_mut().filter(|k| k.1 == of) {
            k.2 = latest.clone();
        }
        latest
    });
    tokio::time::timeout(Duration::from_secs(1), look).await.ok()?.ok()?
}

/// What the page says about a program and its service.
pub(crate) async fn installed(program: Program, unit: Unit) -> Value {
    let name = program.name();
    let path = find(name);
    let packaged = async { read("dpkg-query", &["-W", "-f=${Version}", name]).await.ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty()) };
    let (package, service) = tokio::join!(packaged, service(unit));
    let latest = match &package {
        Some(p) => offered(program, p).await,
        None => None,
    };
    let latest = latest.filter(|v| v != "(none)" && package.as_ref().is_some_and(|p| p != v));
    json!({"installed": path.is_some(), "package": package, "latest": latest, "service": service})
}
pub(crate) async fn service(unit: Unit) -> Value {
    let t = read("systemctl", &["show", "-p", "LoadState,ActiveState,SubState,UnitFileState,ActiveEnterTimestamp", unit.name()]).await.unwrap_or_default();
    let get = |k: &str| t.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')).unwrap_or("").to_string();
    json!({"exists": get("LoadState") == "loaded", "state": get("ActiveState"), "detail": get("SubState"), "enabled": get("UnitFileState") == "enabled"})
}

/// Why this computer cannot install the programs from here. `None` when it can.
pub fn unsupported() -> Option<&'static str> {
    if std::env::var_os("HKMCP_DOCKER").is_some() {
        return Some("docker");
    }
    if !cfg!(target_os = "linux") {
        return Some("system");
    }
    if test_dir().is_none() && distribution().is_none() { Some("distribution") } else { None }
}
/// The code name of an Ubuntu release, such as "noble".
pub fn distribution() -> Option<String> {
    let t = std::fs::read_to_string("/etc/os-release").ok()?;
    let get = |k: &str| t.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')).map(|v| v.trim_matches('"').to_string());
    let name = get("VERSION_CODENAME").filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_lowercase()));
    if get("ID")? == "ubuntu" { name } else { None }
}

/// Where programs on this computer reach the hub. With a separate MCP port the MCP path leads there.
pub fn mounts(hub: &Hub) -> Result<Vec<Mount>> {
    let s = hub.settings.load();
    let n = &s.network;
    let ip: std::net::IpAddr = n.bind.parse()?;
    if !(ip.is_unspecified() || ip == std::net::Ipv4Addr::LOCALHOST) {
        bail!("The hub listens on {ip} only, so programs on this computer cannot pass visitors to it. Set the address to 0.0.0.0 under Settings, Network");
    }
    let scheme = if n.tls == crate::settings::Tls::Off { "http" } else { "https+insecure" };
    let mut m = vec![Mount { path: "/".into(), target: format!("{scheme}://127.0.0.1:{}", n.port) }];
    if n.mcp_port != 0 {
        m.push(Mount { path: n.mcp_path.clone(), target: format!("{scheme}://127.0.0.1:{}{}", n.mcp_port, n.mcp_path) });
    }
    Ok(m)
}

async fn save_network(hub: &Arc<Hub>, user: &str, f: impl FnOnce(&mut crate::settings::Network) -> bool) -> Result<bool> {
    let _one = hub.admin_lock.lock().await;
    if hub.net.pending.lock().unwrap().is_some() {
        bail!("Confirm or cancel the network change first");
    }
    let mut s = (*hub.settings.load_full()).clone();
    if !f(&mut s.network) {
        return Ok(false);
    }
    s.validate()?;
    s.save(&hub.db, Some(user)).await?;
    hub.update_settings(|x| x.network = s.network);
    Ok(true)
}

/// Visitors through both programs reach the hub from this computer itself, which the hub always lets in. This makes it
/// read the real address, so the list of allowed addresses and the sign-in limit count for each visitor.
pub async fn trust_this_computer(hub: &Arc<Hub>, user: &str) -> Result<bool> {
    save_network(hub, user, |n| {
        let mut changed = false;
        for a in ["127.0.0.1/32", "::1/128"] {
            let ip: ipnet::IpNet = a.parse().expect("a network");
            let known = n.trusted_proxies.iter().any(|t| t.parse::<ipnet::IpNet>().is_ok_and(|t| t.contains(&ip)) || t.parse() == Ok(ip.addr()));
            if !known {
                n.trusted_proxies.push(a.into());
                changed = true;
            }
        }
        changed
    })
    .await
}
pub async fn set_public_url(hub: &Arc<Hub>, user: &str, url: &str) -> Result<bool> {
    save_network(hub, user, |n| std::mem::replace(&mut n.public_url, url.into()) != url).await
}
/// An address that stops working must not stay the hub's public address.
pub async fn clear_public_url(hub: &Arc<Hub>, user: &str, host: &str) -> Result<bool> {
    save_network(hub, user, |n| {
        let same = url::Url::parse(&n.public_url).is_ok_and(|u| u.host_str() == Some(host));
        if same {
            n.public_url.clear();
        }
        same
    })
    .await
}

/// Values in the settings table that belong to this module. Secrets are sealed with the master key.
pub(crate) async fn stored<T: DeserializeOwned>(hub: &Hub, name: &str) -> Result<Option<T>> {
    let v: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key=?").bind(name).fetch_optional(&hub.db).await?;
    v.map(|v| Ok(serde_json::from_slice(&hub.key.open(name, &hex::decode(v)?)?)?)).transpose()
}
pub(crate) async fn store<T: Serialize>(hub: &Hub, name: &str, value: Option<&T>) -> Result<()> {
    let mut tx = crate::db::write(&hub.db).await?;
    match value {
        Some(v) => {
            let v = hex::encode(hub.key.seal(name, &serde_json::to_vec(v)?)?);
            sqlx::query("INSERT INTO settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
                .bind(name)
                .bind(v)
                .execute(&mut *tx)
                .await?;
        }
        None => {
            sqlx::query("DELETE FROM settings WHERE key=?").bind(name).execute(&mut *tx).await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

/// Opens one of the hub's https addresses the way a visitor does, with a check of its certificate.
pub async fn check(url: &str) -> Result<()> {
    let u = url::Url::parse(url)?;
    // Names of the Tailscale network lead to addresses inside it.
    let tailnet = u.host_str().is_some_and(|h| h.ends_with(".ts.net"));
    let policy = crate::net::ssrf::Policy { allow_lan: tailnet, lan: vec!["100.64.0.0/10".parse()?, "fd7a:115c:a1e0::/48".parse()?] };
    let c = crate::net::ssrf::client(policy, crate::net::ssrf::Redirects::SameOrigin, Duration::from_secs(10))?;
    let r = c.get(u.join("/health")?).timeout(Duration::from_secs(20)).send().await?;
    if !r.status().is_success() {
        bail!("The address answers with error {}", r.status().as_u16());
    }
    let v: Value = r.json().await.context("Something else than the hub answers there")?;
    if v["version"] != env!("CARGO_PKG_VERSION") {
        bail!("Something else than this hub answers there");
    }
    Ok(())
}

/// An error of a provider, in the provider's words.
pub(crate) fn said(who: &str, status: u16, text: Option<&str>) -> crate::error::ApiError {
    let text = text.map(|t| t.trim().chars().take(400).collect::<String>()).filter(|t| !t.is_empty());
    let m = match (status, text) {
        (401, _) => format!("{who} does not accept the key. It may have expired or been deleted. Enter a new one"),
        (403, t) => format!("{who} says that the key may not do this{}", t.map_or(String::new(), |t| format!(": {t}"))),
        (429, _) => format!("{who} got too many requests. Wait a minute and try again"),
        (_, Some(t)) => format!("{who}: {t}"),
        (s, None) => format!("{who} answered with error {s}"),
    };
    crate::error::ApiError::upstream(m)
}
