//! SSH connections, shared by both managers. One connection per server carries every command, session and transfer.
use super::{
    Fail, Native,
    target::{AuthKind, Secret, Target},
};
use crate::settings::now_ms;
use arc_swap::ArcSwap;
use russh::{
    ChannelMsg, Sig,
    client::{self, AuthResult, DisconnectReason, KeyboardInteractiveAuthResponse},
    keys::{Algorithm, HashAlg, PrivateKey, PrivateKeyWithHashAlg, PublicKey},
};
use serde::Serialize;
use serde_json::json;
use std::{
    borrow::Cow,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicI64, AtomicU32, Ordering},
    },
    task::{Context, Poll},
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

pub type Channel = russh::Channel<client::Msg>;

pub fn fingerprint(k: &PublicKey) -> String {
    k.fingerprint(HashAlg::Sha256).to_string()
}
fn openssh(k: &PublicKey) -> String {
    PublicKey::new(k.key_data().clone(), "").to_openssh().unwrap_or_default()
}
pub fn parse_host_key(s: &str) -> Result<PublicKey, Fail> {
    PublicKey::from_openssh(s).map_err(|_| Fail::invalid("this is not an SSH host key"))
}

pub fn load_key(text: &str, passphrase: Option<&str>) -> Result<PrivateKey, Fail> {
    let text = text.trim().replace("\r\n", "\n") + "\n";
    let encrypted = text.contains("ENCRYPTED") || PrivateKey::from_openssh(&text).is_ok_and(|k| k.is_encrypted());
    if encrypted && passphrase.is_none_or(str::is_empty) {
        return Err(Fail::new("bad_key", "This private key is protected. Enter its passphrase."));
    }
    let key = russh::keys::decode_secret_key(&text, passphrase.filter(|p| encrypted && !p.is_empty()));
    key.map_err(|_| {
        Fail::new(
            "bad_key",
            if encrypted {
                "The passphrase does not open this private key."
            } else {
                "This is not a private key the hub can read. Paste the whole file, in OpenSSH or PEM format."
            },
        )
    })
}

pub struct Client {
    expected: Option<PublicKey>,
    seen: Arc<Mutex<Option<PublicKey>>>,
    lost: CancellationToken,
}
impl client::Handler for Client {
    type Error = russh::Error;
    async fn check_server_key(&mut self, key: &russh::keys::PublicKeyOrCertificate) -> Result<bool, russh::Error> {
        let russh::keys::PublicKeyOrCertificate::PublicKey { key, .. } = key else { return Ok(false) };
        *self.seen.lock().unwrap() = Some(key.clone());
        // Nothing has been sent about the account yet, so an unknown server learns no password.
        Ok(self.expected.as_ref().is_some_and(|e| e.key_data() == key.key_data()))
    }
    async fn disconnected(&mut self, reason: DisconnectReason<russh::Error>) -> Result<(), russh::Error> {
        self.lost.cancel();
        match reason {
            DisconnectReason::ReceivedDisconnect(_) => Ok(()),
            DisconnectReason::Error(e) => Err(e),
        }
    }
}

/// One open, signed-in connection.
pub struct Link {
    handle: client::Handle<Client>,
    pub opened_at: i64,
    pub lost: CancellationToken,
}

fn net_fail(e: &std::io::Error, host: &str, port: u16) -> Fail {
    use std::io::ErrorKind as K;
    match e.kind() {
        K::ConnectionRefused => {
            Fail::new("refused", format!("{host} refused the connection on port {port}. Check the port, and that an SSH server runs there."))
        }
        K::HostUnreachable | K::NetworkUnreachable => Fail::new("unreachable", format!("{host} cannot be reached from the hub's network.")),
        K::TimedOut => Fail::new("timeout", format!("{host} did not answer on port {port} in time.")),
        K::ConnectionReset | K::UnexpectedEof | K::BrokenPipe => {
            Fail::new("closed", format!("{host} closed the connection. The server may limit who can connect."))
        }
        _ => Fail::new("network", format!("Cannot connect to {host}: {e}")),
    }
}
fn ssh_fail(e: russh::Error, host: &str, port: u16) -> Fail {
    match e {
        russh::Error::IO(e) => net_fail(&e, host, port),
        russh::Error::NoCommonAlgo { kind, .. } => {
            Fail::new("algorithms", format!("{host} only offers outdated encryption ({kind:?}) that the hub does not use."))
        }
        russh::Error::Version => Fail::new("not_ssh", format!("What answers on port {port} of {host} is not an SSH server.")),
        russh::Error::HUP | russh::Error::Disconnect | russh::Error::SendError => Fail::new("closed", format!("{host} closed the connection.")),
        russh::Error::ConnectionTimeout | russh::Error::KeepaliveTimeout | russh::Error::InactivityTimeout => {
            Fail::new("timeout", format!("{host} stopped answering."))
        }
        e => Fail::new("ssh", format!("SSH error with {host}: {e}")),
    }
}

/// Connects and signs in. The server's key is checked before anything about the account is sent.
pub async fn dial(t: &Target, secret: &Secret, connect_timeout: Duration, keepalive: Duration) -> Result<Link, Fail> {
    let work = async {
        let (host, port) = (t.host.as_str(), t.port);
        let mut stream = None;
        let mut last = None;
        let addrs = tokio::net::lookup_host((host, port)).await.map_err(|_| Fail::new("dns", format!("The name {host} cannot be found.")))?;
        for a in addrs {
            match tokio::net::TcpStream::connect(a).await {
                Ok(s) => {
                    stream = Some(s);
                    break;
                }
                Err(e) => last = Some(e),
            }
        }
        let stream = match (stream, last) {
            (Some(s), _) => s,
            (None, Some(e)) => return Err(net_fail(&e, host, port)),
            _ => return Err(Fail::new("dns", format!("The name {host} has no address."))),
        };
        let _ = stream.set_nodelay(true);
        let expected = t.host_key.as_deref().map(parse_host_key).transpose()?;
        let mut config = client::Config::default();
        config.nodelay = true;
        config.keepalive_max = 3;
        config.keepalive_interval = (!keepalive.is_zero()).then_some(keepalive);
        if let Some(k) = &expected {
            // Ask for the kind of key that is trusted, so a server with several kinds does not look changed.
            let same = |a: &Algorithm| match (a, k.algorithm()) {
                (Algorithm::Rsa { .. }, Algorithm::Rsa { .. }) => true,
                (a, b) => *a == b,
            };
            let (mut first, rest): (Vec<_>, Vec<_>) = config.preferred.key.iter().cloned().partition(same);
            first.extend(rest);
            config.preferred.key = Cow::Owned(first);
        }
        let (seen, lost) = (Arc::new(Mutex::new(None)), CancellationToken::new());
        let handler = Client { expected, seen: seen.clone(), lost: lost.clone() };
        let mut handle = match client::connect_stream(Arc::new(config), stream, handler).await {
            Ok(h) => h,
            Err(russh::Error::UnknownKey) => {
                let k = seen.lock().unwrap().clone().ok_or_else(|| Fail::new("ssh", "the server sent no host key"))?;
                let data = json!({"fingerprint": fingerprint(&k), "key": openssh(&k), "algorithm": k.algorithm().as_str()});
                return Err(match &t.host_key {
                    None => Fail::new("host_key_unknown", format!("The hub has not seen {host} before. An administrator has to confirm its fingerprint: {}", fingerprint(&k))).with(data),
                    Some(_) => Fail::new(
                        "host_key_changed",
                        format!("{host} has a different fingerprint than the trusted one: {}. This happens after a reinstallation, but also when someone intercepts the connection. An administrator has to review it.", fingerprint(&k)),
                    )
                    .with(data),
                });
            }
            Err(e) => return Err(ssh_fail(e, host, port)),
        };
        sign_in(&mut handle, t, secret).await?;
        Ok(Link { handle, opened_at: now_ms(), lost })
    };
    match tokio::time::timeout(connect_timeout, work).await {
        Ok(r) => r,
        Err(_) => Err(Fail::new("timeout", format!("{} did not answer within {} seconds.", t.host, connect_timeout.as_secs()))),
    }
}

async fn sign_in(h: &mut client::Handle<Client>, t: &Target, secret: &Secret) -> Result<(), Fail> {
    let user = t.username.as_str();
    let lost = |e| ssh_fail(e, &t.host, t.port);
    let result = match t.auth {
        AuthKind::Password => {
            let pw = secret.password.clone().ok_or_else(|| Fail::new("auth_failed", "No password is stored for this server."))?;
            let r = h.authenticate_password(user, pw.clone()).await.map_err(lost)?;
            let remaining = match &r {
                AuthResult::Failure { remaining_methods, .. } => remaining_methods.iter().any(|m| matches!(m, russh::MethodKind::KeyboardInteractive)),
                AuthResult::Success => false,
            };
            // Some servers, such as Synology's, only take a password as the answer to a question.
            if remaining { interactive(h, user, &pw).await.map_err(lost)? } else { r.success() }
        }
        AuthKind::Key => {
            let text = secret.key.as_deref().ok_or_else(|| Fail::new("auth_failed", "No private key is stored for this server."))?;
            let key = Arc::new(load_key(text, secret.passphrase.as_deref())?);
            let hash = if key.algorithm().is_rsa() { h.best_supported_rsa_hash().await.map_err(lost)?.flatten() } else { None };
            h.authenticate_publickey(user, PrivateKeyWithHashAlg::new(key, hash)).await.map_err(lost)?.success()
        }
        AuthKind::Agent => with_agent(h, user).await?,
    };
    if result {
        return Ok(());
    }
    Err(Fail::new("auth_failed", format!("{} did not accept the {} for {user}.", t.host, if t.auth == AuthKind::Password { "password" } else { "key" })))
}

async fn interactive(h: &mut client::Handle<Client>, user: &str, pw: &str) -> Result<bool, russh::Error> {
    let mut r = h.authenticate_keyboard_interactive_start(user, None::<String>).await?;
    for _ in 0..4 {
        r = match r {
            KeyboardInteractiveAuthResponse::Success => return Ok(true),
            KeyboardInteractiveAuthResponse::Failure { .. } => return Ok(false),
            KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                // Only a single hidden question is the password. A second factor cannot be answered by the hub.
                if prompts.len() > 1 || prompts.iter().any(|p| p.echo) {
                    return Ok(false);
                }
                h.authenticate_keyboard_interactive_respond(prompts.iter().map(|_| pw.to_string()).collect()).await?
            }
        };
    }
    Ok(false)
}

async fn with_agent(h: &mut client::Handle<Client>, user: &str) -> Result<bool, Fail> {
    use russh::keys::agent::client::AgentClient;
    let none = |_| Fail::new("agent", "No SSH agent is running for the account that runs the hub.");
    #[cfg(unix)]
    let mut agent = AgentClient::connect_env().await.map_err(none)?;
    #[cfg(windows)]
    let mut agent = AgentClient::connect_named_pipe(r"\\.\pipe\openssh-ssh-agent").await.map_err(none)?;
    let keys = agent.request_identities().await.map_err(|e| Fail::new("agent", format!("The SSH agent did not list its keys: {e}")))?;
    let hash = h.best_supported_rsa_hash().await.ok().flatten().flatten();
    for k in keys {
        let k = k.public_key().into_owned();
        let hash = if k.algorithm().is_rsa() { hash } else { None };
        if h.authenticate_publickey_with(user, k, hash, &mut agent).await.is_ok_and(|r| r.success()) {
            return Ok(true);
        }
    }
    Ok(false)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Disconnected,
    Connecting,
    Connected,
    Failed,
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub state: State,
    pub since: i64,
    pub code: Option<&'static str>,
    pub error: Option<String>,
    pub latency_ms: Option<f64>,
}

/// The running side of a configured server.
pub struct Host {
    pub target: ArcSwap<Target>,
    pub status: Mutex<Status>,
    link: tokio::sync::Mutex<Option<Arc<Link>>>,
    /// The signed-in session of a device with an API.
    pub session: tokio::sync::Mutex<Option<super::remote::Session>>,
    pub ops: Arc<Semaphore>,
    pub jobs: Arc<Semaphore>,
    pub limit: u32,
    pub used: AtomicI64,
    pub active: AtomicU32,
    /// Failed attempts in a row, and when the next one may start.
    failures: AtomicU32,
    retry_at: AtomicI64,
    pub reconnects: AtomicU32,
    pub facts: ArcSwap<Option<serde_json::Value>>,
    /// The last answer of the status check, for the dashboard's tables.
    pub sample: Mutex<Option<(i64, serde_json::Value)>>,
    pub sampling: tokio::sync::Mutex<()>,
    pub cpu: Mutex<Option<(Instant, Vec<u64>)>>,
    pub sftp: tokio::sync::Mutex<Option<(Arc<Link>, Arc<russh_sftp::client::SftpSession>)>>,
    pub shells: super::powershell::Pools,
    pub closed: CancellationToken,
    /// Someone closed the connection on purpose, so looking at the dashboard does not open it again.
    pub parked: AtomicBool,
    /// Set while testing settings that are not saved: the secret to use, and nothing is written about this host.
    pub trial: Option<Secret>,
}

pub struct InUse(Arc<Host>);
impl Drop for InUse {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::Relaxed);
        self.0.used.store(now_ms(), Ordering::Relaxed);
    }
}

impl Host {
    pub fn new(t: Target, facts: Option<serde_json::Value>, parallel: u32) -> Arc<Self> {
        Arc::new(Self::build(t, facts, parallel, None))
    }
    pub fn trial(t: Target, secret: Secret) -> Arc<Self> {
        Arc::new(Self::build(t, None, 2, Some(secret)))
    }
    fn build(t: Target, facts: Option<serde_json::Value>, parallel: u32, trial: Option<Secret>) -> Self {
        Self {
            target: ArcSwap::from_pointee(t),
            status: Mutex::new(Status { state: State::Disconnected, since: now_ms(), code: None, error: None, latency_ms: None }),
            link: Default::default(),
            session: Default::default(),
            ops: Arc::new(Semaphore::new(parallel as usize)),
            jobs: Arc::new(Semaphore::new(parallel as usize)),
            limit: parallel,
            used: AtomicI64::new(now_ms()),
            active: AtomicU32::new(0),
            failures: AtomicU32::new(0),
            retry_at: AtomicI64::new(0),
            reconnects: AtomicU32::new(0),
            facts: ArcSwap::from_pointee(facts),
            sample: Default::default(),
            sampling: Default::default(),
            cpu: Default::default(),
            sftp: Default::default(),
            shells: Default::default(),
            closed: CancellationToken::new(),
            parked: AtomicBool::new(false),
            trial,
        }
    }
    pub fn begin(self: &Arc<Self>) -> InUse {
        self.active.fetch_add(1, Ordering::Relaxed);
        InUse(self.clone())
    }
    pub fn set_state(&self, state: State, fail: Option<&Fail>) {
        let mut s = self.status.lock().unwrap();
        *s = Status {
            state,
            since: now_ms(),
            code: fail.map(|f| f.code),
            error: fail.map(|f| f.message.clone()),
            latency_ms: s.latency_ms.filter(|_| state == State::Connected),
        };
    }
    /// Whether a new connection may be tried now.
    pub(super) fn may_dial(&self) -> Result<(), Fail> {
        if self.closed.is_cancelled() {
            return Err(Fail::new("disabled", "this server was changed or turned off"));
        }
        let wait = self.retry_at.load(Ordering::Relaxed) - now_ms();
        if wait > 0 {
            let s = self.status.lock().unwrap().clone();
            return Err(Fail::new(s.code.unwrap_or("closed"), format!("{} Next attempt in {} seconds.", s.error.unwrap_or_default(), wait / 1000 + 1)));
        }
        Ok(())
    }
    pub(super) fn dialed(&self) {
        self.failures.store(0, Ordering::Relaxed);
        self.retry_at.store(0, Ordering::Relaxed);
        self.parked.store(false, Ordering::Relaxed);
        self.set_state(State::Connected, None);
    }
    pub fn connected(&self) -> bool {
        self.status.lock().unwrap().state == State::Connected
    }
    /// Closes everything. The next use connects again.
    pub async fn disconnect(&self) {
        self.shells.close().await;
        *self.sftp.lock().await = None;
        if let Some(l) = self.link.lock().await.take() {
            l.close().await;
        }
        if let Some(s) = self.session.lock().await.take() {
            s.close().await;
        }
        self.failures.store(0, Ordering::Relaxed);
        self.retry_at.store(0, Ordering::Relaxed);
        self.set_state(State::Disconnected, None);
    }
}

impl Link {
    pub fn alive(&self) -> bool {
        !self.lost.is_cancelled() && !self.handle.is_closed()
    }
    pub async fn close(&self) {
        let bye = self.handle.disconnect(russh::Disconnect::ByApplication, "", "en");
        let _ = tokio::time::timeout(Duration::from_secs(2), bye).await;
        self.lost.cancel();
    }
    pub async fn ping(&self) -> Result<f64, Fail> {
        let t = Instant::now();
        let gone = || Fail::new("closed", "the connection was lost");
        tokio::select! {
            r = tokio::time::timeout(Duration::from_secs(5), self.handle.send_ping()) => match r {
                Ok(Ok(())) if self.alive() => Ok(t.elapsed().as_secs_f64() * 1000.0),
                _ => Err(gone()),
            },
            () = self.lost.cancelled() => Err(gone()),
        }
    }
    pub async fn channel(&self) -> Result<Channel, russh::Error> {
        tokio::select! {
            r = tokio::time::timeout(Duration::from_secs(10), self.handle.channel_open_session()) => r.unwrap_or(Err(russh::Error::ConnectionTimeout)),
            () = self.lost.cancelled() => Err(russh::Error::Disconnect),
        }
    }
}

impl Link {
    /// A connection to a port on the server itself, which ends together with this one.
    pub async fn tunnel(self, port: u16) -> Result<Tunnel, Fail> {
        use russh::ChannelOpenFailure as Why;
        let c = tokio::time::timeout(Duration::from_secs(15), self.handle.channel_open_direct_tcpip("127.0.0.1", port.into(), "127.0.0.1", 0)).await;
        match c {
            Ok(Ok(c)) => Ok(Tunnel { stream: c.into_stream(), _link: self }),
            Ok(Err(russh::Error::ChannelOpenFailure(Why::AdministrativelyProhibited))) => Err(Fail::new(
                "no_forwarding",
                "The SSH server of this computer does not pass connections on. Set \"AllowTcpForwarding yes\" in C:\\ProgramData\\ssh\\sshd_config there, then restart the service sshd.",
            )),
            Ok(Err(russh::Error::ChannelOpenFailure(_))) | Err(_) => Err(super::desktop::nothing(port)),
            Ok(Err(_)) => Err(Fail::new("closed", "The SSH connection to the computer was lost.")),
        }
    }
}
/// A forwarded connection, with the SSH connection that carries it.
pub struct Tunnel {
    stream: russh::ChannelStream<client::Msg>,
    _link: Link,
}
impl tokio::io::AsyncRead for Tunnel {
    fn poll_read(mut self: Pin<&mut Self>, c: &mut Context<'_>, b: &mut tokio::io::ReadBuf<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_read(c, b)
    }
}
impl tokio::io::AsyncWrite for Tunnel {
    fn poll_write(mut self: Pin<&mut Self>, c: &mut Context<'_>, b: &[u8]) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(c, b)
    }
    fn poll_flush(mut self: Pin<&mut Self>, c: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(c)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, c: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(c)
    }
}

impl Native {
    pub fn times(&self, t: &Target) -> (Duration, Duration, Duration) {
        let d = &self.settings.load().native;
        let s = |v: Option<u64>, d: u64| Duration::from_secs(v.unwrap_or(d));
        (
            s(t.config.connect_timeout_secs, d.connect_timeout_secs),
            s(t.config.command_timeout_secs, d.command_timeout_secs),
            s(t.config.keepalive_secs, d.keepalive_secs),
        )
    }

    /// The open connection of a server, or a new one. Callers wait for each other, so a server is only dialed once.
    pub async fn link(self: &Arc<Self>, h: &Arc<Host>) -> Result<Arc<Link>, Fail> {
        let mut slot = h.link.lock().await;
        if let Some(l) = slot.as_ref().filter(|l| l.alive()) {
            return Ok(l.clone());
        }
        h.may_dial()?;
        *slot = None;
        let t = h.target.load_full();
        h.set_state(State::Connecting, None);
        self.changed();
        let (timeout, _, keepalive) = self.times(&t);
        let secret = match &h.trial {
            Some(s) => Ok(s.clone()),
            None => self.secret(&t).await,
        };
        let r = match secret {
            Ok(s) => dial(&t, &s, timeout, keepalive).await,
            Err(e) => Err(Fail::new("credential", e.to_string())),
        };
        match r {
            Ok(l) => {
                let l = Arc::new(l);
                h.dialed();
                if let Ok(ms) = l.ping().await {
                    h.status.lock().unwrap().latency_ms = Some(ms);
                }
                *slot = Some(l.clone());
                let _ = sqlx::query("UPDATE native_targets SET last_connected_at=? WHERE id=?").bind(now_ms()).bind(&t.id).execute(&self.db).await;
                tokio::spawn(self.clone().watch(h.clone(), l.clone()));
                self.changed();
                Ok(l)
            }
            Err(f) => {
                self.failed(h, &t, &f).await;
                Err(f)
            }
        }
    }

    pub(super) async fn failed(&self, h: &Host, t: &Target, f: &Fail) {
        if h.trial.is_some() {
            return h.set_state(State::Failed, Some(f));
        }
        // Wrong passwords wait longer, so that repeated calls do not lock the account.
        let n = h.failures.fetch_add(1, Ordering::Relaxed).min(6);
        let base: i64 = if f.code == "auth_failed" { 10_000 } else { 1000 };
        // The first failure does not block: the person may have just started the machine.
        let pause = if n == 0 && f.code != "auth_failed" { 0 } else { (base << n).min(300_000) };
        h.retry_at.store(now_ms() + pause, Ordering::Relaxed);
        h.set_state(State::Failed, Some(f));
        if let Some(d) = f.data.as_ref().filter(|_| f.code.starts_with("host_key")) {
            let r = sqlx::query(
                "INSERT INTO native_host_keys(target_id,seen_key,seen_fingerprint,seen_at) VALUES(?,?,?,?)
                 ON CONFLICT(target_id) DO UPDATE SET seen_key=excluded.seen_key,seen_fingerprint=excluded.seen_fingerprint,seen_at=excluded.seen_at",
            )
            .bind(&t.id)
            .bind(d["key"].as_str())
            .bind(d["fingerprint"].as_str())
            .bind(now_ms())
            .execute(&self.db)
            .await;
            if let Err(e) = r {
                tracing::error!(target: "native", "host key of {}: {e}", t.name);
            }
        }
        tracing::warn!(target: "native", "{}: {}", t.name, f.message);
        self.changed();
    }

    /// Closes the connection when it is idle, and opens it again when it breaks.
    fn watch(self: Arc<Self>, h: Arc<Host>, l: Arc<Link>) -> futures::future::BoxFuture<'static, ()> {
        Box::pin(self.watching(h, l))
    }
    async fn watching(self: Arc<Self>, h: Arc<Host>, l: Arc<Link>) {
        loop {
            tokio::select! {
                () = l.lost.cancelled() => break,
                () = h.closed.cancelled() => return,
                () = self.stop.cancelled() => return,
                () = tokio::time::sleep(Duration::from_secs(if cfg!(feature = "test-tools") { 1 } else { 15 })) => {}
            }
            h.shells.close_idle(Duration::from_secs(self.settings.load().native.shell_idle_minutes * 60)).await;
            let idle = h.target.load().config.idle_minutes.unwrap_or(self.settings.load().native.idle_minutes);
            if idle > 0 && h.active.load(Ordering::Relaxed) == 0 && now_ms() - h.used.load(Ordering::Relaxed) > idle as i64 * 60_000 {
                h.disconnect().await;
                self.changed();
                return;
            }
        }
        // Closed on purpose: the slot is empty or holds another connection.
        {
            let mut slot = h.link.lock().await;
            if !slot.as_ref().is_some_and(|s| Arc::ptr_eq(s, &l)) {
                return;
            }
            *slot = None;
        }
        let t = h.target.load_full();
        let gone = Fail::new("closed", format!("The connection to {} was lost.", t.name));
        h.set_state(State::Failed, Some(&gone));
        h.shells.close().await;
        self.changed();
        tracing::warn!(target: "native", "{}", gone.message);
        if !t.config.reconnect {
            return;
        }
        for n in 0..8u32 {
            tokio::select! {
                () = h.closed.cancelled() => return,
                () = self.stop.cancelled() => return,
                () = tokio::time::sleep(Duration::from_secs(1 << n.min(6))) => {}
            }
            if h.link.lock().await.is_some() || h.status.lock().unwrap().state == State::Disconnected {
                return;
            }
            h.retry_at.store(0, Ordering::Relaxed);
            match self.link(&h).await {
                Ok(_) => {
                    h.reconnects.fetch_add(1, Ordering::Relaxed);
                    return;
                }
                // These do not get better by trying again.
                Err(f) if matches!(f.code, "auth_failed" | "host_key_changed" | "host_key_unknown" | "bad_key" | "credential") => return,
                Err(_) => {}
            }
        }
    }

    /// A new channel. When a kept connection turns out to be dead, connects once more: nothing was sent yet.
    pub async fn channel(self: &Arc<Self>, h: &Arc<Host>) -> Result<Channel, Fail> {
        for again in [true, false] {
            let l = self.link(h).await?;
            match l.channel().await {
                Ok(c) => return Ok(c),
                Err(russh::Error::ChannelOpenFailure(_)) => {
                    return Err(Fail::new(
                        "too_many_sessions",
                        "The server does not allow another session. Lower the parallel operations, or raise MaxSessions in its SSH settings.",
                    ));
                }
                Err(_) if again => {
                    l.close().await;
                    let mut slot = h.link.lock().await;
                    if slot.as_ref().is_some_and(|s| Arc::ptr_eq(s, &l)) {
                        *slot = None;
                    }
                }
                Err(e) => return Err(ssh_fail(e, &h.target.load().host, h.target.load().port)),
            }
        }
        unreachable!("the second round returns")
    }

    pub async fn sftp(self: &Arc<Self>, h: &Arc<Host>) -> Result<Arc<russh_sftp::client::SftpSession>, Fail> {
        let mut slot = h.sftp.lock().await;
        let l = self.link(h).await?;
        if let Some((of, s)) = slot.as_ref().filter(|(of, _)| Arc::ptr_eq(of, &l)) {
            debug_assert!(Arc::ptr_eq(of, &l));
            return Ok(s.clone());
        }
        let no = || {
            Fail::new(
                "no_sftp",
                "This server has no file transfer (SFTP). Turn it on in its SSH settings; on Synology it is a separate switch under File Services.",
            )
        };
        let c = self.channel(h).await?;
        c.request_subsystem(true, "sftp").await.map_err(|_| no())?;
        let s = tokio::time::timeout(Duration::from_secs(10), russh_sftp::client::SftpSession::new(c.into_stream())).await;
        let s = Arc::new(s.map_err(|_| no())?.map_err(|_| no())?);
        *slot = Some((self.link(h).await?, s.clone()));
        Ok(s)
    }
    /// Forgets the file session, for when it broke.
    pub async fn drop_sftp(&self, h: &Host) {
        *h.sftp.lock().await = None;
    }
}

#[derive(Debug, Default, Clone)]
pub struct Output {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub exit: Option<i32>,
    pub signal: Option<String>,
    pub truncated: bool,
    pub timed_out: bool,
}

pub struct Run<'a> {
    pub command: String,
    /// Sent at once, with the text that has to appear in the output before `stdin` follows.
    pub gate: Option<(Vec<u8>, String)>,
    pub stdin: Vec<u8>,
    /// Keep the input open until the end. The other side takes its closing as the order to stop.
    pub hold_stdin: bool,
    pub timeout: Duration,
    pub ct: &'a CancellationToken,
}

/// Runs a command and hands its output over as it comes. `out` gets `true` for error output.
pub async fn run(mut c: Channel, r: Run<'_>, mut out: impl FnMut(bool, &[u8])) -> Result<Output, Fail> {
    let gone = |_| Fail::new("closed", "The connection was lost while the command was starting. It may have run.");
    c.exec(true, r.command).await.map_err(gone)?;
    let mut o = Output::default();
    let mut stopping: Option<u8> = None;
    let mut input = Some(r.stdin);
    let mut gate = r.gate;
    let mut before = Vec::new();
    let gate_until = tokio::time::sleep(Duration::from_secs(12));
    tokio::pin!(gate_until);
    let deadline = tokio::time::sleep(r.timeout);
    tokio::pin!(deadline);
    let mut cancelled = false;
    let mut ended = false;
    loop {
        tokio::select! {
            m = c.wait() => match m {
                // Nothing follows once the input is closed.
                Some(ChannelMsg::Success) if stopping.is_none() => {
                    if let Some((first, _)) = &mut gate {
                        c.data_bytes(std::mem::take(first)).await.map_err(gone)?;
                    } else if let Some(i) = input.take() {
                        c.data_bytes(i).await.map_err(gone)?;
                        if !r.hold_stdin {
                            let _ = c.eof().await;
                        }
                    }
                }
                Some(ChannelMsg::Data { data }) if gate.is_some() && stopping.is_none() => {
                    before.extend_from_slice(&data);
                    let mark = gate.as_ref().map(|g| g.1.clone()).unwrap_or_default();
                    if String::from_utf8_lossy(&before).contains(&mark) {
                        gate = None;
                        if let Some(i) = input.take() {
                            c.data_bytes(i).await.map_err(gone)?;
                            if !r.hold_stdin {
                                let _ = c.eof().await;
                            }
                        }
                    }
                }
                Some(ChannelMsg::Failure) => return Err(Fail::new("exec_refused", "The server does not allow this account to run commands.")),
                Some(ChannelMsg::Data { data }) => out(false, &data),
                Some(ChannelMsg::ExtendedData { data, .. }) => out(true, &data),
                Some(ChannelMsg::ExitStatus { exit_status }) => {
                    o.exit = Some(exit_status as i32);
                    ended = true;
                    // Output can still follow, but a background child may hold it open for ever.
                    deadline.as_mut().reset(tokio::time::Instant::now() + Duration::from_millis(500));
                }
                Some(ChannelMsg::ExitSignal { signal_name, .. }) => {
                    o.signal = Some(format!("{signal_name:?}"));
                    ended = true;
                    deadline.as_mut().reset(tokio::time::Instant::now() + Duration::from_millis(500));
                }
                Some(ChannelMsg::Close) | None => break,
                Some(_) => {}
            },
            // Not another line: it would count as another wrong password.
            () = &mut gate_until, if gate.is_some() && !ended => {
                let _ = c.close().await;
                return Err(Fail::new("sudo_failed", "sudo did not accept the password of this account."));
            }
            () = r.ct.cancelled(), if !cancelled && !ended => {
                cancelled = true;
                deadline.as_mut().reset(tokio::time::Instant::now());
            }
            () = &mut deadline => {
                if ended {
                    break;
                }
                // First ask, then force, then give up on the channel.
                let step = stopping.map_or(0, |s| s + 1);
                stopping = Some(step);
                o.timed_out = !cancelled;
                match step {
                    0 => {
                        let _ = c.eof().await;
                        // Where the closed input is the order to stop, a signal could end the watcher before it passes the order on.
                        if !r.hold_stdin {
                            let _ = c.signal(Sig::TERM).await;
                        }
                    }
                    1 => { let _ = c.signal(Sig::KILL).await; }
                    _ => break,
                }
                deadline.as_mut().reset(tokio::time::Instant::now() + Duration::from_millis(1500));
            }
        }
    }
    let _ = c.close().await;
    if cancelled {
        return Err(Fail::new("cancelled", "The request was cancelled and the command was stopped."));
    }
    if gate.is_some() {
        return Err(Fail::new("sudo_failed", "This account may not use sudo here, or sudo did not accept its password."));
    }
    if o.exit.is_none() && o.signal.is_none() && !o.timed_out {
        return Err(Fail::new("closed", "The connection was lost before the command finished. It may have run."));
    }
    Ok(o)
}

/// Keeps the first bytes up to a limit, across both streams.
pub struct Collect {
    pub o: Output,
    left: usize,
}
impl Collect {
    pub fn new(limit: usize) -> Self {
        Self { o: Output::default(), left: limit }
    }
    pub fn push(&mut self, err: bool, data: &[u8]) {
        let n = data.len().min(self.left);
        self.left -= n;
        self.o.truncated |= n < data.len();
        if err { &mut self.o.stderr } else { &mut self.o.stdout }.extend_from_slice(&data[..n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_is_bounded() {
        let mut c = Collect::new(5);
        c.push(false, b"abc");
        c.push(true, b"def");
        c.push(false, b"x");
        assert_eq!((c.o.stdout.as_slice(), c.o.stderr.as_slice(), c.o.truncated), (&b"abc"[..], &b"de"[..], true));
    }
}
