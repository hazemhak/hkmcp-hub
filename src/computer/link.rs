//! The connection of one agent: requests and their answers, its state, and the live view.
use super::{Computer, Computers, tools};
use crate::{gateway::upstream::ProgressSink, native::Fail, settings::now_ms};
use arc_swap::ArcSwap;
use axum::extract::ws::{Message, WebSocket};
use dashmap::DashMap;
use futures::{SinkExt, StreamExt};
use hkcua_protocol::{self as p, Image, Info, Mood, Outcome, Picture, Status, ToAgent, ToHub};
use rmcp::model::ProgressNotificationParam;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio_util::sync::CancellationToken;

const PING: Duration = Duration::from_secs(10);
const SILENCE: Duration = Duration::from_secs(35);

pub enum Answer {
    Done(Box<Outcome>),
    Look(Value),
    Picture(Box<Image>),
    /// The number that the sign-in screen wants signed.
    Challenge(Vec<u8>),
    /// Locked or unlocked, as asked.
    Did,
}

struct Waiting {
    answer: oneshot::Sender<Result<Answer, Fail>>,
    progress: Option<ProgressSink>,
    /// Work that is cancelled by a stop. Looking is not.
    work: bool,
}

/// A frame as the browser gets it: the length of a JSON text, the text, and the pictures one after another.
pub struct Frame {
    pub seq: u64,
    pub whole: bool,
    pub bytes: bytes::Bytes,
}

#[derive(Default)]
struct View {
    watchers: BTreeMap<u64, ()>,
    monitor: u32,
    picture: Option<Picture>,
    next: u64,
}

pub struct Link {
    pub id: String,
    pub info: ArcSwap<Info>,
    pub status: ArcSwap<Status>,
    pub since: i64,
    pub ip: String,
    /// Round trip in microseconds. 0 before the first answer.
    latency: AtomicU64,
    out: mpsc::UnboundedSender<ToAgent>,
    waiting: DashMap<String, Waiting>,
    /// One request at a time has the mouse and keyboard.
    pub turn: tokio::sync::Mutex<()>,
    pub closed: CancellationToken,
    pub frames: broadcast::Sender<Arc<Frame>>,
    view: Mutex<View>,
    /// Who controls it by hand, and through which view.
    manual: Mutex<Option<(u64, String)>>,
}

impl Link {
    pub fn send(&self, m: ToAgent) {
        // Fails only when the connection is over, and then everybody who waits is told.
        let _ = self.out.send(m);
    }
    pub fn latency_ms(&self) -> Option<f64> {
        Some(self.latency.load(Ordering::Relaxed)).filter(|n| *n > 0).map(|n| (n as f64 / 100.0).round() / 10.0)
    }
    /// What an app needs to know, and nothing more.
    pub fn brief(&self, c: &Computer) -> Value {
        let s = self.status.load();
        json!({"id": c.id, "name": c.name, "online": true, "state": s.mood, "can_unlock": super::unlock::possible(c, &self.info.load()), "app": s.app, "title": s.title, "latency_ms": self.latency_ms()})
    }

    /// Whether an app may work on it now. `unlock` is whether it may be unlocked from here, for the text of the error.
    pub fn usable(&self, unlock: bool) -> Result<(), Fail> {
        if let Some((_, who)) = &*self.manual.lock().unwrap() {
            return Err(Fail::new("manual_control", format!("{who} controls this computer by hand now. Try again later.")));
        }
        match self.status.load().mood {
            Mood::Stopped => {
                Err(Fail::new("stopped", "A person stopped this computer. Only a person can let the work go on, at the computer or in the dashboard."))
            }
            Mood::Paused => Err(Fail::new("paused", "This computer is paused. computer_control with the action resume lets the work go on.")),
            Mood::Locked if unlock => Err(Fail::new(
                "locked",
                "The computer is locked. computer_control with the action unlock unlocks it. If that does not help, it shows a prompt that only a person there can answer.",
            )),
            Mood::Locked => Err(Fail::new("locked", "The desktop is locked or shows a prompt of Windows. Somebody has to unlock it at the computer.")),
            _ => Ok(()),
        }
    }

    /// Sends a request once and waits for its answer. It is never sent again, because it may have run.
    pub async fn ask(&self, id: &str, m: ToAgent, limit: Duration, ct: &CancellationToken, progress: Option<ProgressSink>) -> Result<Answer, Fail> {
        let (tx, mut rx) = oneshot::channel();
        let work = matches!(m, ToAgent::Execute { .. });
        self.waiting.insert(id.into(), Waiting { answer: tx, progress, work });
        let _gone = Forget(self, id);
        if self.out.send(m).is_err() || self.closed.is_cancelled() {
            return Err(lost());
        }
        let r = tokio::select! {
            r = &mut rx => return r.unwrap_or_else(|_| Err(lost())),
            () = ct.cancelled() => "cancelled",
            () = self.closed.cancelled() => return Err(lost()),
            () = tokio::time::sleep(limit) => "timeout",
        };
        self.send(ToAgent::Cancel { id: id.into() });
        // The agent says how far it came.
        if let Ok(Ok(r)) = tokio::time::timeout(Duration::from_secs(2), rx).await {
            return r;
        }
        Err(match r {
            "timeout" => Fail::new("timeout", format!("The agent did not answer within {} s.", limit.as_secs())),
            _ => super::cancelled(),
        })
    }
    pub fn cancel(&self, id: &str) -> bool {
        let there = self.waiting.get(id).is_some_and(|w| w.work);
        if there {
            self.send(ToAgent::Cancel { id: id.into() });
        }
        there
    }
    pub fn cancel_all(&self) {
        let ids: Vec<String> = self.waiting.iter().filter(|w| w.work).map(|w| w.key().clone()).collect();
        ids.into_iter().for_each(|id| self.send(ToAgent::Cancel { id }));
    }
    /// Tells everybody who waits for work that it is over, without waiting for the agent.
    pub fn drop_all(&self, code: &'static str, why: &str) {
        let ids: Vec<String> = self.waiting.iter().filter(|w| w.work).map(|w| w.key().clone()).collect();
        for id in ids {
            self.answer(&id, Err(Fail::new(code, why)));
        }
    }
    pub fn revoke(self: &Arc<Self>) {
        self.send(ToAgent::Revoked);
        let l = self.clone();
        tokio::spawn(async move {
            // Time for the message to leave.
            tokio::time::sleep(Duration::from_millis(300)).await;
            l.closed.cancel();
        });
    }
    fn answer(&self, id: &str, r: Result<Answer, Fail>) {
        if let Some((_, w)) = self.waiting.remove(id) {
            let _ = w.answer.send(r);
        }
    }

    // ---- live view ----

    /// Starts to show the screen to one more browser. Ends when the result is dropped.
    pub fn watch(self: &Arc<Self>) -> Watcher {
        let mut v = self.view.lock().unwrap();
        v.next += 1;
        let id = v.next;
        let first = v.watchers.is_empty();
        v.watchers.insert(id, ());
        let frames = self.frames.subscribe();
        self.send(if first { ToAgent::Watch { monitor: Some(v.monitor), picture: v.picture } } else { ToAgent::Whole });
        Watcher { link: self.clone(), id, frames }
    }
    fn unwatch(&self, id: u64) {
        self.set_manual(id, None);
        let mut v = self.view.lock().unwrap();
        v.watchers.remove(&id);
        if v.watchers.is_empty() {
            v.picture = None;
            self.send(ToAgent::Watch { monitor: None, picture: None });
        }
    }
    /// Everybody who watches sees the same monitor.
    pub fn show(&self, monitor: Option<u32>, picture: Option<Picture>) {
        let mut v = self.view.lock().unwrap();
        v.monitor = monitor.unwrap_or(v.monitor);
        v.picture = picture.or(v.picture);
        self.send(ToAgent::Watch { monitor: Some(v.monitor), picture: v.picture });
    }
    /// Takes or gives back the mouse and keyboard. Returns whether this view has them now.
    pub fn set_manual(&self, view: u64, who: Option<&str>) -> bool {
        let mut m = self.manual.lock().unwrap();
        match (&*m, who) {
            (Some((v, _)), None) if *v == view => {
                *m = None;
                self.send(ToAgent::Manual { on: false });
                false
            }
            (None, Some(who)) => {
                *m = Some((view, who.into()));
                self.cancel_all();
                self.send(ToAgent::Manual { on: true });
                true
            }
            (Some((v, _)), _) => *v == view,
            (None, None) => false,
        }
    }
    pub fn has_hands(&self, view: u64) -> bool {
        self.manual.lock().unwrap().as_ref().is_some_and(|m| m.0 == view)
    }
    pub fn manual_by(&self) -> Option<String> {
        self.manual.lock().unwrap().as_ref().map(|m| m.1.clone())
    }
}

pub struct Watcher {
    pub link: Arc<Link>,
    pub id: u64,
    pub frames: broadcast::Receiver<Arc<Frame>>,
}
impl Drop for Watcher {
    fn drop(&mut self) {
        self.link.unwatch(self.id);
    }
}

struct Forget<'a>(&'a Link, &'a str);
impl Drop for Forget<'_> {
    fn drop(&mut self) {
        self.0.waiting.remove(self.1);
    }
}

fn lost() -> Fail {
    Fail::new("connection_lost", "The connection to the computer ended. The work may have been done in part: look at the state before you try again.")
}

fn pack(f: ToHub) -> Option<Frame> {
    let ToHub::Frame { seq, monitor, width, height, whole, tiles, capture_us, encode_us } = f else { return None };
    let head = json!({"seq": seq, "monitor": monitor, "width": width, "height": height, "whole": whole, "capture_us": capture_us, "encode_us": encode_us,
        "tiles": tiles.iter().map(|t| json!([t.x, t.y, t.w, t.h, t.mime, t.data.len()])).collect::<Vec<_>>()})
    .to_string();
    let mut b = Vec::with_capacity(4 + head.len() + tiles.iter().map(|t| t.data.len()).sum::<usize>());
    b.extend((head.len() as u32).to_le_bytes());
    b.extend(head.as_bytes());
    tiles.iter().for_each(|t| b.extend(&t.data));
    Some(Frame { seq, whole, bytes: b.into() })
}

/// What a new connection brought to prove itself.
pub enum Proof {
    Known(Computer),
    Pair(String),
}

/// Talks to an agent until the connection ends.
pub async fn serve(all: Arc<Computers>, mut s: WebSocket, proof: Proof, ip: String) {
    let Ok(Some(Ok(Message::Binary(b)))) = tokio::time::timeout(Duration::from_secs(10), s.recv()).await else { return };
    let Ok(ToHub::Hello { info }) = p::decode::<ToHub>(&b) else { return };
    let info = tidy(info);
    let (c, token) = match proof {
        Proof::Known(c) => (c, None),
        // The service gets its token at the computer, from an agent that was paired.
        Proof::Pair(_) if info.service => return,
        Proof::Pair(code) => match all.pair(&code, &info).await {
            Ok(Some((c, t))) => (c, Some(t)),
            Ok(None) => {
                // The agent shows this. 4001 tells it not to try the same code again.
                let _ = s.send(close(4001, "This code is wrong, was used, or has expired. Make a new one in the dashboard.")).await;
                return;
            }
            Err(e) => {
                tracing::error!(target: "computers", "pairing: {e}");
                return;
            }
        },
    };
    if info.protocol != p::PROTOCOL {
        let _ = s.send(close(4002, "This agent does not fit the version of the hub. Download the agent from the hub's dashboard again.")).await;
        return;
    }
    let service = info.service;
    // Both may be connected at the same time. What the computer is like, only the agent knows.
    let links = if service { &all.services } else { &all.links };
    let kept = if service { None } else { Some(json!(info).to_string()) };
    let r = sqlx::query("UPDATE computers SET info=coalesce(?,info),last_seen_at=? WHERE id=?").bind(kept).bind(now_ms()).bind(&c.id).execute(&all.db).await;
    if let Err(e) = r {
        tracing::error!(target: "computers", "{e}");
    }
    let (tx, mut out) = mpsc::unbounded_channel();
    let l = Arc::new(Link {
        id: c.id.clone(),
        info: ArcSwap::from_pointee(info),
        status: ArcSwap::default(),
        since: now_ms(),
        ip,
        latency: AtomicU64::new(0),
        out: tx,
        waiting: DashMap::new(),
        turn: Default::default(),
        closed: all.stop.child_token(),
        frames: broadcast::channel(8).0,
        view: Mutex::default(),
        manual: Mutex::default(),
    });
    let newer = super::downloads::version().filter(|v| tools::newer(v, &l.info.load().agent_version));
    l.send(ToAgent::Welcome {
        computer_id: c.id.clone(),
        token,
        name: Some(c.name.clone()),
        policy: c.rules.policy(),
        newer,
        unlock_key: Some(super::unlock::public_key(&all.native.key, &c.id)),
        sign_in: true,
    });
    if let Some(old) = links.insert(c.id.clone(), l.clone()) {
        // The agent came back before the hub saw that its old connection was gone.
        old.closed.cancel();
    }
    // It may have been changed, turned off or revoked while this was set up. From here on changes reach it.
    match all.get(&c.id).await {
        Ok(Some(now)) if now.enabled && !now.revoked => l.send(ToAgent::Policy { policy: now.rules.policy() }),
        _ => l.closed.cancel(),
    }
    tracing::info!(target: "computers", "{}{} is connected from {}", c.name, if service { " (its service)" } else { "" }, l.ip);
    all.changed();

    let (mut sink, mut stream) = s.split();
    let writer = {
        let l = l.clone();
        tokio::spawn(async move {
            loop {
                let m = tokio::select! {
                    // First what waits, so that the reason of a goodbye still leaves.
                    biased;
                    m = out.recv() => m,
                    () = l.closed.cancelled() => break,
                };
                let Some(m) = m else { break };
                let sent = tokio::time::timeout(Duration::from_secs(30), sink.send(Message::Binary(p::encode(&m).into()))).await;
                if !matches!(sent, Ok(Ok(()))) {
                    break;
                }
            }
            l.closed.cancel();
            let _ = tokio::time::timeout(Duration::from_secs(2), sink.close()).await;
        })
    };
    let zero = Instant::now();
    let mut ping = tokio::time::interval(PING);
    let quiet = tokio::time::sleep(SILENCE);
    tokio::pin!(quiet);
    loop {
        let m = tokio::select! {
            m = stream.next() => m,
            _ = ping.tick() => {
                l.send(ToAgent::Ping { t: zero.elapsed().as_micros() as u64 });
                continue;
            }
            () = &mut quiet => break,
            () = l.closed.cancelled() => break,
        };
        quiet.as_mut().reset(tokio::time::Instant::now() + SILENCE);
        let b = match m {
            Some(Ok(Message::Binary(b))) => b,
            Some(Ok(Message::Close(_)) | Err(_)) | None => break,
            _ => continue,
        };
        let m = match p::decode::<ToHub>(&b) {
            Ok(m) => m,
            Err(e) => {
                tracing::warn!(target: "computers", "{} sent something the hub cannot read: {e}", c.name);
                continue;
            }
        };
        match m {
            ToHub::Done { id, outcome } => l.answer(&id, Ok(Answer::Done(Box::new(outcome)))),
            ToHub::Look { id, state } => l.answer(&id, Ok(Answer::Look(state))),
            ToHub::Picture { id, image } => l.answer(&id, Ok(Answer::Picture(Box::new(image)))),
            ToHub::Challenge { id, nonce } => l.answer(&id, Ok(Answer::Challenge(nonce))),
            ToHub::Did { id } => l.answer(&id, Ok(Answer::Did)),
            ToHub::Failed { id, code, message } => l.answer(&id, Err(Fail::new(tools::code(&code), message))),
            ToHub::Progress { id, step, of, label } => {
                if let Some(sink) = l.waiting.get(&id).and_then(|w| w.progress.clone()) {
                    let n = ProgressNotificationParam::new(sink.token, f64::from(step)).with_total(f64::from(of)).with_message(label);
                    // Not awaited here: a slow app must not hold up the computer.
                    tokio::spawn(async move { drop(tokio::time::timeout(Duration::from_secs(5), sink.peer.notify_progress(n)).await) });
                }
            }
            ToHub::Status { status } => {
                let news = l.status.load().mood != status.mood;
                l.status.store(Arc::new(status));
                if news {
                    all.changed();
                }
            }
            // It stays what it was when it came.
            ToHub::Info { info } | ToHub::Hello { info } if info.service == service => {
                l.info.store(Arc::new(tidy(info)));
                all.changed();
            }
            f @ ToHub::Frame { .. } => {
                if let Some(f) = pack(f) {
                    let _ = l.frames.send(Arc::new(f));
                }
            }
            ToHub::Pong { t } => l.latency.store((zero.elapsed().as_micros() as u64).saturating_sub(t).max(1), Ordering::Relaxed),
            ToHub::Note { kind, text } => {
                let who = crate::native::Caller {
                    from: crate::native::From::Admin,
                    user_id: String::new(),
                    user: l.info.load().user.clone(),
                    client_id: String::new(),
                    client: "At the computer".into(),
                    confirmed: false,
                };
                let op: String = kind.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(40).collect();
                let failed = op.ends_with("_failed").then_some(text.as_str());
                all.note(&c, &who, &op, &json!({"note": text}), Duration::ZERO, "", failed).await;
            }
            ToHub::Info { .. } | ToHub::Hello { .. } | ToHub::Unknown => {}
        }
    }
    l.closed.cancel();
    // Everybody who still waits gets their answer from `closed`.
    links.remove_if(&c.id, |_, x| Arc::ptr_eq(x, &l));
    let _ = sqlx::query("UPDATE computers SET last_seen_at=? WHERE id=?").bind(now_ms()).bind(&c.id).execute(&all.db).await;
    tracing::info!(target: "computers", "{}{} is not connected any more", c.name, if service { " (its service)" } else { "" });
    all.changed();
    let _ = writer.await;
}

fn close(code: u16, why: &str) -> Message {
    Message::Close(Some(axum::extract::ws::CloseFrame { code, reason: why.into() }))
}
/// Keeps what an agent says about itself short.
fn tidy(mut i: Info) -> Info {
    for s in [&mut i.name, &mut i.agent_version, &mut i.os, &mut i.arch, &mut i.user] {
        *s = s.chars().filter(|c| !c.is_control()).take(100).collect();
    }
    i.accounts.truncate(50);
    for s in i.accounts.iter_mut().flat_map(|a| [&mut a.id, &mut a.name]) {
        *s = s.chars().filter(|c| !c.is_control()).take(200).collect();
    }
    i.monitors.truncate(16);
    i.features.truncate(100);
    i
}
