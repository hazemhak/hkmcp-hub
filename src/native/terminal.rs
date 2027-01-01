//! Terminals on SSH servers. They live in the hub, so a browser can leave and come back to one that still runs.
//!
//! Each terminal has its own SSH connection: long work in it is safe from the idle limit and from *Disconnect*, and it
//! does not use up the sessions a server allows on the shared one.
use super::{
    Fail, Manager, Native,
    conn::{self, Link},
    target::Target,
};
use crate::{crypto, logs::redact, settings::now_ms};
use bytes::Bytes;
use dashmap::DashMap;
use russh::{ChannelMsg, Pty};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::sync::{Notify, mpsc, watch};
use tokio_util::sync::CancellationToken;

/// Terminals in the whole hub.
const MAX: usize = 32;
/// Output that is kept for a browser that comes back.
const KEEP: usize = 1 << 20;
/// Output a browser may be behind before the server has to wait for it.
const AHEAD: u64 = 512 * 1024;
/// Typed or pasted text that waits for the server.
const WAITING: usize = 4 << 20;
/// How long a terminal that is not kept waits for its browser: a reload, or a short loss of the network.
const GRACE: Duration = Duration::from_secs(if cfg!(feature = "test-tools") { 4 } else { 300 });
const CHECK: Duration = Duration::from_secs(if cfg!(feature = "test-tools") { 1 } else { 15 });

/// The last output, and the switches (`CSI ? n h`) that were set in what is no longer kept.
#[derive(Default)]
struct Screen {
    data: VecDeque<u8>,
    start: u64,
    modes: BTreeMap<u16, bool>,
    /// The beginning of an escape sequence that the last cut went through.
    open: Vec<u8>,
}
impl Screen {
    fn end(&self) -> u64 {
        self.start + self.data.len() as u64
    }
    fn push(&mut self, b: &[u8]) {
        self.data.extend(b);
        if self.data.len() <= KEEP {
            return;
        }
        // Dropping a quarter at once keeps this cheap. A line break is a good place to begin again.
        let cut = self.data.len() - KEEP * 3 / 4;
        let cut = self.data.range(cut..).take(4096).position(|c| *c == b'\n').map_or(cut, |n| cut + n + 1);
        for c in self.data.drain(..cut) {
            match (self.open.len(), c) {
                (_, 0x1b) => self.open = vec![c],
                (0, _) => {}
                (1, b'[') | (2, b'?') => self.open.push(c),
                (3..40, b'0'..=b'9' | b';') => self.open.push(c),
                (3.., b'h' | b'l') => {
                    for n in String::from_utf8_lossy(&self.open[3..]).split(';').filter_map(|n| n.parse().ok()) {
                        self.modes.insert(n, c == b'h');
                    }
                    self.open.clear();
                }
                _ => self.open.clear(),
            }
        }
        self.start += cut as u64;
    }
    fn read(&self, from: u64, max: usize) -> Bytes {
        let at = (from - self.start) as usize;
        self.data.range(at..(at + max).min(self.data.len())).copied().collect::<Vec<_>>().into()
    }
    /// Text that puts a fresh screen into the state in which the kept output begins.
    fn before(&self) -> String {
        self.modes.iter().map(|(n, on)| format!("\x1b[?{n}{}", if *on { 'h' } else { 'l' })).collect()
    }
}

#[derive(Clone)]
struct Ended {
    at: i64,
    exit: Option<u32>,
    error: Option<String>,
}

struct Now {
    screen: Screen,
    name: String,
    keep: bool,
    size: (u16, u16),
    /// Counts browsers. Only the last one that came shows the terminal.
    viewer: u64,
    watched: bool,
    ever_watched: bool,
    left_at: i64,
    /// How far the browser has drawn. `None` when it does not say.
    drawn: Option<u64>,
    ended: Option<Ended>,
}

enum Do {
    Type(Bytes),
    Size(u16, u16),
}

pub struct Terminal {
    pub id: String,
    pub user_id: String,
    user: String,
    target: Arc<Target>,
    created_at: i64,
    now: Mutex<Now>,
    news: watch::Sender<()>,
    room: Notify,
    input: mpsc::UnboundedSender<Do>,
    waiting: AtomicUsize,
    close: CancellationToken,
}

#[derive(Default)]
pub struct Terminals {
    all: DashMap<String, Arc<Terminal>>,
    /// Open dashboards of each person, and when the last one was closed.
    here: DashMap<String, (u32, i64)>,
}
/// An open dashboard. As long as there is one, no terminal of this person is closed for want of a browser.
pub struct Here(Arc<Native>, String);
impl Drop for Here {
    fn drop(&mut self) {
        if let Some(mut h) = self.0.terminals.here.get_mut(&self.1) {
            *h = (h.0.saturating_sub(1), now_ms());
        }
    }
}

/// What a browser gets.
pub enum Frame {
    /// The state before the data that follows. `reset` starts with an empty screen.
    Hello(Value),
    Data(Bytes),
    /// The connection is still alive.
    Ping,
    /// The last one: the terminal ended, or another window took it.
    Over(Value),
}

pub struct Viewer {
    terminal: Arc<Terminal>,
    number: u64,
    at: Option<u64>,
    greeted: bool,
    fresh: bool,
    news: watch::Receiver<()>,
}

fn sized(cols: u16, rows: u16) -> (u16, u16) {
    (cols.clamp(2, 1000), rows.clamp(1, 1000))
}

impl Terminal {
    pub fn view(&self) -> Value {
        let n = self.now.lock().unwrap();
        json!({"id": self.id, "target_id": self.target.id, "target": self.target.name, "name": n.name, "keep": n.keep, "watched": n.watched, "created_at": self.created_at,
            "ended_at": n.ended.as_ref().map(|e| e.at), "exit_code": n.ended.as_ref().and_then(|e| e.exit), "error": n.ended.as_ref().and_then(|e| e.error.clone())})
    }
    pub fn change(&self, name: Option<String>, keep: Option<bool>) {
        let mut n = self.now.lock().unwrap();
        if let Some(v) = name {
            n.name = v;
        }
        if let Some(k) = keep {
            n.keep = k;
        }
    }
    pub fn type_in(&self, b: Bytes) -> Result<(), Fail> {
        if self.waiting.fetch_add(b.len(), Ordering::Relaxed) + b.len() > WAITING {
            self.waiting.fetch_sub(b.len(), Ordering::Relaxed);
            return Err(Fail::new("busy", "The server does not take more input right now."));
        }
        let _ = self.input.send(Do::Type(b));
        Ok(())
    }
    pub fn resize(&self, cols: u16, rows: u16) {
        let (cols, rows) = sized(cols, rows);
        self.now.lock().unwrap().size = (cols, rows);
        let _ = self.input.send(Do::Size(cols, rows));
    }
    /// Shows the terminal in one more browser window. The one that had it is told and stops.
    /// `from` is how much a returning window already has.
    pub fn watch(self: &Arc<Self>, from: Option<u64>) -> Viewer {
        let mut n = self.now.lock().unwrap();
        n.viewer += 1;
        n.watched = true;
        n.drawn = None;
        let fresh = !n.ever_watched;
        n.ever_watched = true;
        let number = n.viewer;
        let at = from.filter(|f| (n.screen.start..=n.screen.end()).contains(f));
        drop(n);
        self.news.send_replace(());
        self.room.notify_one();
        Viewer { terminal: self.clone(), number, at, greeted: false, fresh, news: self.news.subscribe() }
    }
    fn push(&self, b: &[u8]) {
        self.now.lock().unwrap().screen.push(b);
        self.news.send_replace(());
    }
    /// Whether the browser keeps up with the output.
    fn has_room(&self) -> bool {
        let n = self.now.lock().unwrap();
        !n.watched || n.drawn.is_none_or(|d| n.screen.end().saturating_sub(d) < AHEAD)
    }
    fn abandoned(&self, all: &Terminals) -> bool {
        let (open, closed_at) = all.here.get(&self.user_id).map_or((0, 0), |h| *h);
        let n = self.now.lock().unwrap();
        !n.keep && !n.watched && open == 0 && now_ms() - n.left_at.max(closed_at) > GRACE.as_millis() as i64
    }

    /// Carries input to the server. Apart from the output, because a program that does not read must not hold up what it writes.
    async fn feed(self: Arc<Self>, to: russh::ChannelWriteHalf<russh::client::Msg>, mut input: mpsc::UnboundedReceiver<Do>) {
        while let Some(d) = input.recv().await {
            let r = match d {
                Do::Type(b) => {
                    let n = b.len();
                    let r = to.data_bytes(b).await;
                    self.waiting.fetch_sub(n, Ordering::Relaxed);
                    r
                }
                Do::Size(c, r) => to.window_change(c.into(), r.into(), 0, 0).await,
            };
            if r.is_err() {
                return;
            }
        }
    }

    /// Collects output until the shell ends or nobody wants it any more.
    async fn run(self: Arc<Self>, n: Arc<Native>, link: Link, mut from: russh::ChannelReadHalf) {
        let mut check = tokio::time::interval(CHECK);
        check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut exit = None;
        let mut closing = false;
        let mut slow = false;
        let error = loop {
            // A browser that stopped drawing holds the server up only for a moment.
            if !slow && !self.has_room() {
                tokio::select! {
                    () = self.room.notified() => {}
                    () = self.close.cancelled() => {}
                    () = tokio::time::sleep(Duration::from_secs(5)) => slow = true,
                }
                if !self.close.is_cancelled() {
                    continue;
                }
            }
            slow &= !self.has_room();
            tokio::select! {
                m = from.wait() => match m {
                    Some(ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. }) => self.push(&data),
                    Some(ChannelMsg::ExitStatus { exit_status }) => {
                        exit = Some(exit_status);
                        closing = true;
                    }
                    Some(ChannelMsg::ExitSignal { .. }) => closing = true,
                    Some(ChannelMsg::Close) | None => {
                        break (!closing).then(|| format!("The connection to {} was lost.", self.target.name));
                    }
                    _ => {}
                },
                // Output can still follow the end, but something in the background may hold the terminal open for ever.
                () = tokio::time::sleep(Duration::from_millis(500)), if closing => break None,
                () = self.close.cancelled() => break None,
                () = n.stop.cancelled() => break Some("The hub was stopped.".into()),
                _ = check.tick() => {
                    if self.abandoned(&n.terminals) {
                        break Some("Closed, because no browser came back to it.".into());
                    }
                    let ok: Result<i64, _> = sqlx::query_scalar("SELECT count(*) FROM users WHERE id=? AND role='admin' AND disabled=0").bind(&self.user_id).fetch_one(&n.db).await;
                    if ok.is_ok_and(|n| n == 0) {
                        break Some("The account may no longer use terminals.".into());
                    }
                }
            }
        };
        link.close().await;
        let line = super::Line {
            manager: Manager::Ssh.as_str(),
            target_id: Some(&self.target.id),
            target: &self.target.name,
            user: &self.user,
            client: "Dashboard",
            mcp: false,
            op: "ssh_terminal",
            params: "{}".into(),
            took: Duration::from_millis((now_ms() - self.created_at).max(0) as u64),
            exit: exit.map(i64::from),
            approval: "",
            ok: error.is_none(),
            error: error.as_deref(),
        };
        n.write_line(line).await;
        self.now.lock().unwrap().ended = Some(Ended { at: now_ms(), exit, error });
        self.news.send_replace(());
        n.changed();
    }
}

impl Viewer {
    /// The next thing to show. Safe to drop and call again.
    pub async fn next(&mut self) -> Option<Frame> {
        loop {
            self.news.borrow_and_update();
            if let Some(f) = self.ready() {
                return f;
            }
            tokio::select! {
                r = self.news.changed() => r.ok()?,
                () = tokio::time::sleep(Duration::from_secs(20)) => return Some(Frame::Ping),
            }
        }
    }
    fn ready(&mut self) -> Option<Option<Frame>> {
        let n = self.terminal.now.lock().unwrap();
        if self.number == 0 {
            return Some(None);
        }
        if n.viewer != self.number {
            self.number = 0;
            return Some(Some(Frame::Over(json!({"taken": true}))));
        }
        // A new window, or one that is so far behind that the output in between is gone.
        let reset = self.at.is_none_or(|at| at < n.screen.start);
        if reset || !self.greeted {
            let at = if reset { n.screen.start } else { self.at.unwrap_or(0) };
            self.at = Some(at);
            self.greeted = true;
            // Questions of programs in old output were answered long ago, or nobody waits for the answer any more.
            let old = if reset && !self.fresh { n.screen.end() } else { at };
            self.fresh = false;
            return Some(Some(Frame::Hello(json!({"from": at, "reset": reset, "old_until": old, "cut": n.screen.start > 0,
                "before": if reset { n.screen.before() } else { String::new() }, "cols": n.size.0, "rows": n.size.1}))));
        }
        let at = self.at.unwrap_or(0);
        if at < n.screen.end() {
            if n.drawn.is_some_and(|d| at.saturating_sub(d) >= AHEAD) {
                return None;
            }
            let b = n.screen.read(at, 64 * 1024);
            self.at = Some(at + b.len() as u64);
            return Some(Some(Frame::Data(b)));
        }
        let e = n.ended.clone()?;
        self.number = 0;
        Some(Some(Frame::Over(json!({"ended": true, "exit_code": e.exit, "error": e.error}))))
    }
    /// The browser has drawn everything up to here.
    pub fn drawn(&self, to: u64) {
        let mut n = self.terminal.now.lock().unwrap();
        if n.viewer == self.number {
            n.drawn = Some(to.min(n.screen.end()));
            drop(n);
            self.terminal.room.notify_one();
        }
    }
    /// Whether this window still has the terminal.
    pub fn current(&self) -> bool {
        self.terminal.now.lock().unwrap().viewer == self.number
    }
    pub fn terminal(&self) -> &Arc<Terminal> {
        &self.terminal
    }
}
impl Drop for Viewer {
    fn drop(&mut self) {
        let mut n = self.terminal.now.lock().unwrap();
        // `number` is 0 when the terminal ended or went to another window.
        if n.viewer == self.number {
            n.watched = false;
            n.left_at = now_ms();
            n.drawn = None;
            drop(n);
            self.terminal.room.notify_one();
        }
    }
}

impl Native {
    pub fn here(self: &Arc<Self>, user_id: &str) -> Here {
        self.terminals.here.entry(user_id.into()).or_default().0 += 1;
        Here(self.clone(), user_id.into())
    }
    pub async fn open_terminal(self: &Arc<Self>, user_id: &str, user: &str, target: &str, cols: u16, rows: u16, keep: bool) -> Result<Arc<Terminal>, Fail> {
        let h = self.host(target).ok_or_else(|| Fail::new("disabled", "This server is turned off or does not exist."))?;
        let t = h.target.load_full();
        if t.manager != Manager::Ssh {
            return Err(Fail::invalid("Terminals are only for the SSH Manager."));
        }
        if self.terminals.all.iter().filter(|t| t.now.lock().unwrap().ended.is_none()).count() >= MAX {
            return Err(Fail::new("busy", format!("{MAX} terminals are open. Close one first.")));
        }
        // The shared connection reports problems, and holds back repeated wrong passwords.
        self.link(&h).await?;
        let (timeout, _, keepalive) = self.times(&t);
        let secret = self.secret(&t).await.map_err(|e| Fail::new("credential", e.to_string()))?;
        let link = conn::dial(&t, &secret, timeout, keepalive).await?;
        let gone = |_| Fail::new("closed", format!("{} closed the connection.", t.name));
        let mut c = link.channel().await.map_err(gone)?;
        let (cols, rows) = sized(cols, rows);
        c.request_pty(false, "xterm-256color", cols.into(), rows.into(), 0, 0, &[(Pty::IUTF8, 1), (Pty::TTY_OP_ISPEED, 38400), (Pty::TTY_OP_OSPEED, 38400)])
            .await
            .map_err(gone)?;
        // Servers take what they allow and ignore the rest. The first is for all colours, the second for letters and lines
        // outside ASCII. A language that is set on the server wins over it.
        for (k, v) in [("COLORTERM", "truecolor"), ("LANG", "C.UTF-8")] {
            c.set_env(false, k, v).await.map_err(gone)?;
        }
        c.request_shell(true).await.map_err(gone)?;
        let refused = || Fail::new("exec_refused", "The server does not give this account a terminal.");
        let mut first = vec![];
        let answer = async {
            loop {
                match c.wait().await {
                    Some(ChannelMsg::Success) => return Ok(()),
                    Some(ChannelMsg::Data { data }) => first.extend_from_slice(&data),
                    Some(ChannelMsg::Failure | ChannelMsg::Close) | None => return Err(refused()),
                    _ => {}
                }
            }
        };
        tokio::time::timeout(timeout, answer).await.map_err(|_| refused())??;
        let (input, orders) = mpsc::unbounded_channel();
        let now = Now {
            screen: Screen::default(),
            name: String::new(),
            keep,
            size: (cols, rows),
            viewer: 0,
            watched: false,
            ever_watched: false,
            left_at: now_ms(),
            drawn: None,
            ended: None,
        };
        let term = Arc::new(Terminal {
            id: crypto::new_id(),
            user_id: user_id.into(),
            user: user.into(),
            target: t,
            created_at: now_ms(),
            now: Mutex::new(now),
            news: watch::channel(()).0,
            room: Notify::new(),
            input,
            waiting: AtomicUsize::new(0),
            close: CancellationToken::new(),
        });
        term.push(&first);
        let (from, to) = c.split();
        self.terminals.all.insert(term.id.clone(), term.clone());
        // The server may have been changed or turned off while this was connecting.
        self.check_terminals();
        let (feed, run) = (term.clone().feed(to, orders), term.clone().run(self.clone(), link, from));
        tokio::spawn(async move {
            // When the output ends, waiting input has nowhere to go.
            tokio::pin!(run);
            tokio::select! {
                () = &mut run => {}
                () = feed => run.await,
            }
        });
        self.changed();
        Ok(term)
    }

    /// The terminals of one person, oldest first. Nobody sees those of others.
    pub fn terminals_of(&self, user_id: &str) -> Vec<Arc<Terminal>> {
        let mut all: Vec<_> = self.terminals.all.iter().filter(|t| t.user_id == user_id).map(|t| t.clone()).collect();
        all.sort_by_key(|t| (t.created_at, t.id.clone()));
        all
    }
    pub fn terminal(&self, user_id: &str, id: &str) -> Result<Arc<Terminal>, Fail> {
        self.terminals.all.get(id).filter(|t| t.user_id == user_id).map(|t| t.clone()).ok_or_else(|| Fail::new("not_found", "This terminal is closed."))
    }
    pub fn close_terminal(&self, t: &Terminal) {
        self.terminals.all.remove(&t.id);
        t.close.cancel();
        self.changed();
    }
    /// Closes the terminals of servers that were deleted, turned off, or now have another address or account.
    pub(super) fn check_terminals(&self) {
        for t in &self.terminals.all {
            if !self.host(&t.target.id).is_some_and(|h| h.target.load().same_login(&t.target)) {
                t.close.cancel();
            }
        }
    }
    /// Forgets terminals that ended a day ago.
    pub(super) fn prune_terminals(&self) {
        let old = now_ms() - 86_400_000;
        self.terminals.all.retain(|_, t| t.now.lock().unwrap().ended.as_ref().is_none_or(|e| e.at > old));
    }
}

/// A name people give a terminal.
pub fn check_name(n: &str) -> Result<String, Fail> {
    let n = n.trim();
    if n.chars().count() > 60 || n.chars().any(char::is_control) {
        return Err(Fail::invalid("Use at most 60 characters for the name"));
    }
    Ok(redact(n))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_output_goes_but_its_switches_stay() {
        let mut s = Screen::default();
        s.push(b"\x1b[?1049h\x1b[?1000;1006h\x1b[31mred\x1b[?25l\x1b[?25h");
        assert_eq!(s.before(), "");
        let line = [b'x'; 99].iter().chain(b"\n").copied().collect::<Vec<u8>>();
        let mut sent = s.end();
        while s.start == 0 {
            s.push(&line);
            sent += 100;
        }
        assert_eq!(s.end(), sent);
        assert!(s.data.len() <= KEEP && s.data.len() > KEEP / 2);
        assert_eq!(s.before(), "\x1b[?25h\x1b[?1000h\x1b[?1006h\x1b[?1049h");
        assert_eq!(&s.read(s.start, 100)[..], &line[..], "begins with a whole line");
        assert_eq!(s.read(s.end(), 100).len(), 0);
        // A sequence that is cut in two still counts.
        s.open = b"\x1b[?10".to_vec();
        s.data = std::iter::once(&b"49l"[..]).chain(std::iter::repeat_n(&line[..], KEEP / 100 + 1)).flatten().copied().collect();
        s.push(b"y");
        assert!(s.before().ends_with("\x1b[?1049l"), "{:?}", s.before());
    }
}
