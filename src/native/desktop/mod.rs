//! Remote Desktop to the computers of the Windows Manager, in the dashboard.
//!
//! It runs inside the SSH connection to the computer, so the port of Remote Desktop can stay closed in every firewall.
//! Only administrators of the hub can use it, never AI apps, and it is off until somebody turns it on for a computer.
mod picture;
pub mod rdp;

use super::{
    Fail, Manager, Native,
    conn::{self, Host},
    target::Secret,
    windows,
};
use crate::{bail, error::anyhow_lite::Result, settings::now_ms};
use rdp::{Hand, Show, Stream, Wish};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};
use tokio_util::sync::CancellationToken;

/// Connections in the whole hub. Each one decodes pictures, which costs a processor.
const MAX: usize = 6;

#[derive(Debug, Clone, Default, sqlx::FromRow)]
pub struct Setup {
    pub enabled: bool,
    pub port: u16,
    pub username: String,
    secret: Option<Vec<u8>>,
}
impl Setup {
    pub fn view(&self) -> Value {
        json!({"enabled": self.enabled, "port": self.port, "username": self.username, "has_password": self.secret.is_some()})
    }
}

pub struct Desktops {
    room: Arc<Semaphore>,
    open: dashmap::DashMap<String, CancellationToken>,
}
impl Default for Desktops {
    fn default() -> Self {
        Self { room: Arc::new(Semaphore::new(MAX)), open: Default::default() }
    }
}

/// An open connection, as the browser's socket sees it.
pub struct Desktop {
    pub hands: mpsc::Sender<Hand>,
    pub show: mpsc::UnboundedReceiver<Show>,
    /// Counts sound that waits to be sent. Whoever takes one counts it down.
    pub sounds: Arc<AtomicUsize>,
    /// The computer was changed, or Remote Desktop was turned off for it.
    pub stop: CancellationToken,
    host: Arc<Host>,
    account: String,
    began: i64,
    _room: OwnedSemaphorePermit,
}
impl Desktop {
    pub fn sound_sent(&self) {
        self.sounds.fetch_sub(1, Ordering::Relaxed);
    }
}

/// `DOMAIN\name` in its two parts. Everything else is a name.
fn account(s: &str) -> (Option<String>, String) {
    match s.split_once('\\') {
        Some((d, n)) if !d.is_empty() && !n.is_empty() => (Some(d).filter(|d| *d != ".").map(Into::into), n.into()),
        // Windows knows a Microsoft account by this domain, and its name is an e-mail address.
        _ => (None, s.into()),
    }
}

impl Native {
    fn windows_host(&self, id: &str) -> Result<Arc<Host>, Fail> {
        if !self.on(Manager::Windows) {
            return Err(Fail::new("disabled", "The Windows Manager is turned off."));
        }
        let h = self.host(id).ok_or_else(|| Fail::new("disabled", "This computer is turned off in the hub or does not exist."))?;
        if h.target.load().manager != Manager::Windows {
            return Err(Fail::invalid("Remote Desktop is only for the Windows Manager."));
        }
        Ok(h)
    }
    pub async fn desktop(&self, id: &str) -> Result<Setup> {
        let s: Option<Setup> =
            sqlx::query_as("SELECT enabled,port,username,secret FROM native_desktops WHERE target_id=?").bind(id).fetch_optional(&self.db).await?;
        Ok(s.unwrap_or(Setup { port: 3389, ..Default::default() }))
    }
    /// Saves the settings. Without a password the stored one stays, unless the account changes.
    pub async fn save_desktop(&self, id: &str, enabled: bool, port: u16, username: &str, password: Option<&str>) -> Result<Setup> {
        let old = self.desktop(id).await?;
        let username = username.trim();
        if port == 0 || username.chars().count() > 256 || username.chars().any(char::is_control) {
            bail!("Check the port and the user name");
        }
        let secret = match password {
            Some(p) if !p.is_empty() => {
                if username.is_empty() {
                    bail!("Enter the user name that belongs to this password");
                }
                let s = Secret { password: Some(p.into()), ..Default::default() };
                s.check().map_err(|f| crate::error::anyhow_lite::Error::msg(f.message))?;
                Some(s.seal(&self.key, &format!("desktop:{id}"))?)
            }
            _ => old.secret.filter(|_| old.username == username && !username.is_empty()),
        };
        let mut db = crate::db::write(&self.db).await?;
        sqlx::query(
            "INSERT INTO native_desktops(target_id,enabled,port,username,secret,updated_at) VALUES(?,?,?,?,?,?)
             ON CONFLICT(target_id) DO UPDATE SET enabled=excluded.enabled,port=excluded.port,username=excluded.username,secret=excluded.secret,updated_at=excluded.updated_at",
        )
        .bind(id)
        .bind(enabled)
        .bind(port)
        .bind(username)
        .bind(&secret)
        .bind(now_ms())
        .execute(&mut *db)
        .await?;
        db.commit().await?;
        // Whoever is connected now did so with the old settings.
        self.close_desktops(id);
        Ok(Setup { enabled, port, username: username.into(), secret })
    }
    fn close_desktops(&self, id: &str) {
        for d in self.desktops.open.iter().filter(|d| d.key().starts_with(id)) {
            d.cancel();
        }
    }

    /// Whether Remote Desktop is on at the computer, and with `on` turns it on there.
    pub async fn desktop_state(self: &Arc<Self>, id: &str, on: bool) -> Result<Value, Fail> {
        let h = self.windows_host(id)?;
        let _busy = h.begin();
        self.ps(&h, windows::DESKTOP, json!({"a": {"on": on}}), Duration::from_secs(30), &h.closed).await
    }

    pub async fn open_desktop(self: &Arc<Self>, id: &str, size: (u16, u16), scale: u32, sound: bool, password: Option<String>) -> Result<Desktop, Fail> {
        let h = self.windows_host(id)?;
        let t = h.target.load_full();
        let s = self.desktop(id).await.map_err(|e| Fail::internal(e.to_string()))?;
        if !s.enabled {
            return Err(Fail::new("disabled", "Remote Desktop is turned off for this computer in the hub."));
        }
        let room = self.desktops.room.clone().try_acquire_owned().map_err(|_| Fail::new("busy", format!("{MAX} desktops are open. Close one first.")))?;
        let login = self.secret(&t).await.map_err(|e| Fail::new("credential", e.to_string()))?;
        let own = s
            .secret
            .as_deref()
            .map(|b| Secret::open(&self.key, &format!("desktop:{id}"), b))
            .transpose()
            .map_err(|e| Fail::new("credential", e.to_string()))?;
        let username = if s.username.is_empty() { t.username.clone() } else { s.username.clone() };
        let stored = if s.username.is_empty() { login.password.clone() } else { own.and_then(|o| o.password) };
        let password = password.filter(|p| !p.is_empty()).or(stored);
        let Some(password) = password.filter(|_| !username.is_empty()) else {
            return Err(Fail::new("password_needed", "Remote Desktop needs the Windows password of an account. A key or a PIN does not work there."));
        };
        let (domain, name) = account(&username);
        let (timeout, _, keepalive) = self.times(&t);
        // The shared connection reports problems, and holds back repeated wrong passwords.
        if !t.local {
            self.link(&h).await?;
        }
        let (port, target) = (s.port, t.clone());
        let dial = async move || -> Result<Box<dyn Stream>, Fail> {
            if target.local {
                let s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.map_err(|_| nothing(port))?;
                let _ = s.set_nodelay(true);
                return Ok(Box::new(s) as Box<dyn Stream>);
            }
            let link = conn::dial(&target, &login, timeout, keepalive).await?;
            Ok(Box::new(link.tunnel(port).await?) as Box<dyn Stream>)
        };
        let wish = Wish { host: t.host.clone(), username: name, domain, password, width: size.0, height: size.1, scale, sound };
        let (hands, show, sounds) = rdp::start(dial, wish).map_err(Fail::internal)?;
        let stop = h.closed.child_token();
        self.desktops.open.insert(format!("{id}/{}", crate::crypto::new_id()), stop.clone());
        // Somebody may have turned it off while this opened, before the line above could be seen.
        if !self.desktop(id).await.is_ok_and(|s| s.enabled) {
            stop.cancel();
        }
        Ok(Desktop { hands, show, sounds, stop, host: h, account: username, began: now_ms(), _room: room })
    }

    /// Writes the end of a connection into the history of the computer.
    pub async fn desktop_over(&self, d: Desktop, user: &str, error: Option<&Fail>) {
        d.stop.cancel();
        self.desktops.open.retain(|_, s| !s.is_cancelled());
        let t = d.host.target.load_full();
        let line = super::Line {
            manager: Manager::Windows.as_str(),
            target_id: Some(&t.id),
            target: &t.name,
            user,
            client: "Dashboard",
            mcp: false,
            op: "windows_remote_desktop",
            params: json!({"account": d.account}).to_string(),
            took: Duration::from_millis((now_ms() - d.began).max(0) as u64),
            exit: None,
            approval: "",
            ok: error.is_none(),
            error: error.map(|e| e.message.as_str()),
        };
        self.write_line(line).await;
        self.changed();
    }
}

pub(super) fn nothing(port: u16) -> Fail {
    Fail::new("rdp_off", format!("Nothing answers on port {port} of this computer. Remote Desktop is probably turned off there."))
}

#[cfg(test)]
mod tests {
    use super::account;

    #[test]
    fn accounts() {
        assert_eq!(account("HOME\\sam"), (Some("HOME".into()), "sam".into()));
        assert_eq!(account(".\\sam"), (None, "sam".into()));
        assert_eq!(account("sam@example.com"), (None, "sam@example.com".into()));
        assert_eq!(account("sam"), (None, "sam".into()));
    }
}
