//! Unlocking this computer when the hub asks for it, and locking it again after the work.
//!
//! The agent has no password and cannot unlock anything itself. It carries messages between the hub and the add-on for the
//! sign-in screen (`agent/unlock`), which an administrator of this computer puts in place once. See `protocol/src/unlock.rs`.
use crate::{
    config::Config,
    shared::{Res, SHARED, fail, now_us},
    store::{self, Entry, wide},
    ui::t,
};
use hkcua_protocol::{
    ToHub, Unlock,
    unlock::{ACCEPTED, BAD_SIGNATURE, HELLO, NONCE, REFUSED, pipe},
};
use std::{
    fs::File,
    io::{Read, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
        mpsc,
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, ERROR_LOGON_FAILURE, HANDLE, HLOCAL, HWND, LocalFree},
        Graphics::Gdi::HBITMAP,
        Security::{
            Authorization::{ConvertSidToStringSidW, ConvertStringSidToSidW},
            Credentials::*,
            GetTokenInformation, LOGON32_LOGON_INTERACTIVE, LOGON32_PROVIDER_DEFAULT, LogonUserW, LookupAccountSidW, PSID, SID_NAME_USE, TOKEN_QUERY,
            TOKEN_USER, TokenUser,
        },
        Storage::FileSystem::{MOVEFILE_DELAY_UNTIL_REBOOT, MoveFileExW, SECURITY_IDENTIFICATION},
        System::{
            Com::CoTaskMemFree,
            Power::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState},
            RemoteDesktop::{
                ProcessIdToSessionId, WTS_CONNECTSTATE_CLASS, WTS_CURRENT_SESSION, WTS_INFO_CLASS, WTSActive, WTSConnectState, WTSFreeMemory,
                WTSGetActiveConsoleSessionId, WTSINFOEXW, WTSLogoffSession, WTSQuerySessionInformationW, WTSSessionInfoEx, WTSUserName,
            },
            Shutdown::LockWorkStation,
            Threading::{GetCurrentProcess, GetCurrentProcessId, GetExitCodeProcess, INFINITE, OpenProcessToken, WaitForSingleObject},
        },
        UI::{
            Shell::{SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW},
            WindowsAndMessaging::{GetForegroundWindow, MB_ICONERROR, MB_OK, MessageBoxW, SW_SHOWNORMAL},
        },
    },
    core::{PCWSTR, PWSTR, w},
};

/// The add-on, or nothing in a build without it.
static DLL: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/unlock.dll"));
const PROVIDERS: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Authentication\Credential Providers";
const CLASSES: &str = r"SOFTWARE\Classes\CLSID";

pub fn supported() -> bool {
    // The sign-in screen of an ARM computer cannot load it.
    !DLL.is_empty() && !crate::sys::arm()
}

/// Whether the hub can unlock this computer for the person who runs the agent.
pub fn state() -> Unlock {
    if !supported() {
        return Unlock::Unsupported;
    }
    let c = SHARED.config.load();
    match my_sid().and_then(|s| store::read(&s)) {
        Some(e) if e.refused => Unlock::Refused,
        // Set up for the hub that this computer belongs to now.
        Some(e) if e.key == c.unlock_key && e.computer == c.computer => Unlock::Ready,
        _ => Unlock::Off,
    }
}

pub fn my_sid() -> Option<String> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
        let r = sid_of(token);
        let _ = CloseHandle(token);
        r
    }
}
pub fn sid_of(token: HANDLE) -> Option<String> {
    unsafe {
        let mut b = [0u64; 32];
        let mut n = 0;
        GetTokenInformation(token, TokenUser, Some(b.as_mut_ptr().cast()), size_of_val(&b) as u32, &mut n).ok()?;
        let mut s = PWSTR::null();
        ConvertSidToStringSidW((*b.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut s).ok()?;
        let r = s.to_string().ok();
        LocalFree(Some(HLOCAL(s.0.cast())));
        r
    }
}

/// Whether the desktop is locked. A prompt for administrator rights is something else.
pub fn locked() -> bool {
    locked_in(WTS_CURRENT_SESSION)
}
/// The same for another session.
pub fn locked_in(session: u32) -> bool {
    unsafe {
        let mut p = PWSTR::null();
        let mut n = 0;
        if WTSQuerySessionInformationW(None, session, WTSSessionInfoEx, &mut p, &mut n).is_err() {
            return false;
        }
        let i = &*p.0.cast::<WTSINFOEXW>();
        // 0 is locked and 1 is not.
        let r = n as usize >= size_of::<WTSINFOEXW>() && i.Level == 1 && i.Data.WTSInfoExLevel1.SessionFlags == 0;
        WTSFreeMemory(p.0.cast());
        r
    }
}

/// Asks Windows something about a session, and reads the answer.
fn session<T>(id: u32, what: WTS_INFO_CLASS, f: impl FnOnce(PWSTR) -> T) -> Option<T> {
    unsafe {
        let mut p = PWSTR::null();
        let mut n = 0;
        WTSQuerySessionInformationW(None, id, what, &mut p, &mut n).ok()?;
        let r = f(p);
        WTSFreeMemory(p.0.cast());
        Some(r)
    }
}
/// Whether this desktop has no screen, because Remote Desktop was closed or somebody else signed in.
fn away() -> bool {
    session(WTS_CURRENT_SESSION, WTSConnectState, |p| unsafe { *p.0.cast::<WTS_CONNECTSTATE_CLASS>() }).is_some_and(|s| s != WTSActive)
}
pub fn own_session() -> u32 {
    let mut own = 0;
    let _ = unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut own) };
    own
}
/// Where the sign-in screen is that can bring this desktop back. A desktop without a screen has none of its own, but
/// signing in on the computer's own screen continues it there.
fn place() -> Res<u32> {
    let own = own_session();
    let console = unsafe { WTSGetActiveConsoleSessionId() };
    Ok(if away() && console != u32::MAX { console } else { own })
}
/// The sign-in screen that is open on the computer's own screen does not know a new add-on. When nobody is signed in
/// there, Windows starts a new one.
pub fn refresh() {
    unsafe {
        let console = WTSGetActiveConsoleSessionId();
        let mut own = 0;
        let known = ProcessIdToSessionId(GetCurrentProcessId(), &mut own).is_ok();
        let nobody = session(console, WTSUserName, |p| p.is_null() || *p.0 == 0) == Some(true);
        if known && console != u32::MAX && console != own && nobody {
            let _ = WTSLogoffSession(None, console, false);
        }
    }
}

// ---- requests of the hub ----

/// The pipe to the sign-in screen, between the two messages of the hub.
static OPEN: Mutex<Option<(File, Instant)>> = Mutex::new(None);

/// Each answers in a thread of its own, because the sign-in screen takes its time.
pub fn answer(id: String, f: impl FnOnce() -> Res<ToHub> + Send + 'static) {
    std::thread::spawn(move || {
        let m = f().unwrap_or_else(|e| ToHub::Failed { id, code: e.code.into(), message: e.message });
        SHARED.tell(m);
    });
}

/// First message: fetches the number that the hub has to sign.
pub fn ask(id: String) {
    answer(id.clone(), move || {
        if !SHARED.permissions().unlock {
            return fail("not_allowed", "Unlocking is not allowed on this computer.");
        }
        if SHARED.stopped.load(SeqCst) {
            return fail("stopped", "A person stopped this computer.");
        }
        match state() {
            Unlock::Ready => {}
            Unlock::Refused => return fail("unlock_refused", REFUSED_TEXT),
            _ => return fail("unlock_not_set_up", "Unlocking is not set up on this computer. A person has to do it there, in the window of the agent."),
        }
        if !locked() && !away() {
            return if crate::sys::elsewhere() {
                fail("locked", "The computer is not locked, but shows a prompt of Windows that only a person at the computer can answer.")
            } else {
                fail("not_locked", "The computer is not locked.")
            };
        }
        let mut f = open()?;
        let mut nonce = vec![0; NONCE];
        f.write_all(&[HELLO]).and_then(|()| f.read_exact(&mut nonce)).or_else(|_| silent())?;
        *OPEN.lock().unwrap() = Some((f, Instant::now()));
        Ok(ToHub::Challenge { id, nonce })
    });
}
pub const REFUSED_TEXT: &str = "Windows did not accept the stored password, so it was deleted and is not tried again. It probably changed. A person has to enter the new one at the computer, in the window of the agent.";
pub fn silent<T>() -> Res<T> {
    fail(
        "unlock_failed",
        if outdated() {
            "The add-on for the sign-in screen is from an older version of the agent. A person has to turn remote unlock on again at the computer, in the window of the agent."
        } else {
            "The sign-in screen of the computer does not answer. It may show another person's sign-in, or ask for Ctrl+Alt+Del."
        },
    )
}
/// The sign-in screen may still be starting.
fn open() -> Res<File> {
    let until = Instant::now() + Duration::from_secs(10);
    let mut knock = Instant::now() + Duration::from_secs(1);
    loop {
        // Whoever is at the other end may see who this is, and nothing more.
        match File::options().read(true).write(true).security_qos_flags(SECURITY_IDENTIFICATION.0).open(pipe(place()?)) {
            Ok(f) => return Ok(f),
            Err(_) if Instant::now() < until => {
                // Windows asks for the ways to sign in only once its picture is gone.
                if knock < Instant::now() {
                    crate::input::past_the_picture();
                    knock += Duration::from_secs(2);
                }
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(_) => return silent(),
        }
    }
}

/// Second message: gives the hub's signature to the sign-in screen, and waits until the desktop is there.
pub fn prove(id: String, signature: Vec<u8>) {
    answer(id.clone(), move || {
        let Some((mut f, _)) = OPEN.lock().unwrap().take().filter(|o| o.1.elapsed() < Duration::from_secs(20)) else {
            return fail("unlock_failed", "The request to unlock is too old. Ask again.");
        };
        let before = now_us();
        BY_HUB.store(true, SeqCst);
        let r = (|| {
            f.write_all(&signature).or_else(|_| silent())?;
            let (tx, said) = mpsc::channel();
            std::thread::spawn(move || {
                let mut b = [0; 5];
                let _ = tx.send(f.read_exact(&mut b).map(|()| b));
            });
            let until = Instant::now() + Duration::from_secs(25);
            let mut knock = Instant::now() + Duration::from_secs(2);
            while Instant::now() < until {
                if knock < Instant::now() {
                    crate::input::past_the_picture();
                    knock += Duration::from_secs(2);
                }
                if !crate::sys::locked() {
                    return Ok(());
                }
                match said.recv_timeout(Duration::from_millis(100)) {
                    Ok(Ok([ACCEPTED, ..])) => {}
                    Ok(Ok([BAD_SIGNATURE, ..])) => {
                        return fail("unlock_failed", "The computer does not accept this hub's signature. Set up unlocking again there.");
                    }
                    Ok(Ok([REFUSED, status @ ..])) => {
                        return if state() == Unlock::Refused {
                            SHARED.tell(ToHub::Info { info: crate::sys::info() });
                            fail("unlock_refused", REFUSED_TEXT)
                        } else {
                            fail("unlock_failed", format!("Windows did not sign the person in (status {:#010x}).", u32::from_le_bytes(status)))
                        };
                    }
                    Ok(Ok(_)) => return fail("unlock_failed", "The sign-in screen did not use the request. Try again."),
                    // The sign-in screen ends once it has done its work.
                    Ok(Err(_)) | Err(_) => std::thread::sleep(Duration::from_millis(50)),
                }
            }
            silent()
        })();
        if r.is_err() {
            BY_HUB.store(false, SeqCst);
        }
        r?;
        watch(before);
        SHARED.moved();
        Ok(ToHub::Did { id })
    });
}

pub fn lock(id: String) {
    answer(id.clone(), move || {
        lock_now();
        for _ in 0..50 {
            if locked() {
                SHARED.moved();
                return Ok(ToHub::Did { id });
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        fail("failed", "Windows did not lock the desktop.")
    });
}

// ---- locking again ----

/// The hub unlocked the computer, and it has not been locked since.
static BY_HUB: AtomicBool = AtomicBool::new(false);
/// When an app or a person in the dashboard last did something.
static USED: AtomicU64 = AtomicU64::new(0);

/// Work, or a look at the screen: the computer stays unlocked for a while longer.
pub fn touch() {
    USED.store(now_us(), SeqCst);
}
fn lock_now() {
    let _ = unsafe { LockWorkStation() };
}
/// The service signed this account in because the hub asked for it, so it is locked again like an unlocked one.
pub fn signed_in_by_hub() {
    if !BY_HUB.swap(true, SeqCst) {
        watch(now_us());
    }
}
/// The agent ends. Nobody would lock the computer later.
pub fn leave() {
    if BY_HUB.swap(false, SeqCst) && !locked() {
        lock_now();
    }
}
fn watch(from: u64) {
    USED.fetch_max(from, SeqCst);
    touch();
    std::thread::spawn(|| {
        // Otherwise Windows could turn the screen off or lock it in the middle of the work.
        unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED) };
        while BY_HUB.load(SeqCst) {
            std::thread::sleep(Duration::from_millis(500));
            if locked() {
                break;
            }
            if SHARED.busy() || SHARED.manual.load(SeqCst) || SHARED.watched.load(SeqCst) {
                touch();
            }
            let quiet = now_us().saturating_sub(USED.load(SeqCst)) / 1_000_000;
            let stopped = SHARED.stopped.load(SeqCst);
            if stopped || quiet >= u64::from(SHARED.policy.load().relock_secs) {
                lock_now();
                SHARED.note("computer_locked_again", if stopped { "After the stop" } else { "After the work" });
                // A moment, so that a refusal of Windows does not become a storm.
                std::thread::sleep(Duration::from_secs(3));
            }
        }
        unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
        BY_HUB.store(false, SeqCst);
        SHARED.moved();
    });
}

// ---- setting it up ----
//
// `--unlock-on` and `--unlock-off` are for the person who runs the agent. They start the same program again with
// administrator rights as `--unlock-setup` and `--unlock-remove`, and Windows asks for consent. The password is typed into
// that second program, so nothing without administrator rights ever has it.

pub fn value(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}
/// Runs one of the four commands. Returns the exit code, or None when the arguments hold none of them.
pub fn command(args: &[String]) -> Option<i32> {
    let has = |a: &str| args.iter().any(|x| x == a);
    let ok = |r: Result<(), String>| {
        i32::from(r.is_err_and(|e| {
            if !has("--quiet") {
                message(&e);
            }
            true
        }))
    };
    if has("--unlock-on") || has("--unlock-off") {
        SHARED.config.store(Arc::new(Config::load()));
        let code = if has("--unlock-on") { turn_on(value(args, "--password-file").as_deref(), has("--quiet")) } else { turn_off() };
        crate::ui::reload();
        return Some(code);
    }
    if has("--unlock-setup") {
        return Some(ok(setup(args)));
    }
    has("--unlock-remove").then(|| ok(remove(&value(args, "--sid").unwrap_or_default())))
}

/// Starts this program again with administrator rights and waits for it.
pub fn elevate(args: &[&str]) -> i32 {
    if *crate::sys::ELEVATED {
        let r = std::process::Command::new(std::env::current_exe().unwrap_or_default()).args(args).status();
        return r.ok().and_then(|s| s.code()).unwrap_or(1);
    }
    let exe = wide(&std::env::current_exe().unwrap_or_default().to_string_lossy());
    let line = wide(&args.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" "));
    let mut i = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        hwnd: unsafe { GetForegroundWindow() },
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(line.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe {
        // The person said no.
        if ShellExecuteExW(&mut i).is_err() || i.hProcess.is_invalid() {
            return 2;
        }
        WaitForSingleObject(i.hProcess, INFINITE);
        let mut code = 1;
        let _ = GetExitCodeProcess(i.hProcess, &mut code);
        let _ = CloseHandle(i.hProcess);
        code as i32
    }
}
/// One argument, as programs of Windows take their command line apart.
fn quote(a: &str) -> String {
    let mut s = String::from('"');
    let mut slashes = 0;
    for c in a.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                s.push_str(&"\\".repeat(slashes + 1));
                slashes = 0;
            }
            _ => slashes = 0,
        }
        s.push(c);
    }
    s.push_str(&"\\".repeat(slashes));
    s + "\""
}

/// Asks for the password and stores it. 0 when it worked, 2 when the person did not want to.
pub fn turn_on(password_file: Option<&str>, quiet: bool) -> i32 {
    let c = SHARED.config.load();
    let (Some(sid), true) = (my_sid(), supported() && !c.unlock_key.is_empty() && !c.computer.is_empty()) else { return 3 };
    let mut a = vec!["--unlock-setup", "--sid", &sid, "--computer", &c.computer, "--hub-key", &c.unlock_key, "--hub", &c.hub];
    if let Some(f) = password_file {
        a.extend(["--password-file", f]);
    }
    if quiet {
        a.push("--quiet");
    }
    let code = elevate(&a);
    if code == 0 {
        allow(true);
    }
    code
}
/// The permission at the computer. It works at once, also when the person then refuses administrator rights.
fn allow(on: bool) {
    let mut c = Config::clone(&SHARED.config.load());
    if c.permissions.unlock != on {
        c.permissions.unlock = on;
        let _ = c.save();
    }
}
/// Deletes the password, and the add-on when nobody else on this computer uses it.
pub fn turn_off() -> i32 {
    allow(false);
    match my_sid().filter(|s| store::read(s).is_some()) {
        Some(sid) => elevate(&["--unlock-remove", "--sid", &sid]),
        None => 0,
    }
}

const TITLE: PCWSTR = w!("HK Computer Use Agent");
pub fn message(s: &str) {
    let s = wide(s);
    unsafe { MessageBoxW(None, PCWSTR(s.as_ptr()), TITLE, MB_OK | MB_ICONERROR) };
}

/// `COMPUTER` and `person` for a SID.
pub fn account(sid: &str) -> Option<(String, String)> {
    unsafe {
        let mut p = PSID::default();
        ConvertStringSidToSidW(PCWSTR(wide(sid).as_ptr()), &mut p).ok()?;
        let (mut name, mut domain) = ([0u16; 256], [0u16; 256]);
        let (mut n, mut d) = (256, 256);
        let mut kind = SID_NAME_USE::default();
        let r = LookupAccountSidW(None, p, Some(PWSTR(name.as_mut_ptr())), &mut n, Some(PWSTR(domain.as_mut_ptr())), &mut d, &mut kind);
        LocalFree(Some(HLOCAL(p.0)));
        r.ok()?;
        Some((String::from_utf16_lossy(&domain[..d as usize]), String::from_utf16_lossy(&name[..n as usize])))
    }
}
/// Signs the person in once, to know that the password is right.
fn check(domain: &str, name: &str, sid: &str, password: &[u16]) -> Result<(), windows::core::Error> {
    let mut p: Vec<u16> = password.iter().copied().chain([0]).collect();
    let (d, n) = (wide(domain), wide(name));
    unsafe {
        let mut token = HANDLE::default();
        let r = LogonUserW(PCWSTR(n.as_ptr()), PCWSTR(d.as_ptr()), PCWSTR(p.as_ptr()), LOGON32_LOGON_INTERACTIVE, LOGON32_PROVIDER_DEFAULT, &mut token);
        store::wipe(&mut p);
        r?;
        let same = sid_of(token).is_some_and(|s| s == sid);
        let _ = CloseHandle(token);
        if same { Ok(()) } else { Err(ERROR_LOGON_FAILURE.into()) }
    }
}

/// With administrator rights: asks for the password, checks it, stores it, and puts the add-on in place.
fn setup(args: &[String]) -> Result<(), String> {
    let need = |n: &str| value(args, n).filter(|v| !v.is_empty()).ok_or(format!("{n} is missing"));
    let (sid, computer, key, hub) = (need("--sid")?, need("--computer")?, need("--hub-key")?, need("--hub")?);
    let hex = |s: &str| s.bytes().all(|b| b.is_ascii_hexdigit());
    if key.len() != 64 || !hex(&key) || !hex(&computer) || !supported() {
        return Err("These values do not fit.".into());
    }
    let (domain, name) = account(&sid).ok_or("Windows does not know this person.")?;
    let mut password = match value(args, "--password-file") {
        Some(f) => {
            let s = std::fs::read_to_string(f).map_err(|e| e.to_string())?;
            let p: Vec<u16> = s.trim_end_matches(['\r', '\n']).encode_utf16().collect();
            check(&domain, &name, &sid, &p).map_err(|e| trouble(&e))?;
            p
        }
        None => {
            let said = format!(
                "{}\n{hub}",
                t(
                    "Enter the password of your Windows account (not the PIN). It is stored encrypted on this computer only. This hub can then unlock the computer:",
                    "أدخل كلمة مرور حساب ويندوز (وليس رقم PIN). تُحفظ مشفّرة على هذا الكمبيوتر فقط. بعدها يستطيع هذا الخادم إلغاء قفل الكمبيوتر:"
                )
            );
            let right = |_: &str, p: &[u16]| {
                if p.is_empty() {
                    return Err(t("An account without a password cannot be unlocked this way.", "لا يمكن إلغاء قفل حساب بلا كلمة مرور بهذه الطريقة.").to_string());
                }
                check(&domain, &name, &sid, p).map_err(|e| trouble(&e))
            };
            match prompt(&said, Some(&format!("{domain}\\{name}")), right) {
                Some(((), p)) => p,
                None => std::process::exit(2),
            }
        }
    };
    // An account that the hub may also sign in stays one.
    let signs_in = store::read(&sid).map(|e| e.agent).filter(|a| a.eq_ignore_ascii_case(&crate::service::program().to_string_lossy()));
    let agent = match signs_in {
        Some(a) => a,
        None => std::env::current_exe().map_err(|e| e.to_string())?.to_string_lossy().into_owned(),
    };
    let e = Entry { sid, computer, key: key.to_lowercase(), account: format!("{domain}\\{name}"), agent, refused: false };
    let r = install().and_then(|()| store::write(&e, &password).map_err(|e| e.message()));
    store::wipe(&mut password);
    r.inspect(|()| refresh()).inspect_err(|_| tidy())
}
pub fn trouble(e: &windows::core::Error) -> String {
    let own = e.message();
    if e.code() == ERROR_LOGON_FAILURE.to_hresult() {
        t(
            "This is not the right password. Enter the password of your Windows account, not the PIN. For a Microsoft account it is the password of that account.",
            "كلمة المرور غير صحيحة. أدخل كلمة مرور حساب ويندوز وليس رقم PIN. لحساب مايكروسوفت هي كلمة مرور ذلك الحساب.",
        )
        .into()
    } else {
        format!("{} {own}", t("Windows did not accept the password.", "لم يقبل ويندوز كلمة المرور."))
    }
}

/// Windows' own window for passwords. Three tries, so that the account is not locked.
/// Without a `user` the person enters the name too. `right` checks both and says what was found.
pub fn prompt<T>(said: &str, user: Option<&str>, right: impl Fn(&str, &[u16]) -> Result<T, String>) -> Option<(T, Vec<u16>)> {
    let mut b = vec![0u8; 1024];
    let mut n = 0;
    if let Some(user) = user {
        let user = wide(user);
        n = b.len() as u32;
        unsafe { CredPackAuthenticationBufferW(CRED_PACK_GENERIC_CREDENTIALS, PCWSTR(user.as_ptr()), w!(""), Some(b.as_mut_ptr()), &mut n) }.ok()?;
    }
    let mut said = said.to_string();
    for _ in 0..3 {
        let text = wide(&said);
        let title = wide(t("Remote unlock", "إلغاء القفل عن بُعد"));
        let i = CREDUI_INFOW {
            cbSize: size_of::<CREDUI_INFOW>() as u32,
            hwndParent: HWND::default(),
            pszMessageText: PCWSTR(text.as_ptr()),
            pszCaptionText: PCWSTR(title.as_ptr()),
            hbmBanner: HBITMAP::default(),
        };
        let (mut package, mut out, mut size) = (0, std::ptr::null_mut(), 0);
        let r = unsafe {
            CredUIPromptForWindowsCredentialsW(Some(&i), 0, &mut package, (n > 0).then(|| b.as_ptr().cast()), n, &mut out, &mut size, None, CREDUIWIN_GENERIC)
        };
        if r != 0 {
            return None;
        }
        let (mut u, mut p) = ([0u16; 514], [0u16; 514]);
        let (mut un, mut pn) = (u.len() as u32, p.len() as u32);
        let got = unsafe {
            let r = CredUnPackAuthenticationBufferW(
                CRED_PACK_FLAGS(0),
                out,
                size,
                Some(PWSTR(u.as_mut_ptr())),
                &mut un,
                None,
                None,
                Some(PWSTR(p.as_mut_ptr())),
                &mut pn,
            );
            store::wipe(std::slice::from_raw_parts_mut(out.cast::<u8>(), size as usize));
            CoTaskMemFree(Some(out));
            r
        };
        let password: Vec<u16> = p.iter().copied().take_while(|c| *c != 0).collect();
        store::wipe(&mut p);
        let r = match got {
            Ok(()) => right(&String::from_utf16_lossy(&u.iter().copied().take_while(|c| *c != 0).collect::<Vec<_>>()), &password),
            Err(e) => Err(e.message()),
        };
        match r {
            Ok(x) => return Some((x, password)),
            Err(e) => said = e,
        }
    }
    message(&said);
    None
}

pub fn folder() -> PathBuf {
    PathBuf::from(std::env::var_os("ProgramFiles").unwrap_or_else(|| r"C:\Program Files".into())).join("HKCUA")
}
/// How the file of this version is called. Every version and every setup has a file of its own, because the sign-in screen
/// may still have the old one open, and Windows deletes that one at its next start.
fn stem() -> String {
    use sha2::{Digest, Sha256};
    format!("hkcua-unlock-{}", &crate::config::hex(&Sha256::digest(DLL))[..12])
}
/// The file that the sign-in screen loads.
fn registered() -> Option<PathBuf> {
    store::Key::open(&format!(r"{CLASSES}\{}\InprocServer32", store::CLSID_TEXT), false).ok()?.text("").map(PathBuf::from)
}
/// Whether the sign-in screen has the add-on of another version. Only an administrator can replace it.
pub fn outdated() -> bool {
    registered().is_some_and(|f| !f.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&stem())))
}
pub fn install() -> Result<(), String> {
    let dir = folder();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
    let dll = registered().filter(|f| f.parent() == Some(&dir) && std::fs::read(f).is_ok_and(|b| b == DLL));
    let dll = dll.unwrap_or_else(|| dir.join(format!("{}-{now:x}.dll", stem())));
    // Only administrators can write below Program Files, so nobody else can put something in its place.
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    if std::fs::read(&dll).map_or(true, |b| b != DLL) {
        std::fs::write(&dll, DLL).map_err(|e| e.to_string())?;
    }
    let register = || {
        let class = format!(r"{CLASSES}\{}", store::CLSID_TEXT);
        store::Key::create(&class, None)?.set("", "HKCUA remote unlock")?;
        let k = store::Key::create(&format!(r"{class}\InprocServer32"), None)?;
        k.set("", &dll.to_string_lossy())?;
        k.set("ThreadingModel", "Apartment")?;
        // Last, because from here on the sign-in screen loads it.
        store::Key::create(&format!(r"{PROVIDERS}\{}", store::CLSID_TEXT), None)?.set("", "HKCUA remote unlock")
    };
    register().map_err(|e: windows::core::Error| e.message())?;
    clean(&dir, Some(&dll));
    Ok(())
}
/// Deletes old files, or marks them to be deleted at the next start of Windows.
fn clean(dir: &Path, keep: Option<&Path>) {
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|f| f.path()) {
        let ours = f.file_name().is_some_and(|n| n.to_string_lossy().starts_with("hkcua-unlock-"));
        if ours && Some(f.as_path()) != keep && std::fs::remove_file(&f).is_err() {
            let f = wide(&f.to_string_lossy());
            let _ = unsafe { MoveFileExW(PCWSTR(f.as_ptr()), None, MOVEFILE_DELAY_UNTIL_REBOOT) };
        }
    }
    let _ = std::fs::remove_dir(dir);
}
pub fn remove(sid: &str) -> Result<(), String> {
    if !sid.starts_with("S-1-") || sid.contains('\\') {
        return Err("--sid is missing".into());
    }
    store::remove(sid).map_err(|e| e.message())?;
    tidy();
    Ok(())
}
/// Takes the service and the add-on out of Windows when no password needs them.
pub fn tidy() {
    crate::service::tidy();
    if store::all().is_empty() {
        let _ = store::delete(&format!(r"{PROVIDERS}\{}", store::CLSID_TEXT));
        let _ = store::delete(&format!(r"{CLASSES}\{}", store::CLSID_TEXT));
        let _ = store::delete(store::ROOT);
        clean(&folder(), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_survive_the_command_line() {
        assert_eq!(quote(r"C:\a b\"), r#""C:\a b\\""#);
        assert_eq!(quote(r#"a"b"#), r#""a\"b""#);
        assert_eq!(quote(r#"a\"b"#), r#""a\\\"b""#);
    }

    #[test]
    fn this_person_has_an_account() {
        let (domain, name) = account(&my_sid().unwrap()).unwrap();
        println!("{domain}\\{name}, locked: {}", locked());
        assert!(!name.is_empty() && !locked());
    }
}
