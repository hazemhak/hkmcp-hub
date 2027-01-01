//! What the person at the computer sees: the tray icon, the frame while an app works, and one window for the settings.
//! The same thread listens for the stop hotkey, for a person's own mouse and keyboard, and for changes of windows.
use crate::{
    brain, chat,
    config::{Config, DIR},
    input::MARK,
    net::{self, Answer, Pair, Trouble, Wish},
    service,
    shared::{SHARED, now_us},
    sys, unlock, update,
    win::{self, wide},
};
use hkcua_protocol::{Mood, Unlock};
use std::{
    cell::RefCell,
    hash::{DefaultHasher, Hash, Hasher},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, AtomicIsize, Ordering::SeqCst},
    },
};
use windows::{
    Win32::{
        Foundation::{COLORREF, ERROR_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Globalization::GetUserDefaultUILanguage,
        Graphics::Gdi::*,
        System::{
            Com::{COINIT_MULTITHREADED, CoInitializeEx},
            LibraryLoader::GetModuleHandleW,
            RemoteDesktop::{NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification},
            Threading::{CreateMutexW, GetCurrentProcessId},
        },
        UI::{
            Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
            Controls::{BST_CHECKED, BST_UNCHECKED},
            HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForSystem, SetProcessDpiAwarenessContext},
            Input::{
                GetRawInputData, HRAWINPUT,
                KeyboardAndMouse::{EnableWindow, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, SetFocus, VK_F12},
                RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT, RIDEV_INPUTSINK, RIDEV_REMOVE, RIM_TYPEKEYBOARD, RIM_TYPEMOUSE, RegisterRawInputDevices,
            },
            Shell::{NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW},
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

const REFRESH: u32 = WM_APP + 1;
const TRAY: u32 = WM_APP + 2;
const SHOW: u32 = WM_APP + 3;
const QUIT: u32 = WM_APP + 4;
const ANSWER: u32 = WM_APP + 5;
const RELOAD: u32 = WM_APP + 6;

static MAIN: AtomicIsize = AtomicIsize::new(0);
static HOTKEY: AtomicBool = AtomicBool::new(false);
static ANSWERED: LazyLock<Answer> = LazyLock::new(|| Arc::new(Mutex::new(None)));

/// The text for the language of Windows.
pub fn t(english: &'static str, arabic: &'static str) -> &'static str {
    if arabic_ui() { arabic } else { english }
}
pub fn arabic_ui() -> bool {
    static A: LazyLock<bool> = LazyLock::new(|| unsafe { GetUserDefaultUILanguage() } & 0x3FF == 1);
    *A
}
pub fn hotkey() -> bool {
    HOTKEY.load(SeqCst)
}
pub fn ours(w: HWND) -> bool {
    win::pid(w) == unsafe { GetCurrentProcessId() }
}
fn main_window() -> HWND {
    HWND(MAIN.load(SeqCst) as *mut _)
}
fn post(m: u32) {
    let w = main_window();
    if !w.is_invalid() {
        let _ = unsafe { PostMessageW(Some(w), m, WPARAM(0), LPARAM(0)) };
    }
}
pub fn refresh() {
    post(REFRESH);
}
pub fn quit() {
    post(QUIT);
}

/// Tells the running agent that its settings changed.
pub fn reload() {
    let class = class();
    if let Some(w) = unsafe { FindWindowW(PCWSTR(class.as_ptr()), None) }.ok().filter(|w| !w.is_invalid()) {
        let _ = unsafe { PostMessageW(Some(w), RELOAD, WPARAM(0), LPARAM(0)) };
    }
}

/// The class of the hidden window. Agents with another folder are other agents.
fn class() -> Vec<u16> {
    let mut h = DefaultHasher::new();
    DIR.to_string_lossy().to_lowercase().hash(&mut h);
    wide(&format!("HKCUA-{:016x}", h.finish()))
}

pub fn main(args: &[String]) {
    let has = |a: &str| args.iter().any(|x| x == a);
    let value = |a: &str| args.iter().position(|x| x == a).and_then(|i| args.get(i + 1)).cloned();
    let class = class();
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let other = || FindWindowW(PCWSTR(class.as_ptr()), None).ok().filter(|w| !w.is_invalid());
        if has("--quit") {
            if let Some(w) = other() {
                use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
                let mut pid = 0;
                GetWindowThreadProcessId(w, Some(&mut pid));
                let process = OpenProcess(PROCESS_SYNCHRONIZE, false, pid);
                let _ = PostMessageW(Some(w), QUIT, WPARAM(0), LPARAM(0));
                // The installer waits for this program, so this waits for the other one. Its window is gone a moment
                // before the process, and until then Windows keeps the file locked.
                if let Ok(p) = process {
                    WaitForSingleObject(p, 10_000);
                    let _ = windows::Win32::Foundation::CloseHandle(p);
                }
            }
            return;
        }
        // After an update the old program may need a moment to end.
        for i in 0.. {
            let m = CreateMutexW(None, false, PCWSTR(class.as_ptr()));
            if m.is_ok() && GetLastError() != ERROR_ALREADY_EXISTS {
                break;
            }
            if let Ok(m) = m {
                let _ = windows::Win32::Foundation::CloseHandle(m);
            }
            if !has("--after") || i > 50 {
                if let Some(w) = other().filter(|_| !has("--tray")) {
                    let _ = PostMessageW(Some(w), SHOW, WPARAM(0), LPARAM(0));
                }
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        update::clean();
        let _ = std::fs::create_dir_all(&*DIR);
        SHARED.config.store(Arc::new(Config::load().take_over()));
        create(&class);
        net::start();
        brain::start();
        if let (Some(hub), Some(code)) = (value("--hub"), value("--code")) {
            if let Some(n) = value("--name") {
                let mut c = Config::clone(&SHARED.config.load());
                c.name = n;
                let _ = c.save();
            }
            net::wish(Wish::Pair(Pair { hub, code, fingerprint: value("--fingerprint").unwrap_or_default(), answer: Box::new(|_| {}) }));
        } else if !has("--tray") || !SHARED.config.load().paired() && !brain::ready() {
            post(SHOW);
        }
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            let form = UI.with_borrow(|u| u.form.as_ref().map(|f| f.window));
            if form.is_some_and(|f| IsDialogMessageW(f, &m).as_bool()) || chat::keys(&m) {
                continue;
            }
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}

#[derive(Default)]
struct Ui {
    icon: HICON,
    frame: HWND,
    text: String,
    form: Option<Form>,
    hooks: Vec<HWINEVENTHOOK>,
    listening: bool,
    news: String,
    said: String,
    moved: (i32, u64),
    /// Explorer asks for the icon again after it started anew.
    taskbar: u32,
}
struct Form {
    window: HWND,
    font: HFONT,
    hub: HWND,
    name: HWND,
    code: HWND,
    boxes: Vec<HWND>,
    auto: HWND,
    status: HWND,
    connect: HWND,
    unlock: HWND,
    unlock_text: HWND,
    sign_in: HWND,
    sign_in_text: HWND,
}
thread_local! {
    static UI: RefCell<Ui> = RefCell::default();
}

pub fn instance() -> HINSTANCE {
    unsafe { GetModuleHandleW(None) }.unwrap_or_default().into()
}

unsafe fn create(name: &[u16]) {
    unsafe {
        let icon = LoadIconW(Some(instance()), PCWSTR(std::ptr::dangling::<u16>())).or_else(|_| LoadIconW(None, IDI_APPLICATION)).unwrap_or_default();
        let c = |name, f, brush| WNDCLASSW {
            lpfnWndProc: Some(f),
            hInstance: instance(),
            lpszClassName: name,
            hIcon: icon,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: brush,
            ..Default::default()
        };
        RegisterClassW(&c(PCWSTR(name.as_ptr()), hidden, HBRUSH::default()));
        RegisterClassW(&c(w!("HKCUA-frame"), frame, HBRUSH::default()));
        RegisterClassW(&c(w!("HKCUA-form"), form, GetSysColorBrush(COLOR_WINDOW)));
        let main =
            CreateWindowExW(WINDOW_EX_STYLE::default(), PCWSTR(name.as_ptr()), w!("HKCUA"), WS_OVERLAPPED, 0, 0, 0, 0, None, None, Some(instance()), None)
                .expect("a window");
        MAIN.store(main.0 as isize, SeqCst);
        // Never in pictures: a model would take the frame for a part of the screen.
        let frame = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("HKCUA-frame"),
            w!("HKCUA"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance()),
            None,
        )
        .unwrap_or_default();
        let _ = SetLayeredWindowAttributes(frame, COLORREF(0), 235, LWA_ALPHA);
        let _ = SetWindowDisplayAffinity(frame, WDA_EXCLUDEFROMCAPTURE);
        let hot = RegisterHotKey(Some(main), 1, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, VK_F12.0.into());
        HOTKEY.store(hot.is_ok(), SeqCst);
        let _ = WTSRegisterSessionNotification(main, NOTIFY_FOR_THIS_SESSION);
        UI.with_borrow_mut(|u| {
            u.icon = icon;
            u.frame = frame;
            u.taskbar = RegisterWindowMessageW(w!("TaskbarCreated"));
        });
        tray(NIM_ADD, None);
    }
}

fn mood_text() -> String {
    let who = SHARED.who().filter(|w| !w.is_empty()).unwrap_or_else(|| t("An AI app", "تطبيق ذكاء اصطناعي").into());
    match SHARED.mood() {
        Mood::Stopped => {
            t("Stopped. Choose \"Continue\" in this menu to allow work again.", "متوقف. اختر \"متابعة\" من هذه القائمة للسماح بالعمل من جديد.").into()
        }
        Mood::Paused => t("Paused", "متوقف مؤقتًا").into(),
        Mood::Manual => t("A person controls this computer from the dashboard", "شخص يتحكم بهذا الكمبيوتر من لوحة التحكم").into(),
        Mood::Waiting => format!("{who}: {}", t("waits until you are done", "ينتظر حتى تنتهي")),
        Mood::Working => format!("{who} {}", t("controls this computer", "يتحكم بهذا الكمبيوتر")),
        Mood::Locked | Mood::Ready if SHARED.watched.load(SeqCst) => {
            t("Somebody watches this screen from the dashboard", "شخص يشاهد هذه الشاشة من لوحة التحكم").into()
        }
        _ if SHARED.online.load(SeqCst) => t("Connected and ready", "متصل وجاهز").into(),
        _ if brain::ready() && !SHARED.config.load().paired() => t("Ready. Works without a hub", "جاهز. يعمل دون خادم").into(),
        _ => SHARED.news.load().to_string(),
    }
}

fn tray(what: windows::Win32::UI::Shell::NOTIFY_ICON_MESSAGE, balloon: Option<&str>) {
    let icon = UI.with_borrow(|u| u.icon);
    let mut n = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: main_window(),
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: TRAY,
        hIcon: icon,
        ..Default::default()
    };
    let put = |to: &mut [u16], s: &str| {
        let s: Vec<u16> = s.encode_utf16().take(to.len() - 1).collect();
        to[..s.len()].copy_from_slice(&s);
    };
    put(&mut n.szTip, &format!("HKCUA: {}", mood_text()));
    if let Some(b) = balloon {
        n.uFlags |= NIF_INFO;
        n.dwInfoFlags = NIIF_INFO;
        put(&mut n.szInfoTitle, "HK Computer Use Agent");
        put(&mut n.szInfo, b);
    }
    let _ = unsafe { Shell_NotifyIconW(what, &n) };
}

/// Follows the state: the frame, the icon, and what this thread listens to.
fn update_all(now: bool) {
    let mood = SHARED.mood();
    let busy = SHARED.busy();
    // Apps often send one request after another. Between them everything stays as it is, because showing the frame
    // and starting to listen would flicker, and would delay the first input of each request.
    if !now && !busy && mood == Mood::Ready && UI.with_borrow(|u| u.listening) {
        unsafe { SetTimer(Some(main_window()), 1, 2000, None) };
        return;
    }
    listen(busy || SHARED.watched.load(SeqCst), busy);
    let shown = busy || mood == Mood::Manual || SHARED.watched.load(SeqCst);
    let text = if shown && (SHARED.policy.load().indicator || SHARED.chat_works()) {
        format!("{}   •   Ctrl+Alt+F12 {}", mood_text(), t("stops it", "لإيقافه"))
    } else {
        String::new()
    };
    let w = UI.with_borrow_mut(|u| {
        let new = u.text != text;
        u.text.clone_from(&text);
        new.then_some(u.frame)
    });
    if let Some(w) = w {
        unsafe {
            if text.is_empty() {
                let _ = ShowWindow(w, SW_HIDE);
            } else {
                shape(w);
                let _ = InvalidateRect(Some(w), None, true);
            }
        }
    }
    let tip = format!("{}{}", mood_text(), SHARED.news.load());
    if UI.with_borrow_mut(|u| std::mem::replace(&mut u.news, tip.clone()) != tip) {
        tray(NIM_MODIFY, None);
        show_status();
    }
}

/// Changes of windows, and a person's own input, are only watched while something runs. An idle agent does nothing.
fn listen(windows: bool, person: bool) {
    unsafe extern "system" fn event(_: HWINEVENTHOOK, _: u32, _: HWND, object: i32, _: i32, _: u32, _: u32) {
        // The pointer and the blinking text cursor are not changes that anybody waits for.
        if object != OBJID_CURSOR.0 && object != OBJID_CARET.0 {
            SHARED.changed_at.store(now_us(), SeqCst);
            SHARED.ring();
        }
    }
    UI.with_borrow_mut(|u| unsafe {
        if windows && u.hooks.is_empty() {
            for (a, b) in [
                (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
                (EVENT_SYSTEM_MENUPOPUPSTART, EVENT_SYSTEM_MENUPOPUPEND),
                (EVENT_OBJECT_CREATE, EVENT_OBJECT_VALUECHANGE),
            ] {
                let h = SetWinEventHook(a, b, None, Some(event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
                if !h.is_invalid() {
                    u.hooks.push(h);
                }
            }
        } else if !windows {
            for h in u.hooks.drain(..) {
                let _ = UnhookWinEvent(h);
            }
        }
        if person != u.listening {
            u.listening = person;
            let d = |usage| RAWINPUTDEVICE {
                usUsagePage: 1,
                usUsage: usage,
                dwFlags: if person { RIDEV_INPUTSINK } else { RIDEV_REMOVE },
                hwndTarget: if person { main_window() } else { HWND::default() },
            };
            // Mouse and keyboard.
            let _ = RegisterRawInputDevices(&[d(2), d(6)], size_of::<RAWINPUTDEVICE>() as u32);
        }
    });
}
/// Whether this input came from a person. The agent's own carries its mark.
unsafe fn from_person(l: LPARAM) -> bool {
    unsafe {
        let mut r = RAWINPUT::default();
        let mut n = size_of::<RAWINPUT>() as u32;
        if GetRawInputData(HRAWINPUT(l.0 as *mut _), RID_INPUT, Some((&raw mut r).cast()), &mut n, size_of::<RAWINPUTHEADER>() as u32) == u32::MAX {
            return false;
        }
        if r.header.dwType == RIM_TYPEKEYBOARD.0 {
            return r.data.keyboard.ExtraInformation as usize != MARK;
        }
        if r.header.dwType != RIM_TYPEMOUSE.0 || r.data.mouse.ulExtraInformation as usize == MARK {
            return false;
        }
        let m = &r.data.mouse;
        if m.Anonymous.Anonymous.usButtonFlags != 0 {
            return true;
        }
        // A mouse on a desk that somebody bumps moves by a point or two.
        UI.with_borrow_mut(|u| {
            let now = now_us();
            if now - u.moved.1 > 500_000 {
                u.moved = (0, now);
            }
            u.moved.0 += m.lLastX.abs().min(1000) + m.lLastY.abs().min(1000);
            u.moved.0 > 12
        })
    }
}

unsafe extern "system" fn hidden(w: HWND, m: u32, wp: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_HOTKEY => {
                SHARED.stop(t("Ctrl+Alt+F12 was pressed", "ضُغط Ctrl+Alt+F12"));
                tray(NIM_MODIFY, Some(t("Everything was stopped. Continue from the menu of this icon.", "أُوقف كل شيء. تابع من قائمة هذه الأيقونة.")));
            }
            WM_INPUT => {
                if from_person(l) {
                    let fresh = now_us();
                    SHARED.person_at.store(fresh, SeqCst);
                }
                return DefWindowProcW(w, m, wp, l);
            }
            REFRESH => update_all(false),
            WM_TIMER => {
                let _ = KillTimer(Some(w), 1);
                update_all(true);
            }
            SHOW => open(),
            RELOAD => {
                SHARED.config.store(Arc::new(Config::load()));
                net::wish(Wish::Again);
                show_unlock();
                show_sign_in();
            }
            QUIT => {
                SHARED.lost();
                unlock::leave();
                tray(NIM_DELETE, None);
                std::process::exit(0);
            }
            ANSWER => answered(),
            TRAY => match l.0 as u32 {
                WM_RBUTTONUP | WM_CONTEXTMENU => menu(w),
                WM_LBUTTONUP => open(),
                _ => {}
            },
            WM_WTSSESSION_CHANGE => {
                crate::capture::tidy(std::time::Duration::ZERO);
                SHARED.moved();
                SHARED.ring();
            }
            WM_DISPLAYCHANGE => {
                crate::capture::tidy(std::time::Duration::ZERO);
                net::wish(Wish::Again);
                UI.with_borrow_mut(|u| u.text.clear());
                update_all(true);
            }
            // After sleep the old connection is dead, and the network may need a moment.
            WM_POWERBROADCAST if wp.0 as u32 == PBT_APMRESUMEAUTOMATIC => net::wish(Wish::Again),
            WM_ENDSESSION if wp.0 != 0 => SHARED.lost(),
            m if m != 0 && UI.try_with(|u| u.try_borrow().is_ok_and(|u| u.taskbar == m)).unwrap_or(false) => tray(NIM_ADD, None),
            _ => return DefWindowProcW(w, m, wp, l),
        }
        LRESULT(0)
    }
}

unsafe fn menu(w: HWND) {
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        let add = |id: usize, s: &str, grey: bool| {
            let s = wide(s);
            let _ = AppendMenuW(m, if grey { MF_STRING | MF_GRAYED } else { MF_STRING }, id, PCWSTR(s.as_ptr()));
        };
        let halted = SHARED.stopped.load(SeqCst) || SHARED.paused.load(SeqCst);
        add(9, &mood_text(), true);
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        if halted {
            add(1, t("Continue", "متابعة"), false);
        } else {
            add(2, t("Pause", "إيقاف مؤقت"), false);
        }
        add(3, t("Stop everything now\tCtrl+Alt+F12", "أوقف كل شيء الآن\tCtrl+Alt+F12"), SHARED.stopped.load(SeqCst));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        add(6, t("Chat…", "المحادثة…"), false);
        add(7, t("AI models…", "نماذج الذكاء الاصطناعي…"), false);
        add(4, t("Settings…", "الإعدادات…"), false);
        add(5, t("Quit", "إنهاء"), false);
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        // Without this the menu stays open when somebody clicks beside it.
        let _ = SetForegroundWindow(w);
        let r = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, None, w, None);
        let _ = DestroyMenu(m);
        match r.0 {
            1 => {
                SHARED.resume(true);
                SHARED.note("computer_resume", t("At the computer", "على الكمبيوتر"));
            }
            2 => {
                SHARED.pause();
                SHARED.note("computer_pause", t("At the computer", "على الكمبيوتر"));
            }
            3 => SHARED.stop(t("Stopped at the tray icon", "أُوقف من أيقونة شريط المهام")),
            4 => open_form(),
            6 => chat::open(),
            7 => chat::open_models(),
            5 => post(QUIT),
            _ => {}
        }
    }
}

// ---- the frame ----

/// A frame around every monitor and a label at the top of the first one. Only these parts belong to the window, so
/// nothing below it is covered.
unsafe fn shape(w: HWND) {
    unsafe {
        let all = sys::monitors();
        let (x0, y0) = (all.iter().map(|m| m.x).min().unwrap_or(0), all.iter().map(|m| m.y).min().unwrap_or(0));
        let (x1, y1) = (all.iter().map(|m| m.x + m.width as i32).max().unwrap_or(1), all.iter().map(|m| m.y + m.height as i32).max().unwrap_or(1));
        let region = CreateRectRgn(0, 0, 0, 0);
        for m in &all {
            let n = (4 * m.scale as i32 / 100).max(3);
            let (l, t, r, b) = (m.x - x0, m.y - y0, m.x - x0 + m.width as i32, m.y - y0 + m.height as i32);
            let (outer, inner) = (CreateRectRgn(l, t, r, b), CreateRectRgn(l + n, t + n, r - n, b - n));
            CombineRgn(Some(outer), Some(outer), Some(inner), RGN_DIFF);
            CombineRgn(Some(region), Some(region), Some(outer), RGN_OR);
            let _ = DeleteObject(outer.into());
            let _ = DeleteObject(inner.into());
        }
        if let Some(r) = label(w, x0, y0) {
            let pill = CreateRoundRectRgn(r.left, r.top, r.right, r.bottom, 16, 16);
            CombineRgn(Some(region), Some(region), Some(pill), RGN_OR);
            let _ = DeleteObject(pill.into());
        }
        let _ = SetWindowPos(w, Some(HWND_TOPMOST), x0, y0, x1 - x0, y1 - y0, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        SetWindowRgn(w, Some(region), true);
    }
}
fn font(scale: i32, bold: bool) -> HFONT {
    unsafe {
        CreateFontW(
            -(13 * scale / 100),
            0,
            0,
            0,
            if bold { 600 } else { 400 },
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY,
            0,
            w!("Segoe UI"),
        )
    }
}
/// Where the label is, inside the window.
unsafe fn label(w: HWND, x0: i32, y0: i32) -> Option<RECT> {
    let m = sys::monitors().into_iter().next()?;
    let text = UI.with_borrow(|u| u.text.clone());
    unsafe {
        let dc = GetDC(Some(w));
        let f = font(m.scale as i32, true);
        let old = SelectObject(dc, f.into());
        let mut r = RECT::default();
        DrawTextW(dc, &mut text.encode_utf16().collect::<Vec<_>>(), &mut r, DT_CALCRECT | DT_SINGLELINE);
        SelectObject(dc, old);
        let _ = DeleteObject(f.into());
        ReleaseDC(Some(w), dc);
        let (cx, cy) = (r.right + 36 * m.scale as i32 / 100, r.bottom + 14 * m.scale as i32 / 100);
        let left = m.x - x0 + (m.width as i32 - cx) / 2;
        let top = m.y - y0 + 4;
        Some(RECT { left, top, right: left + cx, bottom: top + cy })
    }
}
unsafe extern "system" fn frame(w: HWND, m: u32, wp: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_PAINT => {
                let mut p = PAINTSTRUCT::default();
                let dc = BeginPaint(w, &mut p);
                let brush = CreateSolidBrush(COLORREF(0x00_B4_5A_1E));
                let mut all = RECT::default();
                let _ = GetClientRect(w, &mut all);
                FillRect(dc, &all, brush);
                let _ = DeleteObject(brush.into());
                let mons = sys::monitors();
                let (x0, y0) = (mons.iter().map(|m| m.x).min().unwrap_or(0), mons.iter().map(|m| m.y).min().unwrap_or(0));
                if let Some(mut r) = label(w, x0, y0) {
                    let f = font(mons[0].scale as i32, true);
                    let old = SelectObject(dc, f.into());
                    SetBkMode(dc, TRANSPARENT);
                    SetTextColor(dc, COLORREF(0x00FF_FFFF));
                    let text = UI.with_borrow(|u| u.text.clone());
                    let rtl = if arabic_ui() { DT_RTLREADING } else { DRAW_TEXT_FORMAT(0) };
                    DrawTextW(dc, &mut text.encode_utf16().collect::<Vec<_>>(), &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE | rtl);
                    SelectObject(dc, old);
                    let _ = DeleteObject(f.into());
                }
                let _ = EndPaint(w, &p);
                LRESULT(0)
            }
            WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
            _ => DefWindowProcW(w, m, wp, l),
        }
    }
}

// ---- the settings window ----

const CONNECT: usize = 101;
const SAVE: usize = 102;
const FORGET: usize = 103;
const CHAT: usize = 110;
const MODELS: usize = 111;
const UNLOCK: usize = 104;
const SIGN_IN: usize = 105;

pub fn text_of(w: HWND) -> String {
    win::text_of(w).trim().to_string()
}
pub fn set_text(w: HWND, s: &str) {
    let s = wide(s);
    let _ = unsafe { SetWindowTextW(w, PCWSTR(s.as_ptr())) };
}

/// The window that somebody most likely wants.
fn open() {
    if brain::ready() { chat::open() } else { open_form() }
}
fn open_form() {
    if let Some(w) = UI.with_borrow(|u| u.form.as_ref().map(|f| f.window)) {
        unsafe {
            let _ = ShowWindow(w, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(w);
        }
        return;
    }
    let c = SHARED.config.load().clone();
    unsafe {
        let dpi = GetDpiForSystem() as i32;
        let s = |n: i32| n * dpi / 96;
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let rtl = if arabic_ui() { WS_EX_LAYOUTRTL } else { WINDOW_EX_STYLE::default() };
        let mut r = RECT { left: 0, top: 0, right: s(460), bottom: s(630) };
        let _ = AdjustWindowRectEx(&mut r, style, false, rtl);
        let (cx, cy) = (r.right - r.left, r.bottom - r.top);
        let (x, y) = ((GetSystemMetrics(SM_CXSCREEN) - cx) / 2, ((GetSystemMetrics(SM_CYSCREEN) - cy) / 2).max(0));
        let Ok(win) = CreateWindowExW(rtl, w!("HKCUA-form"), w!("HK Computer Use Agent"), style, x, y, cx, cy, None, None, Some(instance()), None) else {
            return;
        };
        let f = CreateFontW(-s(13), 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI"));
        let part = |class: PCWSTR, text: &str, style: WINDOW_STYLE, ex: WINDOW_EX_STYLE, [x, y, w, h]: [i32; 4], id: usize| {
            let t = wide(text);
            let p = CreateWindowExW(
                ex,
                class,
                PCWSTR(t.as_ptr()),
                WS_CHILD | WS_VISIBLE | style,
                s(x),
                s(y),
                s(w),
                s(h),
                Some(win),
                Some(HMENU(id as *mut _)),
                Some(instance()),
                None,
            )
            .unwrap_or_default();
            SendMessageW(p, WM_SETFONT, Some(WPARAM(f.0 as usize)), Some(LPARAM(1)));
            p
        };
        let none = WINDOW_EX_STYLE::default();
        let label = |text: &str, y: i32| part(w!("STATIC"), text, WINDOW_STYLE::default(), none, [20, y, 420, 18], 0);
        let edit = |text: &str, y: i32| part(w!("EDIT"), text, WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32), WS_EX_CLIENTEDGE, [20, y, 420, 26], 0);
        let check = |text: &str, on: bool, y: i32| {
            let b = part(w!("BUTTON"), text, WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32), none, [20, y, 420, 22], 0);
            SendMessageW(b, BM_SETCHECK, Some(WPARAM(if on { BST_CHECKED } else { BST_UNCHECKED }.0 as usize)), None);
            b
        };
        label(t("Hub address, as in the dashboard", "عنوان الخادم كما في لوحة التحكم"), 14);
        let hub = edit(&c.hub, 34);
        label(t("Name of this computer", "اسم هذا الكمبيوتر"), 68);
        let name = edit(&c.name, 88);
        label(t("Pairing code from the dashboard (used once)", "رمز الربط من لوحة التحكم (يُستخدم مرة واحدة)"), 122);
        let code = edit("", 142);
        label(t("What apps may do on this computer:", "ما يُسمح للتطبيقات بفعله على هذا الكمبيوتر:"), 180);
        let p = c.permissions;
        let boxes = vec![
            check(t("See the screen and the windows", "رؤية الشاشة والنوافذ"), p.view, 202),
            check(t("Use mouse and keyboard", "استخدام الفأرة ولوحة المفاتيح"), p.input, 226),
            check(t("Start and close programs", "تشغيل البرامج وإغلاقها"), p.apps, 250),
            check(t("Use the clipboard", "استخدام الحافظة"), p.clipboard, 274),
            check(t("Use a browser window of its own (Chrome or Edge)", "استخدام نافذة متصفح خاصة به (Chrome أو Edge)"), p.browser, 298),
        ];
        let unlock_text = part(w!("STATIC"), "", WINDOW_STYLE::default(), none, [20, 332, 270, 18], 0);
        let sign_in_text = part(w!("STATIC"), "", WINDOW_STYLE::default(), none, [20, 366, 270, 18], 0);
        let auto = check(t("Start with Windows", "التشغيل مع ويندوز"), sys::autostart(), 400);
        let status = part(w!("STATIC"), "", WINDOW_STYLE::default(), none, [20, 434, 420, 84], 0);
        let button = |text: &str, [x, y]: [i32; 2], w: i32, id: usize, main: bool| {
            part(w!("BUTTON"), text, WS_TABSTOP | WINDOW_STYLE(if main { BS_DEFPUSHBUTTON } else { BS_PUSHBUTTON } as u32), none, [x, y, w, 32], id)
        };
        let connect = button(t("Connect", "اتصال"), [20, 538], 120, CONNECT, true);
        button(t("Save", "حفظ"), [150, 538], 110, SAVE, false);
        button(t("Forget the hub", "نسيان الخادم"), [270, 538], 170, FORGET, false);
        let unlock = button("", [300, 325], 140, UNLOCK, false);
        let sign_in = button(t("Accounts…", "الحسابات…"), [300, 359], 140, SIGN_IN, false);
        button(t("Chat on this computer…", "محادثة على هذا الكمبيوتر…"), [20, 578], 205, CHAT, false);
        button(t("AI models…", "نماذج الذكاء الاصطناعي…"), [235, 578], 205, MODELS, false);
        UI.with_borrow_mut(|u| {
            u.form = Some(Form { window: win, font: f, hub, name, code, boxes, auto, status, connect, unlock, unlock_text, sign_in, sign_in_text })
        });
        show_status();
        show_unlock();
        show_sign_in();
        let _ = ShowWindow(win, SW_SHOWNORMAL);
        let _ = SetForegroundWindow(win);
        let _ = SetFocus(Some(if c.hub.is_empty() { hub } else { code }));
    }
}
fn show_status() {
    let hot = if hotkey() {
        t("Ctrl+Alt+F12 stops everything at once.", "Ctrl+Alt+F12 يوقف كل شيء فورًا.")
    } else {
        t("Another program uses Ctrl+Alt+F12. Use the tray icon to stop.", "برنامج آخر يستخدم Ctrl+Alt+F12. استخدم أيقونة شريط المهام للإيقاف.")
    };
    let extra = UI.with_borrow(|u| u.said.clone());
    let s = format!("{}\n{hot}   v{}", if extra.is_empty() { SHARED.news.load().to_string() } else { extra }, sys::VERSION);
    if let Some(w) = UI.with_borrow(|u| u.form.as_ref().map(|f| f.status)) {
        set_text(w, &s);
    }
}
/// Whether the hub may unlock this computer, and what the button beside it does.
fn show_unlock() {
    let Some((b, l)) = UI.with_borrow(|u| u.form.as_ref().map(|f| (f.unlock, f.unlock_text))) else { return };
    let on = SHARED.config.load().permissions.unlock;
    let (text, action) = match unlock::state() {
        Unlock::Unsupported => (t("Remote unlock: not available here", "إلغاء القفل عن بُعد: غير متاح هنا"), t("Turn on…", "تشغيل…")),
        Unlock::Ready if on && unlock::outdated() => {
            (t("Remote unlock: updated, turn it on again", "إلغاء القفل عن بُعد: شغّله من جديد بعد التحديث"), t("Turn on…", "تشغيل…"))
        }
        Unlock::Ready if on => (t("Remote unlock: on", "إلغاء القفل عن بُعد: مفعّل"), t("Turn off…", "إيقاف…")),
        Unlock::Refused => (t("Remote unlock: enter the new password", "إلغاء القفل عن بُعد: أدخل كلمة المرور الجديدة"), t("Turn on…", "تشغيل…")),
        _ => (t("Remote unlock: off", "إلغاء القفل عن بُعد: متوقف"), t("Turn on…", "تشغيل…")),
    };
    set_text(l, text);
    set_text(b, action);
    let _ = unsafe { EnableWindow(b, unlock::state() != Unlock::Unsupported) };
}
/// How many accounts the hub may sign in, and whether the service for it is connected.
fn show_sign_in() {
    let Some((b, l)) = UI.with_borrow(|u| u.form.as_ref().map(|f| (f.sign_in, f.sign_in_text))) else { return };
    let all = service::ready();
    let text = if all.is_empty() {
        t("Sign-in from the hub: off", "تسجيل الدخول من الخادم: متوقف").to_string()
    } else if all.iter().any(|e| e.refused) {
        t("Sign-in from the hub: enter a new password", "تسجيل الدخول من الخادم: أدخل كلمة مرور جديدة").to_string()
    } else {
        format!("{} {}", t("Sign-in from the hub, accounts:", "تسجيل الدخول من الخادم، الحسابات:"), all.len())
    };
    set_text(l, &text);
    let _ = unsafe { EnableWindow(b, unlock::supported()) };
}
/// The menu of the accounts: add one, remove one, turn it off.
fn accounts(w: HWND) {
    let all = service::ready();
    let chosen = unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        let add = |id: usize, s: &str, grey: bool| {
            // An & would underline the next letter.
            let s = wide(&s.replace('&', "&&"));
            let _ = AppendMenuW(m, if grey { MF_STRING | MF_GRAYED } else { MF_STRING }, id, PCWSTR(s.as_ptr()));
        };
        if !all.is_empty() {
            add(9, &format!("{} {}", t("Service:", "الخدمة:"), service::news()), true);
        }
        add(1, t("Add an account, or enter a new password…", "إضافة حساب أو إدخال كلمة مرور جديدة…"), false);
        for (i, e) in all.iter().enumerate() {
            add(100 + i, &format!("{} {}", t("Remove", "إزالة"), e.account), false);
        }
        if !all.is_empty() {
            add(2, t("Turn off and remove all", "إيقاف وإزالة الكل"), false);
        }
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        let r = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, None, w, None);
        let _ = DestroyMenu(m);
        r.0 as usize
    };
    let sid = match chosen {
        1 => {
            let c = SHARED.config.load();
            if !c.paired() || !net::SIGN_IN.load(SeqCst) {
                said(t("Connect this computer to a hub of version 0.16 or newer first.", "اربط هذا الكمبيوتر أولًا بخادم إصداره 0.16 أو أحدث."));
                return;
            }
            let q = wide(t(
                "Your hub can then sign this Windows account in, also after a restart when nobody has signed in yet, and AI apps can when you allow it in the dashboard. It locks again after the work. A small service starts with Windows for this.\n\nWindows asks for administrator rights, and then for the name and the password of the account. Add each account that the hub may use. The passwords are stored encrypted on this computer and are never sent to the hub. Administrators of this computer could read them, and whoever controls your hub could sign in to these accounts.\n\nAdd an account?",
                "بعدها يستطيع خادمك تسجيل دخول حساب ويندوز هذا، حتى بعد إعادة التشغيل وقبل أن يسجّل أحد دخوله، وتستطيع ذلك تطبيقات الذكاء الاصطناعي إن سمحت لها في لوحة التحكم. ويُقفل من جديد بعد انتهاء العمل. تعمل لذلك خدمة صغيرة تبدأ مع ويندوز.\n\nيطلب ويندوز صلاحيات المسؤول ثم اسم الحساب وكلمة مروره. أضف كل حساب يُسمح للخادم باستخدامه. تُحفظ كلمات المرور مشفّرة على هذا الكمبيوتر ولا تُرسل إلى الخادم أبدًا. يستطيع مسؤولو هذا الكمبيوتر قراءتها، ومن يتحكم بخادمك يستطيع الدخول إلى هذه الحسابات.\n\nهل تريد إضافة حساب؟",
            ));
            if unsafe { MessageBoxW(Some(w), PCWSTR(q.as_ptr()), w!("HK Computer Use Agent"), MB_YESNO | MB_ICONQUESTION) } != IDYES {
                return;
            }
            None
        }
        2 => None,
        n if n >= 100 => all.get(n - 100).map(|e| e.sid.clone()),
        _ => return,
    };
    // Windows' prompts take as long as the person does, so not in the thread of the window.
    std::thread::spawn(move || {
        if chosen == 1 {
            service::add(None, None, false);
        } else {
            service::remove(sid.as_deref());
        }
        reload();
    });
}
fn change_unlock(w: HWND) {
    if !SHARED.config.load().paired() || SHARED.config.load().unlock_key.is_empty() {
        said(t("Connect this computer to a hub of version 0.14 or newer first.", "اربط هذا الكمبيوتر أولًا بخادم إصداره 0.14 أو أحدث."));
        return;
    }
    let on = SHARED.config.load().permissions.unlock && unlock::state() == Unlock::Ready && !unlock::outdated();
    let q = wide(if on {
        t(
            "Turn remote unlock off? The stored password is deleted. Windows asks for administrator rights for that.",
            "هل تريد إيقاف إلغاء القفل عن بُعد؟ ستُحذف كلمة المرور المحفوظة. يطلب ويندوز صلاحيات المسؤول لذلك.",
        )
    } else {
        t(
            "With remote unlock your hub can unlock this computer while you are signed in, and AI apps can when you allow it in the dashboard. It locks again after the work.\n\nWindows asks for administrator rights, and then for the password of your Windows account. The password is stored encrypted on this computer and is never sent to the hub. Administrators of this computer could read it, and whoever controls your hub could unlock this computer.\n\nTurn it on?",
            "مع إلغاء القفل عن بُعد يستطيع خادمك إلغاء قفل هذا الكمبيوتر وأنت مسجّل الدخول، وتستطيع ذلك تطبيقات الذكاء الاصطناعي إن سمحت لها في لوحة التحكم. ويُقفل من جديد بعد انتهاء العمل.\n\nيطلب ويندوز صلاحيات المسؤول ثم كلمة مرور حساب ويندوز. تُحفظ كلمة المرور مشفّرة على هذا الكمبيوتر ولا تُرسل إلى الخادم أبدًا. يستطيع مسؤولو هذا الكمبيوتر قراءتها، ومن يتحكم بخادمك يستطيع إلغاء قفل هذا الكمبيوتر.\n\nهل تريد تشغيله؟",
        )
    });
    if unsafe { MessageBoxW(Some(w), PCWSTR(q.as_ptr()), w!("HK Computer Use Agent"), MB_YESNO | MB_ICONQUESTION) } != IDYES {
        return;
    }
    // Windows' prompts take as long as the person does, so not in the thread of the window.
    std::thread::spawn(move || {
        if on {
            unlock::turn_off();
        } else {
            unlock::turn_on(None, false);
        }
        reload();
    });
}
/// Keeps everything in the form except the connection.
fn save_form() -> Option<(String, String)> {
    let (hub, name, code, boxes, auto) = UI.with_borrow(|u| u.form.as_ref().map(|f| (f.hub, f.name, f.code, f.boxes.clone(), f.auto)))?;
    let on = |w: HWND| unsafe { SendMessageW(w, BM_GETCHECK, None, None) }.0 == BST_CHECKED.0 as isize;
    let mut c = Config::clone(&SHARED.config.load());
    let n = text_of(name);
    if !n.is_empty() {
        c.name = n.chars().take(60).collect();
    }
    let p = &mut c.permissions;
    for (to, w) in [&mut p.view, &mut p.input, &mut p.apps, &mut p.clipboard, &mut p.browser].into_iter().zip(&boxes) {
        *to = on(*w);
    }
    if let Err(e) = c.save() {
        said(&format!("{} {e}", t("The settings could not be saved.", "تعذّر حفظ الإعدادات.")));
        return None;
    }
    if on(auto) != sys::autostart() {
        sys::set_autostart(on(auto));
    }
    net::wish(Wish::Again);
    Some((text_of(hub), text_of(code)))
}
fn said(s: &str) {
    UI.with_borrow_mut(|u| u.said = s.into());
    show_status();
}
thread_local! {
    static TRIED: RefCell<(String, String)> = RefCell::default();
}
fn connect(hub: String, code: String, fingerprint: String) {
    if let Some(b) = UI.with_borrow(|u| u.form.as_ref().map(|f| f.connect)) {
        let _ = unsafe { EnableWindow(b, false) };
    }
    said(t("Connecting…", "جارٍ الاتصال…"));
    TRIED.with_borrow_mut(|x| *x = (hub.clone(), code.clone()));
    let answer = Box::new(|r| {
        *ANSWERED.lock().unwrap() = Some(r);
        post(ANSWER);
    });
    net::wish(Wish::Pair(Pair { hub, code, fingerprint, answer }));
}
fn answered() {
    let Some(r) = ANSWERED.lock().unwrap().take() else { return };
    let form = UI.with_borrow(|u| u.form.as_ref().map(|f| (f.window, f.connect, f.code)));
    if let Some((_, b, _)) = form {
        let _ = unsafe { EnableWindow(b, true) };
    }
    match r {
        Ok(()) => {
            said("");
            if let Some((_, _, code)) = form {
                set_text(code, "");
            }
            tray(NIM_MODIFY, Some(t("Connected. This icon shows when an app works here.", "تم الاتصال. تُظهر هذه الأيقونة متى يعمل تطبيق هنا.")));
        }
        Err(Trouble::Certificate(p)) => {
            let shown: String = p.as_bytes().chunks(2).map(|c| String::from_utf8_lossy(c).to_uppercase()).collect::<Vec<_>>().join(":");
            let q = wide(&format!(
                "{}\n\n{shown}\n\n{}",
                t(
                    "The hub uses a certificate of its own. The dashboard shows its fingerprint beside the pairing code:",
                    "يستخدم الخادم شهادة خاصة به. تعرض لوحة التحكم بصمتها بجانب رمز الربط:"
                ),
                t(
                    "Is it exactly the same there? If not, somebody may be between you and the hub.",
                    "هل هي نفسها تمامًا هناك؟ إن لم تكن كذلك فقد يكون هناك من يتوسط بينك وبين الخادم."
                )
            ));
            let yes =
                unsafe { MessageBoxW(form.map(|f| f.0), PCWSTR(q.as_ptr()), w!("HK Computer Use Agent"), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) } == IDYES;
            if yes {
                let (hub, code) = TRIED.with_borrow(Clone::clone);
                connect(hub, code, p);
            } else {
                said(t("Not connected.", "غير متصل."));
            }
        }
        Err(e) => said(&e.to_string()),
    }
}

unsafe extern "system" fn form(w: HWND, m: u32, wp: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        match m {
            WM_COMMAND => {
                match wp.0 & 0xFFFF {
                    CONNECT => {
                        if let Some((hub, code)) = save_form() {
                            let c = SHARED.config.load();
                            if !code.is_empty() {
                                connect(hub, code, String::new());
                            } else if c.paired() && c.hub == hub {
                                said("");
                            } else {
                                said(t(
                                    "Enter the pairing code. The dashboard makes one under Computer Use Manager, Add computer.",
                                    "أدخل رمز الربط. تنشئه لوحة التحكم من مدير استخدام الكمبيوتر، إضافة كمبيوتر.",
                                ));
                            }
                        }
                    }
                    SAVE => {
                        if save_form().is_some() {
                            said(t("Saved.", "تم الحفظ."));
                        }
                    }
                    FORGET => {
                        let q = wide(t(
                            "Disconnect this computer from the hub? It has to be paired again afterwards.",
                            "هل تريد فصل هذا الكمبيوتر عن الخادم؟ يجب ربطه من جديد بعد ذلك.",
                        ));
                        if MessageBoxW(Some(w), PCWSTR(q.as_ptr()), w!("HK Computer Use Agent"), MB_YESNO | MB_ICONQUESTION) == IDYES {
                            let mut c = Config::clone(&SHARED.config.load());
                            c.set_token(None);
                            let _ = c.save();
                            net::wish(Wish::Again);
                            said(t("Not connected.", "غير متصل."));
                        }
                    }
                    UNLOCK => change_unlock(w),
                    SIGN_IN => accounts(w),
                    CHAT => chat::open(),
                    MODELS => chat::open_models(),
                    // The Escape key.
                    2 => drop(DestroyWindow(w)),
                    _ => {}
                }
                LRESULT(0)
            }
            WM_CTLCOLORSTATIC => {
                let dc = HDC(wp.0 as *mut _);
                SetBkMode(dc, TRANSPARENT);
                LRESULT(GetSysColorBrush(COLOR_WINDOW).0 as isize)
            }
            WM_DPICHANGED => LRESULT(0),
            WM_DESTROY => {
                if let Some(f) = UI.with_borrow_mut(|u| u.form.take()) {
                    let _ = DeleteObject(f.font.into());
                }
                UI.with_borrow_mut(|u| u.said.clear());
                LRESULT(0)
            }
            _ => DefWindowProcW(w, m, wp, l),
        }
    }
}
