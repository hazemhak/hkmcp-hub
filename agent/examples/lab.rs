//! A small program to test the agent with. Never shipped.
//!
//!   lab                  a window with one of each control
//!   lab nudge            moves the mouse and presses shift, as a person would
//!   lab hotkey           presses Ctrl+Alt+F12 and prints when, in microseconds since 1970
//!   lab speed            how long Windows itself takes for input, without the agent
// Without a console: Windows would show one, or a terminal, beside the window.
#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(windows)]
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        Graphics::Gdi::{COLOR_WINDOW, GetSysColorBrush},
        System::LibraryLoader::GetModuleHandleW,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{PCWSTR, w},
};

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
#[cfg(windows)]
fn item(w: HWND, id: i32) -> HWND {
    unsafe { GetDlgItem(Some(w), id) }.unwrap()
}
#[cfg(windows)]
fn text(w: HWND) -> String {
    let mut b = [0u16; 2000];
    let n = unsafe { GetWindowTextW(w, &mut b) };
    String::from_utf16_lossy(&b[..n as usize])
}
#[cfg(windows)]
fn say(w: HWND, s: &str) {
    let s = wide(s);
    unsafe { SetWindowTextW(item(w, 1), PCWSTR(s.as_ptr())).unwrap() };
}

#[cfg(windows)]
fn keys(k: &[(VIRTUAL_KEY, bool)]) {
    let v: Vec<INPUT> = k
        .iter()
        .map(|(vk, down)| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: *vk, dwFlags: if *down { KEYBD_EVENT_FLAGS(0) } else { KEYEVENTF_KEYUP }, ..Default::default() } },
        })
        .collect();
    unsafe { SendInput(&v, size_of::<INPUT>() as i32) };
}

/// Waits between the inputs, as an app does that thinks between its steps, and none.
#[cfg(windows)]
fn speed() {
    let unit = |up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: VIRTUAL_KEY(0xE8), dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() },
        },
    };
    let to = |x: i32| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: x, dy: 60000, dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE, ..Default::default() } },
    };
    for pause in [0, 50] {
        for (name, a, b) in [
            ("1 move", vec![to(30000)], vec![to(34000)]),
            ("1 key", vec![unit(false), unit(true)], vec![unit(false), unit(true)]),
            ("32 keys", [unit(false), unit(true)].repeat(32), [unit(false), unit(true)].repeat(32)),
        ] {
            let mut v = vec![];
            for i in 0..40 {
                std::thread::sleep(std::time::Duration::from_millis(pause));
                let t = std::time::Instant::now();
                unsafe { SendInput(if i % 2 == 0 { &a } else { &b }, size_of::<INPUT>() as i32) };
                v.push(t.elapsed().as_micros() as f64 / 1000.0);
            }
            v.sort_by(f64::total_cmp);
            println!("{name}, {pause} ms apart: p50 {:.2} p95 {:.2} ms", v[20], v[37]);
        }
    }
}

#[cfg(windows)]
fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("nudge") => {
            let m = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 40, dy: 10, dwFlags: MOUSEEVENTF_MOVE, ..Default::default() } } };
            unsafe { SendInput(&[m], size_of::<INPUT>() as i32) };
            keys(&[(VK_SHIFT, true), (VK_SHIFT, false)]);
            return;
        }
        Some("speed") => return speed(),
        Some("hotkey") => {
            println!("{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_micros());
            return keys(&[(VK_CONTROL, true), (VK_MENU, true), (VK_F12, true), (VK_F12, false), (VK_MENU, false), (VK_CONTROL, false)]);
        }
        _ => {}
    }
    unsafe {
        let me = GetModuleHandleW(None).unwrap().into();
        let c = WNDCLASSW {
            lpfnWndProc: Some(window),
            hInstance: me,
            lpszClassName: w!("hkcua-lab"),
            hbrBackground: GetSysColorBrush(COLOR_WINDOW),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap(),
            ..Default::default()
        };
        RegisterClassW(&c);
        let win =
            CreateWindowExW(WINDOW_EX_STYLE::default(), w!("hkcua-lab"), w!("HKCUA Lab"), WS_OVERLAPPEDWINDOW, 60, 40, 760, 560, None, None, Some(me), None)
                .unwrap();
        let part = |class, text: &str, style: u32, [x, y, w, h]: [i32; 4], id: isize| {
            let t = wide(text);
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class,
                PCWSTR(t.as_ptr()),
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style),
                x,
                y,
                w,
                h,
                Some(win),
                Some(HMENU(id as *mut _)),
                Some(me),
                None,
            )
            .unwrap()
        };
        let tab = WS_TABSTOP.0;
        part(w!("STATIC"), "Nothing yet", 0, [20, 10, 700, 20], 1);
        part(w!("STATIC"), "Name", 0, [20, 40, 100, 20], 0);
        part(w!("EDIT"), "", tab | WS_BORDER.0 | ES_AUTOHSCROLL as u32, [130, 38, 300, 24], 2);
        part(w!("STATIC"), "Notes", 0, [20, 72, 100, 20], 0);
        part(w!("EDIT"), "", tab | WS_BORDER.0 | WS_VSCROLL.0 | (ES_MULTILINE | ES_WANTRETURN | ES_AUTOVSCROLL) as u32, [130, 70, 300, 120], 3);
        part(w!("STATIC"), "Secret", 0, [20, 200, 100, 20], 0);
        part(w!("EDIT"), "", tab | WS_BORDER.0 | ES_PASSWORD as u32, [130, 198, 300, 24], 11);
        part(w!("BUTTON"), "Save", tab, [20, 240, 100, 30], 4);
        part(w!("BUTTON"), "Save as", tab, [130, 240, 100, 30], 5);
        part(w!("BUTTON"), "Later", tab, [240, 240, 100, 30], 6);
        part(w!("BUTTON"), "Ready", tab | WS_DISABLED.0, [350, 240, 100, 30], 7);
        part(w!("BUTTON"), "Ask", tab, [460, 240, 100, 30], 8);
        part(w!("BUTTON"), "Agree", tab | BS_AUTOCHECKBOX as u32, [20, 285, 100, 24], 9);
        part(w!("STATIC"), "Color", 0, [130, 288, 50, 20], 0);
        let combo = part(w!("COMBOBOX"), "", tab | CBS_DROPDOWNLIST as u32 | WS_VSCROLL.0, [190, 285, 150, 200], 10);
        for c in ["Red", "Green", "Blue"] {
            let c = wide(c);
            SendMessageW(combo, CB_ADDSTRING, None, Some(LPARAM(c.as_ptr() as isize)));
        }
        let list = part(w!("LISTBOX"), "", tab | WS_BORDER.0 | WS_VSCROLL.0 | LBS_NOTIFY as u32, [460, 38, 260, 190], 12);
        for i in 1..=200 {
            let s = wide(&format!("Entry {i}"));
            SendMessageW(list, LB_ADDSTRING, None, Some(LPARAM(s.as_ptr() as isize)));
        }
        let _ = ShowWindow(win, SW_SHOWNORMAL);
        let _ = SetForegroundWindow(win);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            if !IsDialogMessageW(win, &m).as_bool() {
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
    }
}

#[cfg(windows)]
unsafe extern "system" fn window(w: HWND, m: u32, wp: WPARAM, l: LPARAM) -> LRESULT {
    use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering::Relaxed};
    static FROM: AtomicIsize = AtomicIsize::new(0);
    static SAVED: AtomicU32 = AtomicU32::new(0);
    let point = |l: isize| ((l & 0xFFFF) as i16, (l >> 16 & 0xFFFF) as i16);
    unsafe {
        match m {
            WM_COMMAND => {
                let (id, code) = ((wp.0 & 0xFFFF) as i32, (wp.0 >> 16) as u32);
                match (id, code) {
                    (4, 0) => say(w, &format!("Saved {}: {}", SAVED.fetch_add(1, Relaxed) + 1, text(item(w, 2)))),
                    (5, 0) => say(w, "Saved as"),
                    (6, 0) => {
                        say(w, "Working");
                        SetTimer(Some(w), 1, 700, None);
                    }
                    (7, 0) => say(w, "Ready was pressed"),
                    (8, 0) => {
                        let r = MessageBoxW(Some(w), w!("Delete everything?"), w!("Lab question"), MB_YESNO);
                        say(w, if r == IDYES { "Answer: yes" } else { "Answer: no" });
                    }
                    (9, 0) => say(w, if SendMessageW(item(w, 9), BM_GETCHECK, None, None).0 == 1 { "Agreed" } else { "Not agreed" }),
                    (10, CBN_SELCHANGE) => {
                        let i = SendMessageW(item(w, 10), CB_GETCURSEL, None, None).0;
                        say(w, ["Red", "Green", "Blue"].get(i as usize).unwrap_or(&"none"));
                    }
                    (12, LBN_SELCHANGE) => say(w, &format!("Picked {}", SendMessageW(item(w, 12), LB_GETCURSEL, None, None).0 + 1)),
                    _ => {}
                }
            }
            WM_TIMER => {
                let _ = KillTimer(Some(w), 1);
                let _ = EnableWindow(item(w, 7), true);
                say(w, "Now it is ready");
            }
            WM_LBUTTONDOWN => FROM.store(l.0, Relaxed),
            WM_LBUTTONUP => {
                let ((a, b), (c, d)) = (point(FROM.load(Relaxed)), point(l.0));
                say(w, &format!("Dragged {} {}", c - a, d - b));
            }
            WM_RBUTTONUP => say(w, "Right"),
            WM_MOUSEWHEEL => say(w, &format!("Wheel {}", (wp.0 >> 16) as i16)),
            WM_DESTROY => PostQuitMessage(0),
            _ => return DefWindowProcW(w, m, wp, l),
        }
        LRESULT(0)
    }
}
