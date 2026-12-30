//! Windows and the programs they belong to.
use crate::{
    shared::{Fail, Res, SHARED, fail},
    sys,
};
use std::path::Path;
use windows::{
    Win32::{
        Foundation::{CloseHandle, HWND, LPARAM, RECT, WPARAM},
        Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
        System::Threading::{
            AttachThreadInput, GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
            QueryFullProcessImageNameW, TerminateProcess,
        },
        UI::WindowsAndMessaging::*,
    },
    core::{BOOL, PWSTR},
};

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Shells, script hosts and system editors: with one of these an app could do anything on the computer.
const SHELLS: [&str; 24] = [
    "cmd.exe",
    "powershell.exe",
    "powershell_ise.exe",
    "pwsh.exe",
    "wt.exe",
    "windowsterminal.exe",
    "openconsole.exe",
    "conhost.exe",
    "wsl.exe",
    "wslhost.exe",
    "bash.exe",
    "ssh.exe",
    "regedit.exe",
    "reg.exe",
    "regsvr32.exe",
    "rundll32.exe",
    "mmc.exe",
    "msiexec.exe",
    "wscript.exe",
    "cscript.exe",
    "mshta.exe",
    "schtasks.exe",
    "taskmgr.exe",
    "msconfig.exe",
];
/// Files that Windows runs like programs.
const SCRIPTS: [&str; 16] = ["bat", "cmd", "ps1", "psm1", "vbs", "vbe", "js", "jse", "wsf", "wsh", "hta", "msi", "msp", "reg", "scr", "cpl"];

pub fn base(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_lowercase()
}
/// Whether a program may be started or controlled, by its file name.
pub fn permitted(program: &str) -> Res {
    let n = base(program);
    let p = SHARED.policy.load();
    let has = |l: &[String]| l.contains(&n);
    let ext = n.rsplit_once('.').map_or("", |x| x.1);
    if has(&p.blocked_apps) {
        return fail("blocked_app", format!("{n} is blocked on this computer by its rules."));
    }
    if !p.allow_shells && (SHELLS.contains(&n.as_str()) || SCRIPTS.contains(&ext)) {
        return fail(
            "blocked_app",
            format!("{n} can change the whole system, so it is not controlled. An administrator can allow shells for this computer in the hub."),
        );
    }
    if !p.allowed_apps.is_empty() && !has(&p.allowed_apps) {
        return fail("blocked_app", format!("{n} is not one of the programs that are allowed on this computer."));
    }
    Ok(())
}

pub fn text_of(w: HWND) -> String {
    let mut b = [0u16; 512];
    let n = unsafe { GetWindowTextW(w, &mut b) };
    String::from_utf16_lossy(&b[..n as usize])
}
pub fn title(w: HWND) -> String {
    text_of(w)
}
pub fn class(w: HWND) -> String {
    let mut b = [0u16; 256];
    let n = unsafe { GetClassNameW(w, &mut b) };
    String::from_utf16_lossy(&b[..n as usize])
}
pub fn pid(w: HWND) -> u32 {
    let mut p = 0;
    unsafe { GetWindowThreadProcessId(w, Some(&mut p)) };
    p
}
fn image(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut b = [0u16; 1024];
        let mut n = b.len() as u32;
        let r = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n);
        let _ = CloseHandle(h);
        r.ok().map(|()| String::from_utf16_lossy(&b[..n as usize]))
    }
}
/// The process of the program in a window. Store apps live in a window of another one.
pub fn owner(w: HWND) -> u32 {
    let p = pid(w);
    if class(w) != "ApplicationFrameWindow" {
        return p;
    }
    let mut inner = p;
    children(Some(w), |c| {
        let q = pid(c);
        if q != p {
            inner = q;
        }
        q == p
    });
    inner
}
/// File name of the program, in lower case.
pub fn program(w: HWND) -> String {
    image(owner(w)).map(|i| base(&i)).unwrap_or_default()
}

fn children(parent: Option<HWND>, mut f: impl FnMut(HWND) -> bool) {
    unsafe extern "system" fn each(w: HWND, p: LPARAM) -> BOOL {
        unsafe { (*(p.0 as *mut &mut dyn FnMut(HWND) -> bool))(w).into() }
    }
    let mut f: &mut dyn FnMut(HWND) -> bool = &mut f;
    let p = LPARAM(&raw mut f as isize);
    unsafe {
        // Ending early counts as an error for Windows.
        let _ = match parent {
            Some(w) => EnumChildWindows(Some(w), Some(each), p),
            None => EnumWindows(Some(each), p).is_ok().into(),
        };
    }
}
/// All visible windows of programs and their menus, the one on top first.
pub fn visible() -> Vec<HWND> {
    let mut v = vec![];
    children(None, |w| {
        let mut cloaked = 0u32;
        unsafe {
            let _ = DwmGetWindowAttribute(w, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
            if cloaked == 0 && IsWindowVisible(w).as_bool() && !crate::ui::ours(w) {
                v.push(w);
            }
        }
        true
    });
    v
}
/// Windows that a person would call one.
pub fn list() -> Vec<HWND> {
    let mut v = visible();
    v.retain(|w| {
        let style = unsafe { GetWindowLongPtrW(*w, GWL_EXSTYLE) } as u32;
        style & WS_EX_TOOLWINDOW.0 == 0 && !title(*w).is_empty() && !matches!(class(*w).as_str(), "Progman" | "WorkerW")
    });
    v
}
pub fn front() -> Option<HWND> {
    Some(unsafe { GetForegroundWindow() }).filter(|w| !w.is_invalid())
}
fn has(all: &str, part: &str) -> bool {
    all.to_lowercase().contains(&part.to_lowercase())
}
/// The best window with this in its title: the one in front, then an exact title, then the topmost.
pub fn by_title(t: &str) -> Option<HWND> {
    let all: Vec<HWND> = list().into_iter().filter(|w| has(&title(*w), t)).collect();
    let front = front();
    all.iter().find(|w| Some(**w) == front).or_else(|| all.iter().find(|w| title(**w).eq_ignore_ascii_case(t))).or(all.first()).copied()
}
pub fn exists(w: HWND) -> bool {
    unsafe { IsWindow(Some(w)) }.as_bool()
}
pub fn minimized(w: HWND) -> bool {
    unsafe { IsIconic(w) }.as_bool()
}
/// The visible part of a window, without the invisible border that Windows 11 adds.
pub fn area(w: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        if DwmGetWindowAttribute(w, DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut r).cast(), size_of::<RECT>() as u32).is_err() {
            let _ = GetWindowRect(w, &mut r);
        }
    }
    r
}

/// Refuses windows that an app may not control, or that Windows does not let us control.
pub fn check(w: HWND) -> Res {
    if crate::ui::ours(w) {
        return fail("blocked_app", "The agent's own windows are only for the person at the computer.");
    }
    let p = owner(w);
    let name = image(p).map(|i| base(&i)).unwrap_or_default();
    // The desktop and the taskbar belong to nobody's list.
    if !matches!(class(w).as_str(), "Shell_TrayWnd" | "Progman" | "WorkerW") || !SHARED.policy.load().blocked_apps.is_empty() {
        permitted(&name)?;
    }
    if *sys::ELEVATED {
        return Ok(());
    }
    let more = unsafe {
        match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, p) {
            Ok(h) => {
                let e = sys::elevated(h);
                let _ = CloseHandle(h);
                e != Some(false)
            }
            Err(_) => true,
        }
    };
    if more {
        return fail("elevated", format!("{name} runs with administrator rights. Windows does not let other programs control it."));
    }
    Ok(())
}

/// Brings a window to the front. Windows allows that only to a program that the user works with, so this asks in the
/// ways that Windows documents, and says when it was not enough.
pub fn focus(w: HWND) -> Res {
    check(w)?;
    unsafe {
        if minimized(w) {
            let _ = ShowWindowAsync(w, SW_RESTORE);
        }
        if front() == Some(w) {
            return Ok(());
        }
        // The Start menu and the search keep the front for themselves until they are closed.
        const OVER: [&str; 4] = ["searchhost.exe", "searchapp.exe", "startmenuexperiencehost.exe", "shellexperiencehost.exe"];
        if front().is_some_and(|f| OVER.contains(&program(f).as_str())) {
            use crate::input::{Event, send};
            send(&[Event::Key(0x1B, true), Event::Key(0x1B, false)], false)?;
        }
        let _ = SetForegroundWindow(w);
        if settled(w) {
            return Ok(());
        }
        // Sharing the input state with the thread in front gives the right to change the window in front.
        let me = GetCurrentThreadId();
        let other = front().map_or(0, |f| GetWindowThreadProcessId(f, None));
        if other != 0 && other != me && AttachThreadInput(me, other, true).as_bool() {
            let _ = BringWindowToTop(w);
            let _ = SetForegroundWindow(w);
            let _ = AttachThreadInput(me, other, false);
        }
        if settled(w) {
            return Ok(());
        }
        // A key press makes this program the last one with input. This one means nothing to any program.
        crate::input::tap_nothing();
        let _ = SetForegroundWindow(w);
    }
    if settled(w) { Ok(()) } else { fail("failed", format!("Windows did not bring \"{}\" to the front.", title(w))) }
}
/// A window counts as in front when one of its own dialogs is.
fn settled(w: HWND) -> bool {
    let end = std::time::Instant::now() + std::time::Duration::from_millis(400);
    loop {
        let b = SHARED.beat();
        if front().is_some_and(|f| f == w || root(f) == root(w)) {
            return true;
        }
        if std::time::Instant::now() >= end {
            return false;
        }
        SHARED.listen(b, std::time::Duration::from_millis(25));
    }
}
pub fn root(w: HWND) -> HWND {
    unsafe { GetAncestor(w, GA_ROOTOWNER) }
}

pub fn arrange(w: HWND, op: hkcua_protocol::WindowOp, to: [Option<i32>; 4]) -> Res {
    use hkcua_protocol::WindowOp as O;
    check(w)?;
    unsafe {
        match op {
            O::Minimize => drop(ShowWindowAsync(w, SW_MINIMIZE)),
            O::Maximize => drop(ShowWindowAsync(w, SW_MAXIMIZE)),
            O::Restore => drop(ShowWindowAsync(w, SW_RESTORE)),
            O::Close => PostMessageW(Some(w), WM_CLOSE, WPARAM(0), LPARAM(0))?,
            O::Move => {
                if IsZoomed(w).as_bool() || minimized(w) {
                    let _ = ShowWindow(w, SW_RESTORE);
                }
                // Positions are about what people see. The invisible border is added again here.
                let (seen, mut full) = (area(w), RECT::default());
                GetWindowRect(w, &mut full)?;
                let [x, y, cx, cy] = to;
                let (l, t) = (full.left - seen.left, full.top - seen.top);
                let (ew, eh) = ((full.right - full.left) - (seen.right - seen.left), (full.bottom - full.top) - (seen.bottom - seen.top));
                let x = x.map_or(full.left, |x| x + l);
                let y = y.map_or(full.top, |y| y + t);
                let cx = cx.map_or(full.right - full.left, |v| v.max(50) + ew);
                let cy = cy.map_or(full.bottom - full.top, |v| v.max(30) + eh);
                SetWindowPos(w, None, x, y, cx, cy, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS)?;
            }
        }
    }
    Ok(())
}

/// Windows of a program, by its file name or the title.
pub fn of_program(name: &str) -> Vec<HWND> {
    let n = exe_name(name);
    let all = list();
    let mine: Vec<HWND> = all.iter().filter(|w| program(**w) == n).copied().collect();
    if mine.is_empty() { all.into_iter().filter(|w| has(&title(*w), name)).collect() } else { mine }
}
pub fn exe_name(name: &str) -> String {
    let n = base(name.trim());
    if Path::new(&n).extension().is_some() { n } else { n + ".exe" }
}
/// Whether the program behind a window takes messages right now.
pub fn answers(w: HWND) -> bool {
    unsafe { SendMessageTimeoutW(w, WM_NULL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 50, None).0 != 0 }
}
pub fn kill(pid: u32) -> Res {
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE, false, pid)
            .map_err(|_| Fail { code: "elevated", message: "Windows does not let this program end the other one.".into() })?;
        let r = TerminateProcess(h, 1);
        let _ = CloseHandle(h);
        Ok(r?)
    }
}

/// One line about a window, for `computer_state`.
pub fn line(w: HWND) -> serde_json::Value {
    let r = area(w);
    let mut v = serde_json::json!({"title": title(w), "app": program(w), "area": [r.left, r.top, r.right - r.left, r.bottom - r.top]});
    if front() == Some(w) {
        v["front"] = true.into();
    }
    if minimized(w) {
        v["minimized"] = true.into();
        v.as_object_mut().unwrap().remove("area");
    }
    v
}
