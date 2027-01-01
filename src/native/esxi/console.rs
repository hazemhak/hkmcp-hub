//! The screens of virtual machines, for administrators in the dashboard.
//!
//! The host gives out a ticket for one machine and then speaks VNC over a WebSocket, the same way its own web page shows
//! the console. The hub opens that connection with the certificate it trusts and passes the data on, so neither the
//! ticket nor the address of the host reaches the browser. There is no tool for it, so AI apps cannot use it.
use super::{Client, Mor};
use crate::{
    crypto,
    native::{
        Fail, Line, Manager, Native,
        conn::{Host, InUse},
        remote::Session,
    },
};
use serde_json::json;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{
        handshake::{client::generate_key, derive_accept_key},
        protocol::{Role, WebSocketConfig},
    },
};

pub type Stream = WebSocketStream<reqwest::Upgraded>;

/// Screens that are open in the whole hub.
const MAX: usize = 16;
/// How long a connection waits for the browser that asked for it.
const WAIT: Duration = Duration::from_secs(if cfg!(feature = "test-tools") { 3 } else { 30 });

/// The connection to one screen.
pub struct Console {
    pub stream: Stream,
    pub vm: String,
    user_id: String,
    host: Arc<Host>,
    /// Keeps the hub signed in to the host while somebody looks.
    _busy: InUse,
    _room: OwnedSemaphorePermit,
}
impl Console {
    /// Whether the host is still there and its screens are still allowed.
    pub fn allowed(&self) -> impl Fn() -> bool + Send + use<> {
        let h = self.host.clone();
        move || {
            let t = h.target.load();
            !h.closed.is_cancelled() && t.enabled && t.config.screens
        }
    }
}

pub struct Consoles {
    waiting: Mutex<HashMap<String, Console>>,
    room: Arc<Semaphore>,
}
impl Default for Consoles {
    fn default() -> Self {
        Self { waiting: Default::default(), room: Arc::new(Semaphore::new(MAX)) }
    }
}

fn valid_ticket(t: &str) -> bool {
    !t.is_empty() && t.len() <= 512 && t.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')) && !t.starts_with('.')
}

impl Client {
    /// Connects to the screen of a machine that is on.
    async fn console(&self, vm: &Mor) -> Result<Stream, Fail> {
        let r = self.call("AcquireTicket", vm, "<ticketType>webmks</ticketType>").await?;
        let ticket = r.at("returnval").str("ticket");
        let odd = || Fail::new("vmware", "The host did not open the screen of this machine.");
        if !valid_ticket(ticket) {
            return Err(odd());
        }
        // Always the address that was entered and the certificate that was confirmed, never an address out of the answer.
        let key = generate_key();
        let send = self
            .http
            .client
            .get(format!("{}/ticket/{ticket}", self.http.base))
            .header("Connection", "Upgrade")
            .header("Upgrade", "websocket")
            .header("Sec-WebSocket-Version", "13")
            .header("Sec-WebSocket-Key", &key)
            .header("Sec-WebSocket-Protocol", "binary")
            .send();
        let late = |_| Fail::new("timeout", "The host did not open the screen in time.");
        let r = tokio::time::timeout(Duration::from_secs(20), send).await.map_err(late)?.map_err(|e| self.http.fail(e))?;
        let accepted = r.headers().get("sec-websocket-accept").is_some_and(|a| a.as_bytes() == derive_accept_key(key.as_bytes()).as_bytes());
        if r.status() != reqwest::StatusCode::SWITCHING_PROTOCOLS || !accepted {
            return Err(odd());
        }
        let io = r.upgrade().await.map_err(|e| self.http.fail(e))?;
        let limits = WebSocketConfig::default().max_message_size(Some(64 << 20)).max_frame_size(Some(64 << 20));
        Ok(WebSocketStream::from_raw_socket(io, Role::Client, Some(limits)).await)
    }
}

impl Native {
    /// Connects to the screen of a machine. The browser fetches it with the returned number, once and soon.
    pub async fn open_console(self: &Arc<Self>, user_id: &str, user: &str, target: &str, vm: &str) -> Result<(String, String), Fail> {
        let h = self.host(target).ok_or_else(|| Fail::new("disabled", "This host is turned off or does not exist."))?;
        let t = h.target.load_full();
        if t.manager != Manager::Esxi {
            return Err(Fail::invalid("Only virtual machines of ESXi hosts have a screen here."));
        }
        if !t.config.screens {
            return Err(Fail::new("screens_off", "The screens of this host are turned off in the hub."));
        }
        let started = Instant::now();
        let busy = h.begin();
        let mut name = vm.to_string();
        let r = async {
            let room = self.consoles.room.clone().try_acquire_owned().map_err(|_| Fail::new("busy", format!("{MAX} screens are open. Close one first.")))?;
            let Session::Esxi(c) = self.session(&h).await? else { return Err(Fail::invalid("This is not an ESXi host.")) };
            let m = c.vm(vm, &["runtime.powerState"]).await?;
            name = m.str("name").to_string();
            if m.str("runtime.powerState") != "poweredOn" {
                return Err(Fail::new("wrong_state", "The machine is not running, so it has no screen. Start it first."));
            }
            let stream = match c.console(&m.mor).await {
                Ok(s) => s,
                Err(f) => {
                    self.lost(&h, &f).await;
                    return Err(f);
                }
            };
            Ok(Console { stream, vm: name.clone(), user_id: user_id.into(), host: h.clone(), _busy: busy, _room: room })
        }
        .await;
        self.write_line(Line {
            manager: "esxi",
            target_id: Some(&t.id),
            target: &t.name,
            user,
            client: "Dashboard",
            mcp: false,
            op: "screen",
            params: json!({"vm": name}).to_string(),
            took: started.elapsed(),
            exit: None,
            approval: "",
            ok: r.is_ok(),
            error: r.as_ref().err().map(|f: &Fail| f.message.as_str()),
        })
        .await;
        self.changed();
        let console = r?;
        let id = crypto::new_id();
        self.consoles.waiting.lock().unwrap().insert(id.clone(), console);
        let (n, old) = (self.clone(), id.clone());
        tokio::spawn(async move {
            tokio::time::sleep(WAIT).await;
            n.consoles.waiting.lock().unwrap().remove(&old);
        });
        Ok((id, name))
    }
    /// Hands the connection over to the person who asked for it.
    pub fn take_console(&self, user_id: &str, id: &str) -> Option<Console> {
        let mut all = self.consoles.waiting.lock().unwrap();
        all.get(id).filter(|c| c.user_id == user_id)?;
        all.remove(id)
    }
}

#[cfg(test)]
mod tests {
    use super::valid_ticket;

    #[test]
    fn tickets() {
        for t in ["8d6a3c2b71f0e9aa", "cst-VCT-52a1-tp-.x", "A_b"] {
            assert!(valid_ticket(t), "{t}");
        }
        for t in ["", "../sdk", "..", "a/b", "a?b", "a#b", "a b", "a%2fb", "é"] {
            assert!(!valid_ticket(t), "{t}");
        }
    }
}
