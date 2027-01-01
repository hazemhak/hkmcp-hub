//! The service that is there before anybody signs in. It starts with Windows, keeps a connection to the hub, signs in the
//! accounts that a person set up here when the hub asks for it, and starts the agent for them.
//!
//! It runs as Windows itself, so it is small: it takes no work, and the only things that come from the hub are a request to
//! sign in, one to lock, and a new version with the project's signature. Who may sign in is checked by the add-on for the
//! sign-in screen, as for unlocking. Its program lies below Program Files, where only administrators can change it.
use crate::{
    config::{Config, Handover, hex, unhex},
    net::{self, Trouble},
    shared::{Res, SHARED, fail},
    store::{self, Entry, Key, wide},
    sys,
    ui::t,
    unlock, update,
};
use futures_util::{SinkExt, StreamExt};
use hkcua_protocol::{
    Account, Info, Permissions, ToAgent, ToHub, decode, encode,
    unlock::{ACCEPTED, BAD_SIGNATURE, HELLO_FOR, NONCE, REFUSED, pipe},
};
use std::{
    collections::BTreeSet,
    fs::File,
    io::{Read, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::SeqCst},
        mpsc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, ERROR_SERVICE_DOES_NOT_EXIST, ERROR_SERVICE_EXISTS, HANDLE},
        Security::{LOGON32_LOGON_INTERACTIVE, LOGON32_PROVIDER_DEFAULT, LogonUserW},
        Storage::FileSystem::{DELETE, MOVEFILE_DELAY_UNTIL_REBOOT, MoveFileExW, SECURITY_IDENTIFICATION},
        System::{
            Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock},
            Registry::REG_BINARY,
            RemoteDesktop::*,
            Services::*,
            Threading::{
                CREATE_UNICODE_ENVIRONMENT, CreateProcessAsUserW, GetCurrentProcessId, OpenProcess, PROCESS_INFORMATION, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, QueryFullProcessImageNameW, STARTUPINFOW, TerminateProcess,
            },
        },
    },
    core::{PCWSTR, PWSTR, w},
};

/// What the service knows. Everybody on the computer may read it, except for the token.
const ROOT: &str = r"SOFTWARE\HKCUA\Service";
const SECRET: &str = r"SOFTWARE\HKCUA\Service\Secret";
const NAME: PCWSTR = w!("HKCUA");
const SEAL: &str = "HKCUA service token";

/// Where its program is.
pub fn program() -> PathBuf {
    unlock::folder().join("HKCUA.exe")
}
fn same_file(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}
/// Whether this agent was started by the service, which then also replaces it.
pub fn started_this() -> bool {
    static P: LazyLock<bool> = LazyLock::new(|| std::env::current_exe().is_ok_and(|e| same_file(&e, &program())));
    *P
}

fn known() -> Option<Handover> {
    let k = Key::open(ROOT, false).ok()?;
    Some(Handover {
        hub: k.text("Hub")?,
        fingerprint: k.text("Fingerprint").unwrap_or_default(),
        computer: k.text("Computer")?,
        unlock_key: k.text("HubKey")?,
        name: k.text("Name").unwrap_or_default(),
        permissions: k.text("Permissions").and_then(|p| serde_json::from_str(&p).ok()).unwrap_or_default(),
        token: String::new(),
    })
}
/// The same with the token, for the service itself.
fn whole() -> Option<Handover> {
    let b = Key::open(SECRET, false).ok()?.bytes("Token")?;
    let token = String::from_utf8(store::seal(&b, SEAL, false).ok()?).ok()?;
    Some(Handover { token, ..known()? })
}
/// The accounts that were set up for signing in, with the program of the service as a sign of it. The ones that were only
/// set up for unlocking do not belong to them.
pub fn entries(computer: &str) -> Vec<Entry> {
    let p = program();
    store::all().into_iter().filter(|e| e.computer == computer && same_file(Path::new(&e.agent), &p)).collect()
}
/// Whether the service belongs to the hub that this agent is paired with.
fn mine() -> bool {
    let c = SHARED.config.load();
    !c.computer.is_empty() && known().is_some_and(|k| k.computer == c.computer)
}
/// The accounts that the hub can sign in, for the window.
pub fn ready() -> Vec<Entry> {
    if mine() { entries(&SHARED.config.load().computer) } else { vec![] }
}
/// How the service is connected.
pub fn news() -> String {
    Key::open(ROOT, false).ok().and_then(|k| k.text("News")).unwrap_or_default()
}

// ---- for the agent of an account ----

/// Another account of this computer is in front. Its agent has the connection now, because the hub knows one computer.
pub fn resting() -> bool {
    let front = || Key::open(ROOT, false).ok()?.text("Front")?.parse::<u32>().ok();
    mine() && front().is_some_and(|f| f != unlock::own_session())
}
/// Locks the desktop again after the work when the hub signed this account in. The service leaves a note about it.
pub fn follow() {
    std::thread::spawn(|| {
        let mut last = String::new();
        loop {
            let note = Key::open(ROOT, false).ok().and_then(|k| k.text("ByHub")).unwrap_or_default();
            if note != last {
                let fits = note
                    .split_once(' ')
                    .is_some_and(|(s, at)| s.parse() == Ok(unlock::own_session()) && at.parse::<u64>().is_ok_and(|at| unix().saturating_sub(at) < 600));
                if fits && !unlock::locked() {
                    unlock::signed_in_by_hub();
                }
                last = note;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    });
}
fn unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

// ---- sessions ----

#[derive(Debug, Clone, PartialEq)]
struct Session {
    id: u32,
    active: bool,
    unlocked: bool,
    sid: String,
}
/// Everybody who is signed in, also behind others.
fn sessions() -> Vec<Session> {
    let mut all = vec![];
    unsafe {
        let (mut p, mut n) = (std::ptr::null_mut::<WTS_SESSION_INFOW>(), 0);
        if WTSEnumerateSessionsW(None, 0, 1, &mut p, &mut n).is_err() {
            return all;
        }
        for s in std::slice::from_raw_parts(p, n as usize) {
            let mut token = HANDLE::default();
            // Fails where nobody is signed in.
            if s.SessionId == 0 || WTSQueryUserToken(s.SessionId, &mut token).is_err() {
                continue;
            }
            if let Some(sid) = unlock::sid_of(token) {
                all.push(Session { id: s.SessionId, active: s.State == WTSActive, unlocked: !unlock::locked_in(s.SessionId), sid });
            }
            let _ = CloseHandle(token);
        }
        WTSFreeMemory(p.cast());
    }
    all
}
/// Whose desktop the agent uses: the one on the computer's own screen, then one over Remote Desktop, then the last one.
fn front(all: &[Session], console: u32, last: Option<u32>) -> Option<u32> {
    let active = || all.iter().filter(|s| s.active);
    active().find(|s| s.id == console).or_else(|| active().next()).or_else(|| all.iter().find(|s| Some(s.id) == last)).or_else(|| all.first()).map(|s| s.id)
}
fn console() -> Option<u32> {
    Some(unsafe { WTSGetActiveConsoleSessionId() }).filter(|c| *c != u32::MAX)
}

/// Session and process id of every program with this name.
fn running(name: &str) -> Vec<(u32, u32)> {
    unsafe {
        let (mut p, mut n) = (std::ptr::null_mut::<WTS_PROCESS_INFOW>(), 0);
        if WTSEnumerateProcessesW(None, 0, 1, &mut p, &mut n).is_err() {
            return vec![];
        }
        let all = std::slice::from_raw_parts(p, n as usize)
            .iter()
            .filter(|x| !x.pProcessName.is_null() && x.pProcessName.to_string().is_ok_and(|s| s.eq_ignore_ascii_case(name)))
            .map(|x| (x.SessionId, x.ProcessId))
            .collect();
        WTSFreeMemory(p.cast());
        all
    }
}
/// Ends the agents that the service started, so that their program can be replaced or deleted.
fn end_agents() {
    let p = program();
    for (session, pid) in running("HKCUA.exe") {
        if session == 0 || pid == unsafe { GetCurrentProcessId() } {
            continue;
        }
        unsafe {
            let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE, false, pid) else { continue };
            let mut b = [0u16; 1024];
            let mut n = b.len() as u32;
            let path = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).map(|()| String::from_utf16_lossy(&b[..n as usize]));
            if path.is_ok_and(|x| same_file(Path::new(&x), &p)) {
                let _ = TerminateProcess(h, 0);
            }
            let _ = CloseHandle(h);
        }
    }
}
/// Starts the agent on the desktop of a signed-in account, as that account.
fn launch(session: u32) -> windows::core::Result<()> {
    let Some(h) = whole() else { return Ok(()) };
    unsafe {
        let mut token = HANDLE::default();
        WTSQueryUserToken(session, &mut token)?;
        let mut block = std::ptr::null_mut();
        let r = CreateEnvironmentBlock(&mut block, Some(token), false).and_then(|()| {
            // Texts one after another, each with a zero at its end, and one more zero at the end of all.
            let from = block.cast::<u16>();
            let mut n = 0;
            while *from.add(n) != 0 || *from.add(n + 1) != 0 {
                n += 1;
            }
            let mut env: Vec<u16> = std::slice::from_raw_parts(from, n + 1).to_vec();
            let _ = DestroyEnvironmentBlock(block);
            // Only programs of the same account can see it there, and the agent takes it out at once.
            env.extend(wide(&format!("{}={}", crate::config::HANDOVER, serde_json::to_string(&h).unwrap_or_default())));
            env.push(0);
            let exe = program();
            let mut line = wide(&format!("\"{}\" --tray", exe.display()));
            let mut desktop = wide(r"winsta0\default");
            let s = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, lpDesktop: PWSTR(desktop.as_mut_ptr()), ..Default::default() };
            let mut p = PROCESS_INFORMATION::default();
            let r = CreateProcessAsUserW(
                Some(token),
                PCWSTR(wide(&exe.to_string_lossy()).as_ptr()),
                Some(PWSTR(line.as_mut_ptr())),
                None,
                None,
                false,
                CREATE_UNICODE_ENVIRONMENT,
                Some(env.as_ptr().cast()),
                PCWSTR(wide(&unlock::folder().to_string_lossy()).as_ptr()),
                &s,
                &mut p,
            );
            store::wipe(&mut env);
            r.inspect(|()| {
                let _ = CloseHandle(p.hProcess);
                let _ = CloseHandle(p.hThread);
            })
        });
        let _ = CloseHandle(token);
        r
    }
}

// ---- the service itself ----

static STOPPING: AtomicBool = AtomicBool::new(false);
static STOP: tokio::sync::Notify = tokio::sync::Notify::const_new();
static HANDLE_OF_IT: AtomicIsize = AtomicIsize::new(0);
/// The sessions whose agent was started, or which had one. A person who ends it there does not get it back at once.
static STARTED: Mutex<BTreeSet<u32>> = Mutex::new(BTreeSet::new());
/// The session in front. 0 for none.
static FRONT: AtomicU32 = AtomicU32::new(0);

/// `--service`: what Windows starts. Does nothing when a person starts it.
pub fn main() -> i32 {
    let mut name = wide("HKCUA");
    let table = [SERVICE_TABLE_ENTRYW { lpServiceName: PWSTR(name.as_mut_ptr()), lpServiceProc: Some(run) }, SERVICE_TABLE_ENTRYW::default()];
    i32::from(unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) }.is_err())
}
fn say_state(state: SERVICE_STATUS_CURRENT_STATE) {
    let s = SERVICE_STATUS {
        dwServiceType: SERVICE_WIN32_OWN_PROCESS,
        dwCurrentState: state,
        dwControlsAccepted: if state == SERVICE_RUNNING { SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN } else { 0 },
        dwWaitHint: if state == SERVICE_RUNNING || state == SERVICE_STOPPED { 0 } else { 10_000 },
        ..Default::default()
    };
    let _ = unsafe { SetServiceStatus(SERVICE_STATUS_HANDLE(HANDLE_OF_IT.load(SeqCst) as *mut _), &s) };
}
unsafe extern "system" fn control(what: u32, _: u32, _: *mut core::ffi::c_void, _: *mut core::ffi::c_void) -> u32 {
    if what == SERVICE_CONTROL_STOP || what == SERVICE_CONTROL_SHUTDOWN {
        say_state(SERVICE_STOP_PENDING);
        STOPPING.store(true, SeqCst);
        STOP.notify_one();
    }
    0
}
unsafe extern "system" fn run(_: u32, _: *mut PWSTR) {
    let Ok(h) = (unsafe { RegisterServiceCtrlHandlerExW(NAME, Some(control), None) }) else { return };
    HANDLE_OF_IT.store(h.0 as isize, SeqCst);
    say_state(SERVICE_RUNNING);
    update::clean();
    // After an update of this program the add-on inside it is newer than the one that Windows has.
    if unlock::outdated() {
        let _ = unlock::install();
    }
    if let Some(k) = known() {
        let mut c = Config::default();
        (c.hub, c.name, c.unlock_key, c.computer) = (k.hub, k.name, k.unlock_key, k.computer);
        SHARED.config.store(Arc::new(c));
    }
    let guard = std::thread::spawn(guard);
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a runtime");
    rt.block_on(async {
        tokio::select! {
            () = keep() => {}
            () = STOP.notified() => {}
        }
    });
    let _ = guard.join();
    // Without the service every agent decides for itself again.
    put("Front", "");
    put("News", "");
    say_state(SERVICE_STOPPED);
}
fn put(name: &str, v: &str) {
    if let Ok(k) = Key::open(ROOT, true)
        && k.text(name).as_deref() != Some(v)
    {
        let _ = k.set(name, v);
    }
}

fn info() -> Info {
    let all = sessions();
    let front = FRONT.load(SeqCst);
    let accounts = entries(&SHARED.config.load().computer)
        .into_iter()
        .map(|e| Account {
            signed_in: all.iter().any(|s| s.sid == e.sid),
            front: all.iter().any(|s| s.sid == e.sid && s.id == front),
            id: e.sid,
            name: e.account,
            refused: e.refused,
        })
        .collect();
    Info { service: true, accounts, monitors: vec![], user: String::new(), features: vec!["lock".into()], permissions: Permissions::default(), ..sys::info() }
}

/// Looks every second who is signed in, says which desktop is in front, and starts the agent there.
fn guard() {
    let mut told = info();
    let mut since: Option<(u32, Instant)> = None;
    while !STOPPING.load(SeqCst) {
        let all = sessions();
        let last = Some(FRONT.load(SeqCst)).filter(|f| *f != 0);
        let now = front(&all, console().unwrap_or(0), last);
        FRONT.store(now.unwrap_or(0), SeqCst);
        put("Front", &now.map(|n| n.to_string()).unwrap_or_default());
        STARTED.lock().unwrap().retain(|id| all.iter().any(|s| s.id == *id));
        let computer = SHARED.config.load().computer.clone();
        let fresh = now
            .and_then(|n| all.iter().find(|s| s.id == n))
            .filter(|s| s.active && s.unlocked && !STARTED.lock().unwrap().contains(&s.id) && entries(&computer).iter().any(|e| e.sid == s.sid));
        match fresh {
            // The desktop is there once Explorer runs. The agent of this account may start by itself then, and comes first.
            Some(s) if running("explorer.exe").iter().any(|p| p.0 == s.id) => {
                let at = since.filter(|x| x.0 == s.id).unwrap_or((s.id, Instant::now()));
                since = Some(at);
                let there = running("HKCUA.exe").iter().any(|p| p.0 == s.id);
                if there || at.1.elapsed() > Duration::from_secs(3) {
                    if !there && let Err(e) = launch(s.id) {
                        SHARED.note("computer_agent_start_failed", e.message());
                    }
                    STARTED.lock().unwrap().insert(s.id);
                }
            }
            _ => since = None,
        }
        let i = info();
        if i != told {
            SHARED.tell(ToHub::Info { info: i.clone() });
            told = i;
        }
        for _ in 0..5 {
            if !STOPPING.load(SeqCst) {
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    }
}

async fn keep() {
    let mut wait = Duration::from_secs(1);
    loop {
        let Some(h) = whole() else {
            put("News", t("Not set up.", "غير مُعدّة."));
            tokio::time::sleep(Duration::from_secs(30)).await;
            continue;
        };
        let started = Instant::now();
        let trouble = match net::connect(&h.hub, &h.fingerprint, &format!("Bearer {}", h.token)).await {
            Ok(ws) => talk(ws, &h).await,
            Err(e) => e,
        };
        SHARED.online.store(false, SeqCst);
        *SHARED.out.lock().unwrap() = None;
        put("News", &trouble.to_string());
        if started.elapsed() > Duration::from_secs(30) {
            wait = Duration::from_secs(1);
        }
        if matches!(trouble, Trouble::Refused(_) | Trouble::Changed(_) | Trouble::Certificate(_)) {
            wait = Duration::from_secs(30);
        }
        tokio::time::sleep(wait).await;
        wait = (wait * 2).min(Duration::from_secs(30));
    }
}

/// Talks to the hub until the connection ends, and says why it did.
async fn talk(ws: net::Socket, h: &Handover) -> Trouble {
    use tokio_tungstenite::tungstenite::Message;
    let (mut sink, mut stream) = ws.split();
    let (tx, mut out) = tokio::sync::mpsc::unbounded_channel::<ToHub>();
    let _ = tx.send(ToHub::Hello { info: info() });
    let writer = tokio::spawn(async move {
        while let Some(m) = out.recv().await {
            let b = Message::Binary(encode(&m).into());
            if !matches!(tokio::time::timeout(Duration::from_secs(30), sink.send(b)).await, Ok(Ok(()))) {
                break;
            }
        }
    });
    let mut new = update::Incoming::default();
    let why = loop {
        let b = match tokio::time::timeout(Duration::from_secs(35), stream.next()).await {
            Err(_) => break net::network(t("It stopped answering.", "توقف عن الإجابة.")),
            Ok(Some(Ok(Message::Binary(b)))) => b,
            Ok(Some(Ok(Message::Close(c)))) => break net::network(c.map(|c| c.reason.to_string()).unwrap_or_default()),
            Ok(Some(Ok(_))) => continue,
            Ok(Some(Err(e))) => break net::network(e),
            Ok(None) => break net::network(""),
        };
        let Ok(m) = decode::<ToAgent>(&b) else { continue };
        match m {
            ToAgent::Welcome { unlock_key, sign_in, .. } => {
                if !sign_in || unlock_key.as_deref() != Some(&h.unlock_key) {
                    break Trouble::Refused(
                        t("This hub does not know this service. Add the account again.", "هذا الخادم لا يعرف هذه الخدمة. أضف الحساب من جديد.").into(),
                    );
                }
                *SHARED.out.lock().unwrap() = Some(tx.clone());
                SHARED.online.store(true, SeqCst);
                put("News", t("Connected", "متصلة"));
                let _ = tx.send(ToHub::Info { info: info() });
            }
            ToAgent::SignIn { id, account } => unlock::answer(id.clone(), move || ask(&account).map(|nonce| ToHub::Challenge { id, nonce })),
            ToAgent::UnlockProof { id, signature } => unlock::answer(id.clone(), move || prove(&signature).map(|()| ToHub::Did { id })),
            ToAgent::Lock { id } => unlock::answer(id.clone(), move || {
                let all = sessions();
                for s in all.iter().filter(|s| s.active) {
                    unsafe { WTSDisconnectSession(None, s.id, true)? };
                }
                Ok(ToHub::Did { id })
            }),
            ToAgent::Ping { t } => drop(tx.send(ToHub::Pong { t })),
            ToAgent::Update { version, signature, total, offset, data } => match new.add(&version, &signature, total, offset, &data) {
                Ok(false) => {}
                Ok(true) => {
                    SHARED.note("computer_agent_updated", format!("{} to {version} (service)", sys::VERSION));
                    tokio::time::sleep(Duration::from_millis(300)).await;
                    end_agents();
                    // It ends without a goodbye, so Windows starts it again, and that is the new one.
                    std::process::exit(1);
                }
                Err(e) => {
                    new = update::Incoming::default();
                    SHARED.note("computer_agent_update_failed", e);
                }
            },
            ToAgent::Revoked => {
                // Nobody may ask for these passwords any more.
                for e in store::all().iter().filter(|e| e.computer == h.computer) {
                    let _ = store::remove(&e.sid);
                }
                let _ = store::delete(SECRET);
                break Trouble::Refused(t("The hub took this computer's access away.", "سحب الخادم صلاحية هذا الكمبيوتر.").into());
            }
            _ => {}
        }
    };
    writer.abort();
    why
}

// ---- signing in ----

/// The pipe to the sign-in screen and the account, between the two messages of the hub.
static OPEN: Mutex<Option<(File, String, Instant)>> = Mutex::new(None);
/// The account whose signature went to a sign-in screen that did not answer. It may still be signed in by that.
static UNSURE: Mutex<Option<(String, Instant)>> = Mutex::new(None);

/// The hub signed this account in. The agent there locks it again after the work. When none comes, this does.
fn claim(session: u32) {
    put("ByHub", &format!("{session} {}", unix()));
    STARTED.lock().unwrap().remove(&session);
    std::thread::spawn(move || watch(session));
}

/// First message: makes sure that the computer's own screen shows the sign-in, and fetches the number that the hub has to sign.
fn ask(account: &str) -> Res<Vec<u8>> {
    let Some(e) = entries(&SHARED.config.load().computer).into_iter().find(|e| e.sid == account) else {
        return fail("unlock_not_set_up", "This account is not set up for signing in on this computer.");
    };
    if e.refused {
        return fail("unlock_refused", unlock::REFUSED_TEXT);
    }
    let all = sessions();
    if let Some(s) = all.iter().find(|s| s.active && s.unlocked) {
        if UNSURE.lock().unwrap().take().is_some_and(|(sid, at)| sid == s.sid && at.elapsed() < Duration::from_secs(120)) {
            claim(s.id);
        }
        return if s.sid == e.sid {
            fail("not_locked", "This account is signed in, and its desktop is not locked.")
        } else {
            fail("in_use", "Another account is signed in, and its desktop is not locked. Lock it first.")
        };
    }
    // A locked desktop goes behind, as with Switch user. Its programs run on.
    for s in all.iter().filter(|s| s.active) {
        unsafe { WTSDisconnectSession(None, s.id, true)? };
    }
    let started = Instant::now();
    let mut renewed = false;
    loop {
        let free = console().filter(|c| !sessions().iter().any(|s| s.id == *c));
        if let Some(c) = free {
            // Whoever is at the other end may see who this is, and nothing more.
            let f = File::options().read(true).write(true).security_qos_flags(SECURITY_IDENTIFICATION.0).open(pipe(c));
            if let Ok(mut f) = f {
                let hello = [&[HELLO_FOR, e.sid.len() as u8][..], e.sid.as_bytes()].concat();
                let mut nonce = vec![0; NONCE];
                if f.write_all(&hello).and_then(|()| f.read_exact(&mut nonce)).is_ok() {
                    *OPEN.lock().unwrap() = Some((f, e.sid, Instant::now()));
                    return Ok(nonce);
                }
            }
            // A sign-in screen from before the setup does not know the add-on. Windows starts a new one.
            if !renewed && started.elapsed() > Duration::from_secs(12) {
                renewed = true;
                let _ = unsafe { WTSLogoffSession(None, c, false) };
            }
        }
        if started.elapsed() > Duration::from_secs(40) {
            return unlock::silent();
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Second message: gives the hub's signature to the sign-in screen, and waits until the desktop is there.
fn prove(signature: &[u8]) -> Res {
    let Some((mut f, sid, _)) = OPEN.lock().unwrap().take().filter(|o| o.2.elapsed() < Duration::from_secs(20)) else {
        return fail("unlock_failed", "The request to sign in is too old. Ask again.");
    };
    f.write_all(signature).or_else(|_| unlock::silent())?;
    let (tx, said) = mpsc::channel();
    std::thread::spawn(move || {
        let mut b = [0; 5];
        let _ = tx.send(f.read_exact(&mut b).map(|()| b));
    });
    let started = Instant::now();
    let mut limit = Duration::from_secs(45);
    let mut gone: Option<Instant> = None;
    while started.elapsed() < limit {
        if let Some(s) = sessions().into_iter().find(|s| s.sid == sid && s.active && s.unlocked) {
            claim(s.id);
            return Ok(());
        }
        match said.recv_timeout(Duration::from_millis(200)) {
            // Windows said yes. The first time it still prepares the desktop.
            Ok(Ok([ACCEPTED, ..])) => limit = Duration::from_secs(170),
            Ok(Ok([BAD_SIGNATURE, ..])) => return fail("unlock_failed", "The computer does not accept this hub's signature. Add the account again there."),
            Ok(Ok([REFUSED, status @ ..])) => {
                return if store::read(&sid).is_none_or(|e| e.refused) {
                    fail("unlock_refused", unlock::REFUSED_TEXT)
                } else {
                    fail("unlock_failed", format!("Windows did not sign the account in (status {:#010x}).", u32::from_le_bytes(status)))
                };
            }
            // Happens while the sign-in screen is being built. The hub then asks again.
            Ok(Ok([_, why, ..])) => return fail("sign_in_not_yet", format!("The sign-in screen did not use the request (reason {why}).")),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            // The sign-in screen ends once it has done its work. But Windows also replaces one, after a restart for example,
            // and then the request is lost with it.
            Ok(Err(_)) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                let since = *gone.get_or_insert_with(Instant::now);
                if limit < Duration::from_secs(60) && since.elapsed() > Duration::from_secs(8) && !sessions().iter().any(|s| s.sid == sid && s.active) {
                    *UNSURE.lock().unwrap() = Some((sid, Instant::now()));
                    return fail("sign_in_not_yet", "The sign-in screen ended before it used the request.");
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
    unlock::silent()
}
/// Nobody would lock a desktop on which no agent runs.
fn watch(session: u32) {
    std::thread::sleep(Duration::from_secs(120));
    let open = sessions().iter().any(|s| s.id == session && s.active && s.unlocked);
    if open && !running("HKCUA.exe").iter().any(|p| p.0 == session) {
        let _ = unsafe { WTSDisconnectSession(None, session, false) };
        SHARED.note("computer_locked_again", "No agent started there");
    }
}

// ---- setting it up ----
//
// As for unlocking: `--sign-in-add`, `--sign-in-remove` and `--sign-in-off` are for the person who runs the agent, and start
// the same program again with administrator rights.

/// Runs one of the commands. Returns the exit code, or None when the arguments hold none of them.
pub fn command(args: &[String]) -> Option<i32> {
    let has = |a: &str| args.iter().any(|x| x == a);
    let value = |n: &str| unlock::value(args, n);
    let quiet = has("--quiet");
    if has("--service") {
        return Some(main());
    }
    if has("--sign-in-add") || has("--sign-in-off") || has("--remove-all") {
        SHARED.config.store(Arc::new(Config::load()));
        let code = if has("--sign-in-add") {
            add(value("--account").as_deref(), value("--password-file").as_deref(), quiet)
        } else if has("--sign-in-off") {
            remove(None)
        } else {
            remove_all()
        };
        crate::ui::reload();
        return Some(code);
    }
    let ok = |r: Result<(), String>| {
        i32::from(r.is_err_and(|e| {
            if !quiet {
                unlock::message(&e);
            }
            true
        }))
    };
    if has("--sign-in-setup") {
        return Some(ok(setup(args)));
    }
    has("--sign-in-clear").then(|| {
        ok(match value("--sid") {
            // For the removal of the agent: also the person's own password for unlocking.
            Some(sid) if has("--too") => unlock::remove(&sid).and_then(|()| clear(None)),
            sid => clear(sid.as_deref()),
        })
    })
}

/// Asks for an account and its password, and stores them. 0 when it worked, 2 when the person did not want to.
pub fn add(account: Option<&str>, password_file: Option<&str>, quiet: bool) -> i32 {
    let c = SHARED.config.load();
    let (Some(token), true) = (c.token(), unlock::supported() && !c.unlock_key.is_empty() && !c.computer.is_empty()) else { return 3 };
    let h = Handover {
        hub: c.hub.clone(),
        fingerprint: c.fingerprint.clone(),
        computer: c.computer.clone(),
        unlock_key: c.unlock_key.clone(),
        name: c.name.clone(),
        permissions: Permissions { unlock: true, ..c.permissions },
        token,
    };
    // The token must not be in a command line, which every program can see. This folder belongs to the person.
    let file = crate::config::DIR.join(format!("handover-{}", unix()));
    let text = serde_json::to_vec(&h).ok().and_then(|b| store::seal(&b, SEAL, true).ok()).map(|b| hex(&b)).unwrap_or_default();
    if std::fs::write(&file, text).is_err() {
        return 1;
    }
    let path = file.to_string_lossy().into_owned();
    let mut a = vec!["--sign-in-setup", "--handover", &path];
    for (n, v) in [("--account", account), ("--password-file", password_file)] {
        a.extend(v.into_iter().flat_map(|v| [n, v]));
    }
    if quiet {
        a.push("--quiet");
    }
    let code = unlock::elevate(&a);
    let _ = std::fs::remove_file(file);
    code
}
/// Deletes the password of one account, or of all, and then the service.
pub fn remove(sid: Option<&str>) -> i32 {
    if ready().is_empty() && !mine() {
        return 0;
    }
    let mut a = vec!["--sign-in-clear"];
    a.extend(sid.into_iter().flat_map(|s| ["--sid", s]));
    unlock::elevate(&a)
}
/// The agent is removed from this computer.
fn remove_all() -> i32 {
    if !mine() {
        return unlock::turn_off();
    }
    match unlock::my_sid() {
        Some(sid) => unlock::elevate(&["--sign-in-clear", "--sid", &sid, "--too"]),
        None => 1,
    }
}

/// With administrator rights: asks for the account, checks it, stores it, and puts the service in place.
fn setup(args: &[String]) -> Result<(), String> {
    let file = unlock::value(args, "--handover").ok_or("--handover is missing")?;
    let text = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
    let bad = "These values do not fit.";
    let b = unhex(text.trim()).and_then(|b| store::seal(&b, SEAL, false).ok()).ok_or(bad)?;
    let h: Handover = serde_json::from_slice(&b).map_err(|_| bad)?;
    let hex = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_hexdigit());
    if h.unlock_key.len() != 64 || !hex(&h.unlock_key) || !hex(&h.computer) || !h.token.contains('.') || !unlock::supported() {
        return Err(bad.into());
    }
    let ((sid, account), mut password) = match (unlock::value(args, "--account"), unlock::value(args, "--password-file")) {
        (Some(name), Some(f)) => {
            let s = std::fs::read_to_string(f).map_err(|e| e.to_string())?;
            let p: Vec<u16> = s.trim_end_matches(['\r', '\n']).encode_utf16().collect();
            (find(&name, &p)?, p)
        }
        _ => {
            let said = format!(
                "{}\n{}",
                t(
                    "Enter the name and the password of the Windows account that this hub may sign in (not the PIN). For a Microsoft account they are its email address and password. The password is stored encrypted on this computer only. The hub:",
                    "أدخل اسم حساب ويندوز الذي يُسمح لهذا الخادم بتسجيل دخوله وكلمة مروره (وليس رقم PIN). لحساب مايكروسوفت هما بريده الإلكتروني وكلمة مروره. تُحفظ كلمة المرور مشفّرة على هذا الكمبيوتر فقط. الخادم:"
                ),
                h.hub
            );
            match unlock::prompt(&said, None, find) {
                Some(x) => x,
                None => std::process::exit(2),
            }
        }
    };
    let r = put_in_place(&h).and_then(|()| {
        let agent = program().to_string_lossy().into_owned();
        let e = Entry { sid, computer: h.computer.clone(), key: h.unlock_key.to_lowercase(), account, agent, refused: false };
        store::write(&e, &password).map_err(|e| e.message())
    });
    store::wipe(&mut password);
    r.and_then(|()| start()).inspect(|()| unlock::refresh()).inspect_err(|_| unlock::tidy())
}
/// The account with this name and password: its id, and `COMPUTER\person`.
fn find(name: &str, password: &[u16]) -> Result<(String, String), String> {
    let name = name.trim();
    if name.is_empty() || password.is_empty() {
        return Err(t("An account without a password cannot be signed in this way.", "لا يمكن تسجيل دخول حساب بلا كلمة مرور بهذه الطريقة.").into());
    }
    let tries = match name.split_once('\\') {
        Some((d, n)) => vec![(Some(d), n)],
        None if name.contains('@') => vec![(Some("MicrosoftAccount"), name), (None, name)],
        None => vec![(Some("."), name)],
    };
    let mut p: Vec<u16> = password.iter().copied().chain([0]).collect();
    let mut why = String::new();
    let mut found = None;
    for (d, n) in tries {
        let (d, n) = (d.map(wide), wide(n));
        let domain = d.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr()));
        let mut token = HANDLE::default();
        match unsafe { LogonUserW(PCWSTR(n.as_ptr()), domain, PCWSTR(p.as_ptr()), LOGON32_LOGON_INTERACTIVE, LOGON32_PROVIDER_DEFAULT, &mut token) } {
            Ok(()) => {
                let sid = unlock::sid_of(token);
                let _ = unsafe { CloseHandle(token) };
                found = sid.and_then(|s| unlock::account(&s).map(|(d, n)| (s, format!("{d}\\{n}"))));
                break;
            }
            Err(e) => why = unlock::trouble(&e),
        }
    }
    store::wipe(&mut p);
    found.ok_or(why)
}

/// Access to Windows' list of services, closed when it is dropped.
struct Sc(SC_HANDLE);
impl Drop for Sc {
    fn drop(&mut self) {
        let _ = unsafe { CloseServiceHandle(self.0) };
    }
}
fn manager() -> windows::core::Result<Sc> {
    unsafe { OpenSCManagerW(None, None, SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE) }.map(Sc)
}
/// Stops the service and waits until its program has ended.
fn stop() -> windows::core::Result<()> {
    unsafe {
        let m = manager()?;
        let s = match OpenServiceW(m.0, NAME, SERVICE_STOP | SERVICE_QUERY_STATUS) {
            Ok(s) => Sc(s),
            Err(e) if e.code() == ERROR_SERVICE_DOES_NOT_EXIST.to_hresult() => return Ok(()),
            Err(e) => return Err(e),
        };
        let mut st = SERVICE_STATUS::default();
        let _ = ControlService(s.0, SERVICE_CONTROL_STOP, &mut st);
        for _ in 0..150 {
            QueryServiceStatus(s.0, &mut st)?;
            if st.dwCurrentState == SERVICE_STOPPED && !running("HKCUA.exe").iter().any(|p| p.0 == 0) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Ok(())
    }
}
/// The program, the add-on for the sign-in screen, and what the service has to know.
fn put_in_place(h: &Handover) -> Result<(), String> {
    let windows = |e: windows::core::Error| e.message();
    unlock::install()?;
    stop().map_err(windows)?;
    let (own, to) = (std::env::current_exe().map_err(|e| e.to_string())?, program());
    if !same_file(&own, &to) {
        let new = std::fs::read(&own).map_err(|e| e.to_string())?;
        if std::fs::read(&to).map_or(true, |old| old != new) {
            end_agents();
            // One that just ended may still hold its file for a moment.
            let mut tries = 0;
            while let Err(e) = std::fs::write(&to, &new) {
                tries += 1;
                if tries > 50 {
                    return Err(e.to_string());
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
    let token = store::seal(h.token.as_bytes(), SEAL, true).map_err(windows)?;
    (|| {
        let k = Key::create(ROOT, None)?;
        k.set("Hub", &h.hub)?;
        k.set("Fingerprint", &h.fingerprint)?;
        k.set("Computer", &h.computer)?;
        k.set("HubKey", &h.unlock_key)?;
        k.set("Name", &h.name)?;
        k.set("Permissions", &serde_json::to_string(&h.permissions).unwrap_or_default())?;
        store::delete(SECRET)?;
        // Windows itself and administrators, nobody else.
        Key::create(SECRET, Some("D:P(A;;KA;;;SY)(A;;KA;;;BA)"))?.put("Token", REG_BINARY, &token)
    })()
    .map_err(windows)
}
fn start() -> Result<(), String> {
    let line = wide(&format!("\"{}\" --service", program().display()));
    let r = || unsafe {
        let m = manager()?;
        let rights = SERVICE_CHANGE_CONFIG | SERVICE_START | SERVICE_QUERY_STATUS;
        let made = CreateServiceW(
            m.0,
            NAME,
            w!("HK Computer Use Agent: sign-in"),
            rights,
            SERVICE_WIN32_OWN_PROCESS,
            SERVICE_AUTO_START,
            SERVICE_ERROR_NORMAL,
            PCWSTR(line.as_ptr()),
            None,
            None,
            None,
            None,
            None,
        );
        let s = Sc(match made {
            Err(e) if e.code() == ERROR_SERVICE_EXISTS.to_hresult() => OpenServiceW(m.0, NAME, rights)?,
            r => r?,
        });
        let mut about = wide("Lets your HKMCP Hub sign in the Windows accounts that were added in the agent. Remove them there to remove this service.");
        let d = SERVICE_DESCRIPTIONW { lpDescription: PWSTR(about.as_mut_ptr()) };
        let _ = ChangeServiceConfig2W(s.0, SERVICE_CONFIG_DESCRIPTION, Some((&raw const d).cast()));
        // Also how it changes to a new version of itself.
        let mut again = [SC_ACTION { Type: SC_ACTION_RESTART, Delay: 3000 }; 3];
        let f = SERVICE_FAILURE_ACTIONSW { dwResetPeriod: 3600, cActions: 3, lpsaActions: again.as_mut_ptr(), ..Default::default() };
        ChangeServiceConfig2W(s.0, SERVICE_CONFIG_FAILURE_ACTIONS, Some((&raw const f).cast()))?;
        StartServiceW(s.0, None)
    };
    r().map_err(|e: windows::core::Error| e.message())
}
/// With administrator rights: deletes one account, or all of them. The service goes with the last one.
fn clear(sid: Option<&str>) -> Result<(), String> {
    let p = program();
    for e in store::all() {
        if same_file(Path::new(&e.agent), &p) && sid.is_none_or(|s| s == e.sid) {
            store::remove(&e.sid).map_err(|e| e.message())?;
        }
    }
    unlock::tidy();
    Ok(())
}
/// Takes the service out of Windows when no account needs it. Called after accounts were removed.
pub fn tidy() {
    let p = program();
    if Key::open(ROOT, false).is_err() || store::all().iter().any(|e| same_file(Path::new(&e.agent), &p)) {
        return;
    }
    let _ = stop();
    if let Ok(m) = manager()
        && let Ok(s) = unsafe { OpenServiceW(m.0, NAME, DELETE.0) }.map(Sc)
    {
        let _ = unsafe { DeleteService(s.0) };
    }
    let _ = store::delete(ROOT);
    end_agents();
    for f in [p.clone(), p.with_extension("old"), p.with_extension("new")] {
        let mut tries = 0;
        while f.exists() && std::fs::remove_file(&f).is_err() {
            tries += 1;
            if tries > 20 {
                // This very program, when the agent of the service was asked to do it.
                let f = wide(&f.to_string_lossy());
                let _ = unsafe { MoveFileExW(PCWSTR(f.as_ptr()), None, MOVEFILE_DELAY_UNTIL_REBOOT) };
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whose_desktop_is_in_front() {
        let s = |id, active| Session { id, active, unlocked: true, sid: String::new() };
        assert_eq!(front(&[], 1, None), None);
        // At the sign-in screen after Switch user: the last one stays, until somebody else is there.
        assert_eq!(front(&[s(1, false), s(2, false)], 3, Some(2)), Some(2));
        assert_eq!(front(&[s(1, false), s(3, true)], 3, Some(1)), Some(3));
        assert_eq!(front(&[s(1, true), s(3, true)], 3, Some(1)), Some(3));
        assert_eq!(front(&[s(1, false), s(4, true)], 3, None), Some(4));
    }

    #[test]
    fn a_wrong_account_is_not_found() {
        let p: Vec<u16> = "surely wrong".encode_utf16().collect();
        assert!(find("nobody-with-this-name", &p).is_err() && find("x", &[]).is_err());
        assert!(!mine() && !resting());
    }
}
