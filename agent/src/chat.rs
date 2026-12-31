//! The windows of the chat: the conversation, and the settings of the AI models.
use crate::{
    ai::{self, Kind},
    brain::{self, Ask, Order, Store},
    ears::arabic,
    ui::{self, arabic_ui, instance, set_text, t, text_of},
    voice,
    win::{self, wide},
};
use std::{
    cell::RefCell,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicIsize, Ordering::SeqCst},
    },
};
use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::*,
        System::LibraryLoader::LoadLibraryW,
        UI::{
            Controls::{BST_CHECKED, BST_UNCHECKED, EM_REPLACESEL, EM_SETCUEBANNER, EM_SETSEL, RichEdit::*},
            HiDpi::GetDpiForSystem,
            Input::KeyboardAndMouse::{EnableWindow, SetFocus},
            Shell::ShellExecuteW,
            WindowsAndMessaging::*,
        },
    },
    core::{PCWSTR, w},
};

/// What the chat shows. Any thread may send it.
pub enum Show {
    /// What the person said aloud.
    Person(String),
    /// The next piece of the answer.
    Text(String),
    End,
    Step(String),
    Error(String),
    State(String),
    Busy(bool),
    /// Talking began or ended.
    Voice,
}
enum News {
    Models(Result<Vec<(String, String)>, String>),
    Signed(Result<String, String>),
    Out(bool),
}
static SHOWN: Mutex<Vec<Show>> = Mutex::new(vec![]);
static NEWS: Mutex<Vec<News>> = Mutex::new(vec![]);
static CHAT: AtomicIsize = AtomicIsize::new(0);
static MODELS: AtomicIsize = AtomicIsize::new(0);
static SIGNING: AtomicBool = AtomicBool::new(false);
const UPDATE: u32 = WM_APP + 20;
const EM_SETMARGINS: u32 = 0xD3;

fn window(of: &AtomicIsize) -> Option<HWND> {
    Some(HWND(of.load(SeqCst) as *mut _)).filter(|w| !w.is_invalid())
}
fn wake(of: &AtomicIsize) {
    if let Some(w) = window(of) {
        let _ = unsafe { PostMessageW(Some(w), UPDATE, WPARAM(0), LPARAM(0)) };
    }
}
pub fn show(s: Show) {
    SHOWN.lock().unwrap().push(s);
    wake(&CHAT);
}
fn news(n: News) {
    NEWS.lock().unwrap().push(n);
    wake(&MODELS);
}
/// Opens an address in the person's own browser.
pub fn browse(url: &str) {
    let u = wide(url);
    unsafe { ShellExecuteW(None, w!("open"), PCWSTR(u.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
}

// ---- out of the way of the work ----

/// Whether the chat stays above all other windows.
pub fn on_top(on: bool) {
    if let Some(w) = window(&CHAT) {
        let place = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
        let _ = unsafe { SetWindowPos(w, Some(place), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
    }
}
/// Moves the chat when it covers a place that is about to be clicked. Called by the thread that works.
pub fn clear(x: i32, y: i32) {
    let Some(w) = window(&CHAT) else { return };
    let over = || unsafe {
        let mut r = RECT::default();
        (win::root(WindowFromPoint(POINT { x, y })) == w && GetWindowRect(w, &mut r).is_ok()).then_some(r)
    };
    let Some(r) = over() else { return };
    unsafe {
        let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST), &mut m);
        let to = if x > i32::midpoint(m.rcWork.left, m.rcWork.right) { m.rcWork.left } else { m.rcWork.right - (r.right - r.left) };
        let _ = SetWindowPos(w, None, to, r.top, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        if over().is_some() {
            let _ = ShowWindow(w, SW_SHOWMINNOACTIVE);
        }
    }
}
/// Gives the front to the window behind the chat, because the work is never about the chat itself.
pub fn step_aside() {
    if win::front().is_none_or(|f| !ui::ours(f)) {
        return;
    }
    if let Some(w) = brain::behind() {
        let _ = unsafe { SetForegroundWindow(w) };
        for _ in 0..40 {
            if win::front().is_some_and(|f| !ui::ours(f)) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}

// ---- parts of windows ----

fn scaled(n: i32) -> i32 {
    n * unsafe { GetDpiForSystem() } as i32 / 96
}
fn font(bold: bool) -> HFONT {
    let weight = if bold { 600 } else { 400 };
    unsafe {
        CreateFontW(-scaled(13), 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI"))
    }
}
fn part(parent: HWND, f: HFONT, class: PCWSTR, text: &str, style: WINDOW_STYLE, [x, y, cx, cy]: [i32; 4], id: usize) -> HWND {
    let text = wide(text);
    let edge = if style.0 & EDGE != 0 { WS_EX_CLIENTEDGE } else { WINDOW_EX_STYLE::default() };
    unsafe {
        let p = CreateWindowExW(
            edge,
            class,
            PCWSTR(text.as_ptr()),
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style.0 & !EDGE),
            scaled(x),
            scaled(y),
            scaled(cx),
            scaled(cy),
            Some(parent),
            Some(HMENU(id as *mut _)),
            Some(instance()),
            None,
        )
        .unwrap_or_default();
        SendMessageW(p, WM_SETFONT, Some(WPARAM(f.0 as usize)), Some(LPARAM(1)));
        p
    }
}
/// Stands for a sunken border. Child windows never have this style themselves.
const EDGE: u32 = WS_POPUP.0;
const TAB: u32 = WS_TABSTOP.0;
fn style(s: u32) -> WINDOW_STYLE {
    WINDOW_STYLE(s)
}
fn make(class: PCWSTR, title: &str, f: WNDPROC, extra: WINDOW_STYLE, cx: i32, cy: i32, corner: bool) -> Option<HWND> {
    unsafe {
        let icon = LoadIconW(Some(instance()), PCWSTR(std::ptr::dangling::<u16>())).or_else(|_| LoadIconW(None, IDI_APPLICATION)).unwrap_or_default();
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: f,
            hInstance: instance(),
            lpszClassName: class,
            hIcon: icon,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: GetSysColorBrush(COLOR_WINDOW),
            ..Default::default()
        });
        let s = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN | extra;
        let rtl = if arabic_ui() { WS_EX_LAYOUTRTL } else { WINDOW_EX_STYLE::default() };
        let mut r = RECT { left: 0, top: 0, right: scaled(cx), bottom: scaled(cy) };
        let _ = AdjustWindowRectEx(&mut r, s, false, rtl);
        let mut area = RECT::default();
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&raw mut area).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        let (cx, cy) = (r.right - r.left, (r.bottom - r.top).min(area.bottom - area.top));
        let (x, y) = if corner {
            (area.right - cx - scaled(12), area.bottom - cy - scaled(12))
        } else {
            (i32::midpoint(area.left, area.right) - cx / 2, i32::midpoint(area.top, area.bottom) - cy / 2)
        };
        let title = wide(title);
        CreateWindowExW(rtl, class, PCWSTR(title.as_ptr()), s, x.max(area.left), y.max(area.top), cx, cy, None, None, Some(instance()), None).ok()
    }
}
fn front(w: HWND) {
    unsafe {
        let _ = ShowWindow(w, if win::minimized(w) { SW_RESTORE } else { SW_SHOW });
        let _ = SetForegroundWindow(w);
    }
}
/// Tab, Enter and Escape in these windows.
pub fn keys(m: &MSG) -> bool {
    [&CHAT, &MODELS].into_iter().filter_map(window).any(|w| unsafe { IsDialogMessageW(w, m) }.as_bool())
}
fn background(m: u32, wp: WPARAM) -> Option<LRESULT> {
    (m == WM_CTLCOLORSTATIC).then(|| unsafe {
        SetBkMode(HDC(wp.0 as *mut _), TRANSPARENT);
        LRESULT(GetSysColorBrush(COLOR_WINDOW).0 as isize)
    })
}

// ---- the conversation ----

const SEND: usize = 1;
const ESCAPE: usize = 2;
const TALK: usize = 201;
const FRESH: usize = 202;
const PICK: usize = 203;

#[derive(Clone, Copy)]
struct Chat {
    window: HWND,
    log: HWND,
    input: HWND,
    send: HWND,
    talk: HWND,
    fresh: HWND,
    pick: HWND,
    state: HWND,
}
thread_local! {
    static OPEN: RefCell<Option<Chat>> = const { RefCell::new(None) };
    /// The answer that is being written, as far as it is there.
    static ANSWER: RefCell<String> = const { RefCell::new(String::new()) };
}

pub fn open() {
    if OPEN.with_borrow(Option::is_none) {
        create();
    }
    let Some(c) = OPEN.with_borrow(|c| *c) else { return };
    front(c.window);
    let _ = unsafe { SetFocus(Some(c.input)) };
    if !brain::ready() {
        open_models();
    }
}
fn create() {
    // The text field for the conversation comes from this library.
    if unsafe { LoadLibraryW(w!("Msftedit.dll")) }.is_err() {
        return;
    }
    let title = t("Chat with this computer", "المحادثة مع هذا الكمبيوتر");
    let Some(window) = make(w!("HKCUA-chat"), title, Some(chat), WS_THICKFRAME, 400, 560, true) else { return };
    let f = font(false);
    let p = |class, text, s, id| part(window, f, class, text, style(s), [0; 4], id);
    let (edit, button) = (w!("EDIT"), w!("BUTTON"));
    let log_style = (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32 | WS_VSCROLL.0 | TAB;
    let c = Chat {
        window,
        log: p(w!("RICHEDIT50W"), "", log_style, 0),
        // Screen readers take the text before a field as its name.
        state: p(w!("STATIC"), idle(), 0, 0),
        input: p(edit, "", (ES_MULTILINE | ES_AUTOVSCROLL) as u32 | WS_VSCROLL.0 | TAB | EDGE, 0),
        send: p(button, t("Send", "إرسال"), BS_DEFPUSHBUTTON as u32 | TAB, SEND),
        talk: p(button, "", BS_PUSHBUTTON as u32 | TAB, TALK),
        fresh: p(button, t("New chat", "محادثة جديدة"), BS_PUSHBUTTON as u32 | TAB, FRESH),
        pick: p(button, t("AI models…", "النماذج…"), BS_PUSHBUTTON as u32 | TAB, PICK),
    };
    OPEN.set(Some(c));
    CHAT.store(window.0 as isize, SeqCst);
    let margin = scaled(10) as isize;
    unsafe { SendMessageW(c.log, EM_SETMARGINS, Some(WPARAM((EC_LEFTMARGIN | EC_RIGHTMARGIN) as usize)), Some(LPARAM(margin << 16 | margin))) };
    arrange(&c);
    hello();
    buttons();
}
fn idle() -> &'static str {
    t("Your message", "رسالتك")
}
fn hello() {
    let what = t("Say what you want done on this computer, by typing or by talking.", "قل ما تريد فعله على هذا الكمبيوتر، كتابةً أو بالكلام.");
    let stop = if ui::hotkey() { t("Ctrl+Alt+F12 stops everything at once.", "يوقف Ctrl+Alt+F12 كل شيء فورًا.") } else { "" };
    write(format!("{what} {stop}").trim(), Look::Step);
}
fn arrange(c: &Chat) {
    let mut r = RECT::default();
    let _ = unsafe { GetClientRect(c.window, &mut r) };
    let s = scaled;
    let (w, h) = (r.right, r.bottom);
    let put = |p: HWND, x: i32, y: i32, cx: i32, cy: i32| {
        let _ = unsafe { MoveWindow(p, x, y, cx.max(1), cy.max(1), true) };
    };
    let (gap, line, box_h) = (s(10), s(30), s(64));
    let low = h - gap - line;
    put(c.log, 0, 0, w, low - 2 * gap - box_h - s(24));
    put(c.state, gap, low - gap - box_h - s(22), w - 2 * gap, s(20));
    put(c.input, gap, low - gap - box_h, w - 2 * gap, box_h);
    let each = (w - 5 * gap) / 4;
    for (i, b) in [c.send, c.talk, c.fresh, c.pick].into_iter().enumerate() {
        put(b, gap + i as i32 * (each + gap), low, each, line);
    }
}
fn buttons() {
    let Some(c) = OPEN.with_borrow(|c| *c) else { return };
    set_text(c.send, if brain::busy() { t("Stop", "إيقاف") } else { t("Send", "إرسال") });
    set_text(c.talk, if voice::on() { t("End talking", "إنهاء الكلام") } else { t("Talk", "تكلّم") });
}

#[derive(Clone, Copy, PartialEq)]
enum Look {
    Name,
    Plain,
    Step,
    Error,
}
/// Adds text at the end, in the direction of its language.
fn append(text: &str, look: Look, rtl: bool) {
    let Some(c) = OPEN.with_borrow(|c| *c) else { return };
    let send = |m: u32, wp: usize, l: isize| unsafe { SendMessageW(c.log, m, Some(WPARAM(wp)), Some(LPARAM(l))) };
    send(EM_SETSEL, usize::MAX, -1);
    let color = match look {
        Look::Name => 0x00_B4_5A_1E,
        Look::Plain => 0x00_20_20_20,
        Look::Step => 0x00_70_70_70,
        Look::Error => 0x00_20_20_B0,
    };
    let mut f = CHARFORMATW {
        cbSize: size_of::<CHARFORMATW>() as u32,
        dwMask: CFM_COLOR | CFM_BOLD | CFM_FACE | CFM_SIZE,
        crTextColor: COLORREF(color),
        // Twentieths of a point.
        yHeight: if look == Look::Step { 180 } else { 210 },
        ..Default::default()
    };
    if look == Look::Name {
        f.dwEffects = CFE_BOLD;
    }
    for (to, from) in f.szFaceName.iter_mut().zip("Segoe UI".encode_utf16()) {
        *to = from;
    }
    send(EM_SETCHARFORMAT, SCF_SELECTION as usize, &raw const f as isize);
    let s = wide(&text.replace("\r\n", "\n"));
    send(EM_REPLACESEL, 0, s.as_ptr() as isize);
    let mut p = PARAFORMAT { cbSize: size_of::<PARAFORMAT>() as u32, dwMask: PFM_RTLPARA | PFM_ALIGNMENT, ..Default::default() };
    p.wAlignment = PFA_LEFT;
    if rtl {
        p.Anonymous.wEffects = (PFM_RTLPARA.0 >> 16) as u16;
        p.wAlignment = PFA_RIGHT;
    }
    send(EM_SETPARAFORMAT, 0, &raw const p as isize);
    send(WM_VSCROLL, SB_BOTTOM.0 as usize, 0);
}
/// A paragraph of its own.
fn write(text: &str, look: Look) {
    append("\n", Look::Step, false);
    append(text, look, arabic(text));
}
fn person(text: &str) {
    write(t("You", "أنت"), Look::Name);
    append("\n", Look::Plain, false);
    append(text, Look::Plain, arabic(text));
}
fn update() {
    let all = std::mem::take(&mut *SHOWN.lock().unwrap());
    let Some(c) = OPEN.with_borrow(|c| *c) else { return };
    for s in all {
        match s {
            Show::Person(p) => person(&p),
            Show::Text(x) => {
                let (first, rtl) = ANSWER.with_borrow_mut(|a| {
                    let first = a.is_empty();
                    a.push_str(&x);
                    (first, arabic(a))
                });
                if first {
                    write(t("Agent", "الوكيل"), Look::Name);
                    append("\n", Look::Plain, false);
                }
                append(if first { x.trim_start() } else { &x }, Look::Plain, rtl);
            }
            Show::End => ANSWER.with_borrow_mut(String::clear),
            Show::Step(x) => write(&x, Look::Step),
            Show::Error(x) => write(&x, Look::Error),
            Show::State(x) => set_text(c.state, if x.is_empty() { idle() } else { &x }),
            Show::Voice => buttons(),
            Show::Busy(on) => {
                // While it works the chat stays in sight for the person, and out of the pictures for the model.
                unsafe {
                    let _ = SetWindowDisplayAffinity(c.window, if on { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE });
                }
                on_top(on);
                if !on {
                    set_text(c.state, idle());
                }
                buttons();
            }
        }
    }
}

fn say(c: &Chat) {
    let mut b = vec![0u16; unsafe { GetWindowTextLengthW(c.input) } as usize + 1];
    let n = unsafe { GetWindowTextW(c.input, &mut b) } as usize;
    let text = String::from_utf16_lossy(&b[..n]).trim().replace("\r\n", "\n");
    // Somebody who writes while it works wants something else now.
    if brain::busy() {
        brain::stop();
    }
    if text.is_empty() {
        return;
    }
    if !brain::ready() {
        open_models();
        return;
    }
    set_text(c.input, "");
    person(&text);
    brain::order(Order::Say { text, back: None });
}

unsafe extern "system" fn chat(w: HWND, m: u32, wp: WPARAM, l: LPARAM) -> LRESULT {
    let open = OPEN.try_with(|c| c.try_borrow().ok().and_then(|c| *c)).ok().flatten();
    match (m, open) {
        (UPDATE, _) => update(),
        (WM_SIZE, Some(c)) => arrange(&c),
        (WM_COMMAND, Some(c)) => match wp.0 & 0xFFFF {
            SEND => say(&c),
            ESCAPE if brain::busy() => brain::stop(),
            TALK if voice::on() => voice::end(),
            TALK if brain::ready() => voice::begin(),
            TALK | PICK => open_models(),
            FRESH => {
                brain::stop();
                voice::end();
                brain::order(Order::New);
                set_text(c.log, "");
                hello();
            }
            _ => {}
        },
        (WM_GETMINMAXINFO, _) => {
            let i = l.0 as *mut MINMAXINFO;
            if let Some(i) = unsafe { i.as_mut() } {
                i.ptMinTrackSize = POINT { x: scaled(380), y: scaled(320) };
            }
        }
        // The conversation stays until somebody begins a new one. Nobody listens to a closed window.
        (WM_CLOSE, _) => {
            voice::end();
            let _ = unsafe { ShowWindow(w, SW_HIDE) };
        }
        _ => return background(m, wp).unwrap_or_else(|| unsafe { DefWindowProcW(w, m, wp, l) }),
    }
    LRESULT(0)
}

// ---- the settings of the AI models ----

const KIND: usize = 301;
const SIGN: usize = 302;
const LOAD: usize = 303;
const SAVE: usize = 304;
const START: usize = 305;
const DROP: usize = 306;

#[derive(Clone)]
struct Form {
    window: HWND,
    kind: HWND,
    /// Label, field and button of the key, shown for all but the plan.
    key: [HWND; 3],
    /// Text and button of the sign-in, shown for the plan.
    plan: [HWND; 2],
    address: [HWND; 2],
    model: HWND,
    ask: HWND,
    aloud: HWND,
    status: HWND,
    /// What is chosen but not saved yet.
    draft: Store,
    shown: Kind,
}
thread_local! {
    static FORM: RefCell<Option<Form>> = const { RefCell::new(None) };
}
fn form() -> Option<Form> {
    FORM.with_borrow(Clone::clone)
}
fn choose(w: HWND, all: &[&str], at: usize) {
    unsafe {
        for a in all {
            let a = wide(a);
            SendMessageW(w, CB_ADDSTRING, None, Some(LPARAM(a.as_ptr() as isize)));
        }
        SendMessageW(w, CB_SETCURSEL, Some(WPARAM(at)), None);
    }
}
fn chosen(w: HWND) -> usize {
    unsafe { SendMessageW(w, CB_GETCURSEL, None, None) }.0.max(0) as usize
}

pub fn open_models() {
    if let Some(f) = form() {
        front(f.window);
        return;
    }
    let title = t("AI models", "نماذج الذكاء الاصطناعي");
    let Some(window) = make(w!("HKCUA-models"), title, Some(models), WINDOW_STYLE::default(), 460, 480, false) else { return };
    let f = font(false);
    let p = |class, text: &str, s: u32, at: [i32; 4], id| part(window, f, class, text, style(s), at, id);
    let (label, edit, button, combo) = (w!("STATIC"), w!("EDIT"), w!("BUTTON"), w!("COMBOBOX"));
    let list = CBS_DROPDOWNLIST as u32 | WS_VSCROLL.0 | TAB;
    let line = ES_AUTOHSCROLL as u32 | TAB | EDGE;
    let push = BS_PUSHBUTTON as u32 | TAB;
    let draft = brain::store();

    p(label, t("The chat uses", "تستخدم المحادثة"), 0, [20, 14, 420, 18], 0);
    let kind = p(combo, "", list, [20, 34, 420, 200], KIND);
    let names = [
        t("ChatGPT with my subscription", "ChatGPT باشتراكي"),
        t("OpenAI with an API key", "OpenAI بمفتاح API"),
        t("Google Gemini with an API key", "Google Gemini بمفتاح API"),
        t("My own provider (OpenAI-compatible)", "مزوّد خاص بي (متوافق مع OpenAI)"),
    ];
    let at = Kind::ALL.iter().position(|k| *k == draft.kind).unwrap_or(0);
    choose(kind, &names, at);
    let plan = [p(label, "", 0, [20, 80, 250, 54], 0), p(button, "", push, [280, 76, 160, 32], SIGN)];
    let address = [
        p(label, t("Address, such as https://api.example.com/v1", "العنوان، مثل https://api.example.com/v1"), 0, [20, 72, 420, 18], 0),
        p(edit, "", line, [20, 92, 420, 26], 0),
    ];
    let key = [
        p(label, "", 0, [20, 128, 420, 18], 0),
        p(edit, "", line | ES_PASSWORD as u32, [20, 148, 310, 26], 0),
        p(button, t("Remove", "إزالة"), push, [340, 147, 100, 28], DROP),
    ];
    p(label, t("Model", "النموذج"), 0, [20, 186, 420, 18], 0);
    let model = p(combo, "", CBS_DROPDOWN as u32 | CBS_AUTOHSCROLL as u32 | WS_VSCROLL.0 | TAB, [20, 206, 310, 300], 0);
    p(button, t("Show all", "عرض الكل"), push, [340, 205, 100, 28], LOAD);
    p(label, t("Ask me at the computer before", "اسألني على الكمبيوتر قبل"), 0, [20, 246, 420, 18], 0);
    let ask = p(combo, "", list, [20, 266, 420, 200], 0);
    let asks = [
        t("nothing", "لا شيء"),
        t("sensitive actions (clipboard, scripts in pages, ending programs)", "الإجراءات الحساسة (الحافظة، نصوص الصفحات، إنهاء البرامج)"),
        t("everything it does", "كل ما يفعله"),
    ];
    choose(ask, &asks, draft.ask as usize);
    let aloud = p(button, t("When I talk, read the answers aloud", "عندما أتكلم، اقرأ الإجابات بصوت عالٍ"), BS_AUTOCHECKBOX as u32 | TAB, [20, 306, 420, 22], 0);
    unsafe { SendMessageW(aloud, BM_SETCHECK, Some(WPARAM(if draft.aloud { BST_CHECKED } else { BST_UNCHECKED }.0 as usize)), None) };
    let status = p(label, "", 0, [20, 340, 420, 84], 0);
    p(button, t("Save", "حفظ"), BS_DEFPUSHBUTTON as u32 | TAB, [20, 434, 130, 32], SAVE);
    p(button, t("Open the chat", "فتح المحادثة"), push, [160, 434, 150, 32], START);
    let shown = draft.kind;
    FORM.set(Some(Form { window, kind, key, plan, address, model, ask, aloud, status, draft, shown }));
    MODELS.store(window.0 as isize, SeqCst);
    fill();
    tell(t(
        "Your messages, and what the AI model needs to see on this screen, go from this computer straight to the provider you choose. Keys are kept encrypted on this computer.",
        "تذهب رسائلك وما يحتاج النموذج إلى رؤيته على هذه الشاشة مباشرةً من هذا الكمبيوتر إلى المزوّد الذي تختاره. تُحفظ المفاتيح مشفّرة على هذا الكمبيوتر.",
    ));
    front(window);
}
fn tell(s: &str) {
    if let Some(f) = form() {
        set_text(f.status, s);
    }
}
/// Shows the fields for the chosen provider.
fn fill() {
    let Some(f) = form() else { return };
    let k = f.shown;
    let see = |all: &[HWND], on: bool| {
        for w in all {
            let _ = unsafe { ShowWindow(*w, if on { SW_SHOW } else { SW_HIDE }) };
        }
    };
    see(&f.plan, k == Kind::Chatgpt);
    see(&f.address, k == Kind::Custom);
    see(&f.key, k != Kind::Chatgpt);
    let has = f.draft.has_key(k);
    let _ = unsafe { EnableWindow(f.key[2], has) };
    set_text(f.key[1], "");
    let hint = wide(if has { t("Saved. Type to replace it", "محفوظ. اكتب لاستبداله") } else { "" });
    unsafe { SendMessageW(f.key[1], EM_SETCUEBANNER, Some(WPARAM(1)), Some(LPARAM(hint.as_ptr() as isize))) };
    set_text(
        f.key[0],
        match k {
            Kind::Openai => t("API key from platform.openai.com", "مفتاح API من platform.openai.com"),
            Kind::Gemini => t("API key from aistudio.google.com", "مفتاح API من aistudio.google.com"),
            _ => t("API key, if the provider needs one", "مفتاح API إن كان المزوّد يحتاجه"),
        },
    );
    set_text(f.address[1], &f.draft.address);
    unsafe { SendMessageW(f.model, CB_RESETCONTENT, None, None) };
    set_text(f.model, f.draft.model(k));
    account_line(&f);
}
fn account_line(f: &Form) {
    let a = brain::store().account();
    let signing = SIGNING.load(SeqCst);
    let (text, action) = if signing {
        (t("Finish the sign-in in your browser.", "أكمل تسجيل الدخول في المتصفح.").to_string(), t("Cancel", "إلغاء"))
    } else if a.signed_in() {
        (format!("{}\n{}", t("Signed in as", "تم تسجيل الدخول باسم"), a.email), t("Sign out", "تسجيل الخروج"))
    } else {
        (
            t(
                "You sign in at OpenAI in your browser. The work counts against the limits of your plan.",
                "تسجّل الدخول لدى OpenAI في المتصفح. يُحسب العمل من حدود اشتراكك.",
            )
            .into(),
            t("Sign in…", "تسجيل الدخول…"),
        )
    };
    set_text(f.plan[0], &text);
    set_text(f.plan[1], action);
}
/// Takes over what was typed.
fn collect() {
    FORM.with_borrow_mut(|f| {
        let Some(f) = f else { return };
        let k = f.shown;
        let key = text_of(f.key[1]);
        if !key.is_empty() {
            f.draft.set_key(k, &key);
        }
        if k == Kind::Custom {
            f.draft.address = text_of(f.address[1]);
        }
        let m = text_of(f.model);
        // The list shows names beside the ids of a plan.
        f.draft.models.insert(k, m.split("  ·  ").next().unwrap_or_default().trim().into());
        f.draft.ask = [Ask::Never, Ask::Sensitive, Ask::Always][chosen(f.ask).min(2)];
        f.draft.aloud = unsafe { SendMessageW(f.aloud, BM_GETCHECK, None, None) }.0 == BST_CHECKED.0 as isize;
    });
}
/// Asks the provider for its models, which also shows whether key and address work.
fn load(s: Store) {
    tell(t("Asking the provider…", "يسأل المزوّد…"));
    std::thread::spawn(move || {
        let r = brain::setup(&s).and_then(|s| ai::models(&s));
        news(News::Models(r.map_err(|e| e.to_string())));
    });
}
fn save() -> bool {
    collect();
    let Some(f) = form() else { return false };
    let mut d = f.draft;
    d.kind = f.shown;
    if d.kind == Kind::Custom {
        match ai::address_of(&d.address) {
            Ok(a) => d.address = a,
            Err(e) => {
                tell(&e.to_string());
                return false;
            }
        }
    }
    let typed = !text_of(f.key[1]).is_empty();
    if typed && !d.has_key(d.kind) {
        tell(t("Windows could not protect the key, so it was not saved.", "تعذّر على ويندوز حماية المفتاح، لذلك لم يُحفظ."));
        return false;
    }
    let new = d.clone();
    // The sign-in is not part of this form, and may have been renewed in the meantime.
    if let Err(e) = brain::change(|s| s.take_form(new)) {
        tell(&format!("{} {e}", t("The settings could not be saved.", "تعذّر حفظ الإعدادات.")));
        return false;
    }
    FORM.with_borrow_mut(|f| f.as_mut().map(|f| f.draft = d));
    fill();
    true
}

fn heard() {
    for n in std::mem::take(&mut *NEWS.lock().unwrap()) {
        let Some(f) = form() else { return };
        match n {
            News::Models(Ok(all)) => {
                let now = text_of(f.model);
                unsafe { SendMessageW(f.model, CB_RESETCONTENT, None, None) };
                let line = |m: &(String, String)| if m.1.is_empty() || m.1 == m.0 { m.0.clone() } else { format!("{}  ·  {}", m.0, m.1) };
                for m in &all {
                    let s = wide(&line(m));
                    unsafe { SendMessageW(f.model, CB_ADDSTRING, None, Some(LPARAM(s.as_ptr() as isize))) };
                }
                let known = all.iter().find(|m| m.0 == now || line(m) == now);
                match (known, all.first()) {
                    (Some(m), _) => set_text(f.model, &line(m)),
                    (None, Some(m)) if now.is_empty() => set_text(f.model, &line(m)),
                    _ => set_text(f.model, &now),
                }
                tell(&if known.is_none() && !now.is_empty() && !all.is_empty() {
                    format!("{} {}", t("The provider answers, but its list does not have this model:", "المزوّد يجيب، لكن قائمته لا تحتوي هذا النموذج:"), now)
                } else {
                    format!("{} {}", t("It works. Models to choose from:", "يعمل. عدد النماذج المتاحة:"), all.len())
                });
            }
            News::Models(Err(e)) => tell(&e),
            News::Signed(r) => {
                account_line(&f);
                match r {
                    Ok(who) => {
                        tell(&format!("{} {who}", t("Signed in as", "تم تسجيل الدخول باسم")));
                        front(f.window);
                        if f.shown == Kind::Chatgpt && save() {
                            load(brain::store());
                        }
                    }
                    Err(e) => tell(&e),
                }
            }
            News::Out(told) => {
                account_line(&f);
                tell(if told {
                    t("Signed out.", "تم تسجيل الخروج.")
                } else {
                    t(
                        "Signed out on this computer. OpenAI could not be told, so also remove this app in the settings of ChatGPT.",
                        "تم تسجيل الخروج من هذا الكمبيوتر. تعذّر إبلاغ OpenAI، لذا أزل هذا التطبيق أيضًا من إعدادات ChatGPT.",
                    )
                });
            }
        }
    }
}
fn sign() {
    let Some(f) = form() else { return };
    if SIGNING.swap(false, SeqCst) {
        // The thread that waits notices it.
        return;
    }
    if brain::store().account().signed_in() {
        std::thread::spawn(|| news(News::Out(brain::sign_out())));
        return;
    }
    SIGNING.store(true, SeqCst);
    account_line(&f);
    std::thread::spawn(|| {
        let r = brain::sign_in(&|| SIGNING.load(SeqCst));
        SIGNING.store(false, SeqCst);
        news(News::Signed(r.map_err(|e| e.to_string())));
    });
}

unsafe extern "system" fn models(w: HWND, m: u32, wp: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        UPDATE => heard(),
        WM_COMMAND => match (wp.0 & 0xFFFF, wp.0 >> 16) {
            (KIND, n) if n == CBN_SELCHANGE as usize => {
                collect();
                FORM.with_borrow_mut(|f| {
                    if let Some(f) = f {
                        f.shown = Kind::ALL[chosen(f.kind).min(3)];
                    }
                });
                fill();
            }
            (SIGN, _) => sign(),
            (LOAD, _) => {
                collect();
                if let Some(f) = form() {
                    let mut d = f.draft;
                    d.kind = f.shown;
                    load(d);
                }
            }
            (DROP, _) => {
                FORM.with_borrow_mut(|f| {
                    if let Some(f) = f {
                        f.draft.set_key(f.shown, "");
                    }
                });
                fill();
                tell(t("Choose Save to forget the key.", "اختر حفظ لنسيان المفتاح."));
            }
            // Enter is 1.
            (SAVE | 1, _) => {
                if save() {
                    let s = brain::store();
                    if s.ready() {
                        load(s);
                    } else {
                        tell(match s.kind {
                            Kind::Chatgpt => t("Saved. Now sign in with ChatGPT.", "تم الحفظ. سجّل الدخول الآن عبر ChatGPT."),
                            _ => t("Saved. The API key is missing.", "تم الحفظ. مفتاح API مفقود."),
                        });
                    }
                }
            }
            (START, _) => {
                if save() && brain::ready() {
                    let _ = unsafe { DestroyWindow(w) };
                    open();
                }
            }
            (ESCAPE, _) => drop(unsafe { DestroyWindow(w) }),
            _ => {}
        },
        WM_DESTROY => {
            SIGNING.store(false, SeqCst);
            MODELS.store(0, SeqCst);
            FORM.set(None);
        }
        _ => return background(m, wp).unwrap_or_else(|| unsafe { DefWindowProcW(w, m, wp, l) }),
    }
    LRESULT(0)
}
