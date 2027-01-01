//! The connection to the hub: one outgoing WebSocket, that comes back by itself.
use crate::{
    config::{Config, hex},
    exec, input, live, service,
    shared::{Job, SHARED, for_chat},
    sys, uia, unlock, update, win,
};
use futures_util::{SinkExt, StreamExt};
use hkcua_protocol::{Hand, Monitor, Need, PAIR_SCHEME, Policy, SOCKET_PATH, Shot, ToAgent, ToHub, decode, encode};
use sha2::{Digest, Sha256};
use std::{
    sync::{Arc, Mutex, OnceLock, atomic::Ordering::SeqCst, mpsc},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
    sync::{mpsc as channel, oneshot},
};
use tokio_tungstenite::{
    WebSocketStream, client_async_with_config,
    tungstenite::{Error, Message, client::IntoClientRequest, protocol::WebSocketConfig},
};

pub trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}
pub type Socket = WebSocketStream<Box<dyn Stream>>;

/// Why there is no connection.
#[derive(Debug, Clone, PartialEq)]
pub enum Trouble {
    /// Windows does not trust the hub's certificate. A person has to compare this fingerprint with the dashboard.
    Certificate(String),
    /// The certificate is another one than the one that was confirmed.
    Changed(String),
    /// Trying the same again makes no sense.
    Refused(String),
    Network(String),
}
impl std::fmt::Display for Trouble {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use crate::ui::t;
        match self {
            Self::Certificate(p) => write!(f, "{} {p}", t("Windows does not trust the certificate of this hub.", "لا يثق ويندوز بشهادة هذا الخادم.")),
            Self::Changed(p) => write!(
                f,
                "{} {p}",
                t("The certificate of the hub changed. Connect again to confirm the new one.", "تغيّرت شهادة الخادم. اتصل من جديد لتأكيد الشهادة الجديدة.")
            ),
            Self::Refused(m) | Self::Network(m) => f.write_str(m),
        }
    }
}

/// Hears how it went.
pub type Told = Box<dyn FnOnce(Result<(), Trouble>) + Send>;
/// A person asks to connect this computer to a hub.
pub struct Pair {
    pub hub: String,
    pub code: String,
    pub fingerprint: String,
    pub answer: Told,
}
pub enum Wish {
    Pair(Pair),
    /// Try again now, or notice that the settings changed.
    Again,
}
/// The hub knows the service that signs people in.
pub static SIGN_IN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static WISHES: OnceLock<channel::UnboundedSender<Wish>> = OnceLock::new();
pub fn wish(w: Wish) {
    if let Some(s) = WISHES.get() {
        let _ = s.send(w);
    }
}

/// Takes the address apart: whether it is https, host, port, and the path before the hub's own.
fn parts(hub: &str) -> Result<(bool, String, u16, String), Trouble> {
    let bad =
        || Trouble::Refused(crate::ui::t("The hub address must look like https://hub.example.", "يجب أن يكون عنوان الخادم مثل https://hub.example.").into());
    let h = hub.trim().trim_end_matches('/');
    let h = if h.contains("://") { h.to_string() } else { format!("https://{h}") };
    let u: tokio_tungstenite::tungstenite::http::Uri = h.parse().map_err(|_| bad())?;
    let tls = match u.scheme_str() {
        Some("https") => true,
        Some("http") => false,
        _ => return Err(bad()),
    };
    let host = u.host().filter(|h| !h.is_empty()).ok_or_else(bad)?.to_string();
    let bare = host.trim_matches(['[', ']']);
    if !tls && !(bare == "localhost" || bare.parse::<std::net::IpAddr>().is_ok_and(|i| i.is_loopback())) {
        return Err(Trouble::Refused(
            crate::ui::t(
                "The hub needs an https address. Turn https on in the hub's network settings, or use its address behind your proxy.",
                "يحتاج الخادم إلى عنوان https. فعّل https في إعدادات شبكة الخادم، أو استخدم عنوانه خلف الوكيل.",
            )
            .into(),
        ));
    }
    Ok((tls, host, u.port_u16().unwrap_or(if tls { 443 } else { 80 }), u.path().trim_end_matches('/').to_string()))
}

pub fn network(e: impl std::fmt::Display) -> Trouble {
    Trouble::Network(format!("{} {e}", crate::ui::t("The hub cannot be reached.", "لا يمكن الوصول إلى الخادم.")))
}
async fn tcp(host: &str, port: u16) -> Result<TcpStream, Trouble> {
    let s =
        tokio::time::timeout(Duration::from_secs(15), TcpStream::connect((host.trim_matches(['[', ']']), port))).await.map_err(network)?.map_err(network)?;
    s.set_nodelay(true).map_err(network)?;
    Ok(s)
}
/// Opens the encrypted connection. `pin` is the fingerprint of a certificate that a person confirmed.
async fn secure(host: &str, port: u16, pin: &str) -> Result<Box<dyn Stream>, Trouble> {
    let open = async |any: bool| {
        let c = native_tls::TlsConnector::builder().danger_accept_invalid_certs(any).danger_accept_invalid_hostnames(any).build().map_err(network)?;
        let s = tcp(host, port).await?;
        tokio::time::timeout(Duration::from_secs(15), tokio_native_tls::TlsConnector::from(c).connect(host.trim_matches(['[', ']']), s))
            .await
            .map_err(network)?
            .map_err(network)
    };
    let first = match open(false).await {
        Ok(s) => return Ok(Box::new(s)),
        Err(e) => e,
    };
    // Without a check only the fingerprint is read. Nothing is sent before it fits.
    let Ok(s) = open(true).await else { return Err(first) };
    let der = s.get_ref().peer_certificate().ok().flatten().and_then(|c| c.to_der().ok()).ok_or(first)?;
    let found = hex(&Sha256::digest(&der));
    if pin.is_empty() {
        return Err(Trouble::Certificate(found));
    }
    if plain(pin) != found {
        return Err(Trouble::Changed(found));
    }
    Ok(Box::new(s))
}
fn plain(p: &str) -> String {
    p.chars().filter(char::is_ascii_hexdigit).collect::<String>().to_lowercase()
}

pub async fn connect(hub: &str, pin: &str, auth: &str) -> Result<Socket, Trouble> {
    let (tls, host, port, path) = parts(hub)?;
    let stream: Box<dyn Stream> = if tls { secure(&host, port, pin).await? } else { Box::new(tcp(&host, port).await?) };
    let mut r = format!("{}://{host}:{port}{path}{SOCKET_PATH}", if tls { "wss" } else { "ws" }).into_client_request().map_err(network)?;
    r.headers_mut().insert("authorization", auth.parse().map_err(|_| Trouble::Refused("The code has characters that no code has.".into()))?);
    let c = WebSocketConfig::default().max_message_size(Some(hkcua_protocol::MAX_MESSAGE)).max_frame_size(Some(hkcua_protocol::MAX_MESSAGE));
    match tokio::time::timeout(Duration::from_secs(20), client_async_with_config(r, stream, Some(c))).await.map_err(network)? {
        Ok((ws, _)) => Ok(ws),
        Err(Error::Http(r)) => {
            let said = r
                .body()
                .as_ref()
                .and_then(|b| serde_json::from_slice::<serde_json::Value>(b).ok())
                .and_then(|v| v["error"]["message"].as_str().map(String::from));
            Err(match r.status().as_u16() {
                401 | 403 => Trouble::Refused(
                    said.unwrap_or_else(|| crate::ui::t("The hub refused this computer. Pair it again.", "رفض الخادم هذا الكمبيوتر. اربطه من جديد.").into()),
                ),
                200 | 400 | 404 | 426 if said.is_none() => Trouble::Refused(
                    crate::ui::t(
                        "This address answers, but not as a hub with the Computer Use Manager. Behind a reverse proxy, WebSocket has to be turned on there.",
                        "هذا العنوان يجيب، لكن ليس كخادم فيه مدير استخدام الكمبيوتر. خلف وكيل عكسي يجب تفعيل WebSocket فيه.",
                    )
                    .into(),
                ),
                s => Trouble::Network(said.unwrap_or_else(|| format!("The hub answered {s}."))),
            })
        }
        Err(e) => Err(network(e)),
    }
}

struct Work {
    look: mpsc::Sender<ToAgent>,
    live: mpsc::Sender<live::Order>,
}

/// Talks to the hub until the connection ends. `paired` is called once the hub gave a token.
async fn talk(
    ws: Socket,
    work: &Work,
    hub: &str,
    pin: &str,
    wishes: &mut channel::UnboundedReceiver<Wish>,
    mut paired: Option<Told>,
) -> Result<Option<Wish>, Trouble> {
    let (mut sink, mut stream) = ws.split();
    let (tx, mut out) = channel::unbounded_channel::<ToHub>();
    let hello = ToHub::Hello { info: sys::info() };
    sink.send(Message::Binary(encode(&hello).into())).await.map_err(network)?;
    let (gone_tx, mut gone) = oneshot::channel::<()>();
    let writer = tokio::spawn(async move {
        while let Some(m) = out.recv().await {
            let b = Message::Binary(encode(&m).into());
            if !matches!(tokio::time::timeout(Duration::from_secs(30), sink.send(b)).await, Ok(Ok(()))) {
                break;
            }
        }
        let _ = sink.close().await;
        let _ = gone_tx.send(());
    });
    let mut shown: Option<Monitor> = None;
    let mut tick = tokio::time::interval(Duration::from_secs(3));
    let mut heard = Instant::now();
    let mut new = update::Incoming::default();
    let result = loop {
        let m = tokio::select! {
            m = stream.next() => m,
            _ = tick.tick() => {
                if heard.elapsed() > Duration::from_secs(35) {
                    break Err(network(crate::ui::t("It stopped answering.", "توقف عن الإجابة.")));
                }
                if service::resting() {
                    break Ok(None);
                }
                if SHARED.online.load(SeqCst) {
                    SHARED.tell(ToHub::Status { status: SHARED.status() });
                    if !SHARED.busy() && !SHARED.watched.load(SeqCst) {
                        exec::rest();
                    }
                }
                continue;
            }
            w = wishes.recv() => match w {
                Some(Wish::Again) if SHARED.config.load().paired() && SHARED.config.load().hub == hub => {
                    SHARED.tell(ToHub::Info { info: sys::info() });
                    continue;
                }
                w => break Ok(w),
            },
            _ = &mut gone => break Err(network("")),
        };
        heard = Instant::now();
        let b = match m {
            Some(Ok(Message::Binary(b))) => b,
            Some(Ok(Message::Close(c))) => {
                let (code, why) = c.map_or((0, String::new()), |c| (u16::from(c.code), c.reason.to_string()));
                break Err(if matches!(code, 4001 | 4002) { Trouble::Refused(why) } else { network(why) });
            }
            Some(Ok(_)) => continue,
            Some(Err(e)) => break Err(network(e)),
            None => break Err(network("")),
        };
        let m = match decode::<ToAgent>(&b) {
            Ok(m) => m,
            Err(_) => continue,
        };
        match m {
            ToAgent::Welcome { computer_id, token, name, policy, newer, unlock_key, sign_in } => {
                SIGN_IN.store(sign_in, SeqCst);
                let key = unlock_key.unwrap_or_default();
                let old = SHARED.config.load_full();
                if token.is_some() || old.unlock_key != key || old.computer != computer_id {
                    let mut c = Config::clone(&old);
                    if let Some(t) = token {
                        (c.hub, c.fingerprint) = (hub.into(), pin.into());
                        c.set_token(Some(&format!("{computer_id}.{t}")));
                    }
                    (c.unlock_key, c.computer) = (key, computer_id);
                    if let Err(e) = c.save() {
                        break Err(Trouble::Refused(format!("{} {e}", crate::ui::t("The settings could not be saved.", "تعذّر حفظ الإعدادات."))));
                    }
                }
                SHARED.policy.store(Arc::new(policy));
                *SHARED.out.lock().unwrap() = Some(tx.clone());
                SHARED.online.store(true, SeqCst);
                // What it said at first was before it knew the hub's key.
                SHARED.tell(ToHub::Info { info: sys::info() });
                SHARED.name.store(Arc::new(name.unwrap_or_default()));
                let mut news = format!("{} {hub}", crate::ui::t("Connected to", "متصل بـ"));
                if let Some(v) = newer {
                    news += &format!("\n{} {v}", crate::ui::t("The hub has a newer version of this agent:", "لدى الخادم إصدار أحدث من هذا البرنامج:"));
                }
                SHARED.news.store(Arc::new(news));
                SHARED.moved();
                if let Some(p) = paired.take() {
                    p(Ok(()));
                }
            }
            ToAgent::Policy { policy } => set_policy(policy),
            ToAgent::Execute { id, request, timeout_ms, who } => {
                unlock::touch();
                if SHARED.first_time(&id) {
                    SHARED.begin(Job::new(id, request, who, Duration::from_millis(timeout_ms)));
                } else {
                    SHARED.tell(ToHub::Failed { id, code: "duplicate".into(), message: "This request ran already. It is not run again.".into() });
                }
            }
            m @ (ToAgent::State { .. } | ToAgent::Screenshot { .. }) => {
                unlock::touch();
                let _ = work.look.send(m);
            }
            ToAgent::Unlock { id } => unlock::ask(id),
            ToAgent::UnlockProof { id, signature } => unlock::prove(id, signature),
            ToAgent::Lock { id } => unlock::lock(id),
            ToAgent::Cancel { id } => SHARED.cancel(&id),
            ToAgent::Stop => SHARED.stop(crate::ui::t("Stopped in the dashboard", "أُوقف من لوحة التحكم")),
            ToAgent::Pause => SHARED.pause(),
            ToAgent::Resume { person } => SHARED.resume(person),
            ToAgent::Manual { on } => {
                SHARED.manual.store(on && SHARED.permissions().input, SeqCst);
                input::release();
                SHARED.ring();
                SHARED.moved();
            }
            ToAgent::Hands { events } => hands(&events, shown.as_ref()),
            ToAgent::Watch { monitor, picture } => {
                let monitor = monitor.filter(|_| SHARED.permissions().view);
                shown = monitor.and_then(|i| sys::monitors().into_iter().find(|m| m.index == i));
                let _ = work.live.send(match monitor {
                    Some(m) => live::Order::Watch(m, picture.unwrap_or(SHARED.policy.load().picture)),
                    None => live::Order::End,
                });
            }
            ToAgent::Whole => drop(work.live.send(live::Order::Whole)),
            ToAgent::Shown { seq } => drop(work.live.send(live::Order::Shown(seq))),
            ToAgent::Ping { t } => drop(tx.send(ToHub::Pong { t })),
            ToAgent::Update { version, signature, total, offset, data } => match new.add(&version, &signature, total, offset, &data) {
                Ok(false) => {}
                Ok(true) => {
                    SHARED.note("computer_agent_updated", format!("{} to {version}", sys::VERSION));
                    // Time for the note to leave.
                    tokio::time::sleep(Duration::from_millis(300)).await;
                    update::restart();
                }
                Err(e) => {
                    new = update::Incoming::default();
                    SHARED.note("computer_agent_update_failed", e);
                }
            },
            ToAgent::Revoked => {
                let mut c = Config::clone(&SHARED.config.load());
                c.set_token(None);
                let _ = c.save();
                break Err(Trouble::Refused(
                    crate::ui::t(
                        "The hub took this computer's access away. Pair it again to use it.",
                        "سحب الخادم صلاحية هذا الكمبيوتر. اربطه من جديد لاستخدامه.",
                    )
                    .into(),
                ));
            }
            // Only the service signs people in.
            ToAgent::SignIn { .. } | ToAgent::Unknown => {}
        }
    };
    SHARED.online.store(false, SeqCst);
    *SHARED.out.lock().unwrap() = None;
    SHARED.lost();
    let _ = work.live.send(live::Order::End);
    crate::ui::refresh();
    writer.abort();
    if let (Some(p), Err(e)) = (paired, &result) {
        p(Err(e.clone()));
    }
    result
}

fn set_policy(p: Policy) {
    SHARED.policy.store(Arc::new(p));
    uia::forget();
    SHARED.ring();
    crate::ui::refresh();
}

/// Mouse and keyboard of a person in the dashboard.
fn hands(all: &[Hand], m: Option<&Monitor>) {
    use input::Event;
    if !SHARED.manual.load(SeqCst) || !SHARED.permissions().allows(Need::Input) {
        return;
    }
    let at = |x: f32, y: f32| {
        let m = m?;
        let p = |v: f32, start: i32, size: u32| start + (v.clamp(0.0, 1.0) * size as f32).min(size as f32 - 1.0) as i32;
        Some((p(x, m.x, m.width), p(y, m.y, m.height)))
    };
    // The rules about programs count for people too.
    let below = |x, y| {
        let w = win::root(unsafe { windows::Win32::UI::WindowsAndMessaging::WindowFromPoint(windows::Win32::Foundation::POINT { x, y }) });
        win::check(w).ok().map(|_| w)
    };
    // Keys go to the window that was clicked just before, so that click is sent first and gets a moment to work.
    let front = |e: &mut Vec<Event>, clicked: &mut Option<_>| {
        if let Some(w) = clicked.take() {
            let _ = input::send(e, true);
            e.clear();
            for _ in 0..30 {
                if win::front().map(win::root) == Some(w) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        input::check_front().is_ok()
    };
    let mut clicked = None;
    let mut e = vec![];
    for h in all {
        match h {
            Hand::Move { x, y } => e.extend(at(*x, *y).map(|(x, y)| Event::Move(x, y))),
            Hand::Button { x, y, button, down } => {
                if let Some((x, y)) = at(*x, *y)
                    && let w = below(x, y)
                    && (!down || w.is_some())
                {
                    if *down {
                        clicked = w;
                    }
                    e.extend([Event::Move(x, y), Event::Button(*button, *down)]);
                }
            }
            Hand::Wheel { x, y, dx, dy } => {
                if let Some((x, y)) = at(*x, *y)
                    && below(x, y).is_some()
                {
                    let n = |v: f32| (v.clamp(-20.0, 20.0) * input::WHEEL as f32) as i32;
                    e.extend([Event::Move(x, y), Event::Wheel { dx: n(*dx), dy: -n(*dy) }]);
                }
            }
            Hand::Key { code, down } => {
                if let Some(k) = input::browser_code(code)
                    && (!down || front(&mut e, &mut clicked))
                {
                    e.push(Event::Key(k, *down));
                }
            }
            Hand::Text { text } => {
                if front(&mut e, &mut clicked) {
                    e.extend(input::text(&text.chars().take(5000).collect::<String>()).concat());
                }
            }
        }
    }
    if !e.is_empty() {
        let _ = input::send(&e, true);
    }
}

/// The thread for looking: states and pictures, also while other work runs.
fn looker(orders: &mpsc::Receiver<ToAgent>) {
    let mut ui = uia::Uia::new().ok();
    while let Ok(m) = orders.recv() {
        let (ToAgent::State { id, .. } | ToAgent::Screenshot { id, .. }) = &m else { continue };
        let id = id.clone();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if !SHARED.permissions().view {
                return ToHub::Failed { id: id.clone(), code: "not_allowed".into(), message: "Looking at the screen is not allowed on this computer.".into() };
            }
            if ui.is_none() {
                ui = uia::Uia::new().ok();
            }
            match (&m, &ui) {
                (ToAgent::State { look, .. }, Some(u)) => ToHub::Look { id: id.clone(), state: exec::look(u, look) },
                (ToAgent::Screenshot { shot, .. }, _) => match picture(shot) {
                    Ok(image) => ToHub::Picture { id: id.clone(), image },
                    Err(f) => ToHub::Failed { id: id.clone(), code: f.code.into(), message: f.message },
                },
                _ => ToHub::Failed { id: id.clone(), code: "failed".into(), message: "UI Automation does not work on this computer.".into() },
            }
        }));
        SHARED.tell(r.unwrap_or_else(|_| ToHub::Failed { id, code: "failed".into(), message: "The agent had an error of its own.".into() }));
    }
}
fn picture(s: &Shot) -> crate::shared::Res<hkcua_protocol::Image> {
    crate::picture::shot(s)
}

/// The thread for work: one request after the other.
fn worker(jobs: &mpsc::Receiver<Arc<Job>>) {
    let mut ui = uia::Uia::new().ok();
    while let Ok(j) = jobs.recv() {
        for_chat(j.chat.is_some());
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if ui.is_none() {
                ui = uia::Uia::new().ok();
            }
            ui.as_ref().map(|u| exec::run(u, &j))
        }));
        let m = match r {
            Ok(Some(outcome)) => ToHub::Done { id: j.id.clone(), outcome },
            Ok(None) => ToHub::Failed { id: j.id.clone(), code: "failed".into(), message: "UI Automation does not work on this computer.".into() },
            Err(_) => ToHub::Failed { id: j.id.clone(), code: "failed".into(), message: "The agent had an error of its own.".into() },
        };
        // Released before the answer, so that the next request finds a clean keyboard.
        SHARED.end(&j.id);
        match &j.chat {
            Some(c) => drop(c.send(m)),
            None => SHARED.tell(m),
        }
    }
}

/// Starts all threads that work for the hub.
pub fn start() {
    let (jobs, jobs_in) = mpsc::channel();
    let (look, look_in) = mpsc::channel();
    let (live, live_in) = mpsc::channel();
    *SHARED.jobs.lock().unwrap() = Some(jobs);
    let named = |n: &str| std::thread::Builder::new().name(n.into());
    named("work").spawn(move || worker(&jobs_in)).expect("a thread");
    named("look").spawn(move || looker(&look_in)).expect("a thread");
    named("live").spawn(move || live::run(&live_in)).expect("a thread");
    service::follow();
    let (tx, wishes) = channel::unbounded_channel();
    let _ = WISHES.set(tx);
    named("hub")
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
            rt.block_on(keep(Work { look, live }, wishes));
        })
        .expect("a thread");
}

fn say(s: impl Into<String>) {
    SHARED.news.store(Arc::new(s.into()));
    crate::ui::refresh();
}
async fn keep(work: Work, mut wishes: channel::UnboundedReceiver<Wish>) {
    let mut wait = Duration::from_secs(1);
    let mut next: Option<Wish> = None;
    loop {
        if let Some(Wish::Pair(p)) = next.take() {
            say(crate::ui::t("Connecting…", "جارٍ الاتصال…"));
            let auth = format!("{PAIR_SCHEME} {}", p.code.trim());
            match connect(&p.hub, &p.fingerprint, &auth).await {
                Ok(ws) => {
                    let r = talk(ws, &work, &p.hub, &p.fingerprint, &mut wishes, Some(p.answer)).await;
                    match r {
                        Ok(w) => next = w,
                        Err(e) => say(e.to_string()),
                    }
                }
                Err(e) => {
                    say(e.to_string());
                    (p.answer)(Err(e));
                }
            }
            wait = Duration::from_secs(1);
            continue;
        }
        let c = SHARED.config.load().clone();
        let Some(token) = c.token() else {
            if SHARED.news.load().is_empty() {
                say(crate::ui::t("This computer is not paired yet.", "لم يُربط هذا الكمبيوتر بعد."));
            }
            next = wishes.recv().await;
            if next.is_none() {
                return;
            }
            continue;
        };
        if service::resting() {
            say(crate::ui::t("Another account of this computer is in use now.", "حساب آخر على هذا الكمبيوتر قيد الاستخدام الآن."));
            tokio::select! {
                () = tokio::time::sleep(Duration::from_secs(1)) => {}
                w = wishes.recv() => next = w.filter(|w| matches!(w, Wish::Pair(_))),
            }
            wait = Duration::from_secs(1);
            continue;
        }
        let started = Instant::now();
        let r = match connect(&c.hub, &c.fingerprint, &format!("Bearer {token}")).await {
            Ok(ws) => talk(ws, &work, &c.hub, &c.fingerprint, &mut wishes, None).await,
            Err(e) => Err(e),
        };
        let trouble = match r {
            Ok(w) => {
                next = w;
                continue;
            }
            Err(e) => e,
        };
        say(trouble.to_string());
        if started.elapsed() > Duration::from_secs(30) {
            wait = Duration::from_secs(1);
        }
        // Access can be given back in the dashboard, so it keeps trying, but slowly.
        if matches!(trouble, Trouble::Refused(_) | Trouble::Changed(_)) {
            wait = Duration::from_secs(30);
        }
        // Not all computers of a hub come back in the same moment.
        let extra = Duration::from_millis(crate::shared::now_us() % 500);
        tokio::select! {
            () = tokio::time::sleep(wait + extra) => {}
            w = wishes.recv() => next = w.filter(|w| matches!(w, Wish::Pair(_))),
        }
        wait = (wait * 2).min(Duration::from_secs(30));
    }
}

/// Used by the setup window to wait for an answer without a runtime.
pub type Answer = Arc<Mutex<Option<Result<(), Trouble>>>>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hub_addresses() {
        assert_eq!(parts("hub.example").unwrap(), (true, "hub.example".into(), 443, String::new()));
        assert_eq!(parts("https://hub.example:8443/hub/").unwrap(), (true, "hub.example".into(), 8443, "/hub".into()));
        assert_eq!(parts("http://127.0.0.1:8080").unwrap().2, 8080);
        assert!(parts("http://10.0.0.5:8080").is_err());
        assert!(parts("ftp://x").is_err() && parts("").is_err());
        assert_eq!(plain("AB:cd 12"), "abcd12");
    }
}
