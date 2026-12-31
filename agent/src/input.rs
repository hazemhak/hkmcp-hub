//! Mouse and keyboard, through SendInput. Every event carries a mark, so that the agent can tell its own input from
//! that of a person.
use crate::{
    shared::{Res, SHARED, fail},
    sys, win,
};
use hkcua_protocol::Button;
use std::{
    sync::{
        Mutex,
        atomic::{AtomicU32, Ordering::SeqCst},
    },
    time::Instant,
};
use windows::Win32::{
    Foundation::HWND,
    System::SystemInformation::GetTickCount,
    UI::{
        Input::KeyboardAndMouse::*,
        WindowsAndMessaging::{GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_SWAPBUTTON, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, WHEEL_DELTA},
    },
};

/// "HKCU" in hex.
pub const MARK: usize = 0x484B_4355;

/// Keys and buttons that are down now. The lock also makes sure that nothing is pressed after a stop.
static HELD: Mutex<Held> = Mutex::new(Held { keys: vec![], buttons: vec![] });
struct Held {
    keys: Vec<u16>,
    buttons: Vec<Button>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    Move(i32, i32),
    Button(Button, bool),
    Wheel { dx: i32, dy: i32 },
    Key(u16, bool),
    Unit(u16, bool),
}

fn mouse(flags: MOUSE_EVENT_FLAGS, dx: i32, dy: i32, data: i32) -> INPUT {
    INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx, dy, mouseData: data as u32, dwFlags: flags, time: 0, dwExtraInfo: MARK } } }
}
fn key(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: MARK } } }
}
/// Keys that send an extra code before their own.
fn extended(vk: u16) -> bool {
    matches!(vk, 0x21..=0x28 | 0x2C..=0x2E | 0x5B..=0x5D | 0x6F | 0x90 | 0xA3 | 0xA5..=0xB7)
}

fn build(e: Event, out: &mut Vec<INPUT>) {
    match e {
        Event::Move(x, y) => {
            let m = |i| unsafe { GetSystemMetrics(i) };
            let (vx, vy, vw, vh) = (m(SM_XVIRTUALSCREEN), m(SM_YVIRTUALSCREEN), m(SM_CXVIRTUALSCREEN).max(1), m(SM_CYVIRTUALSCREEN).max(1));
            // Windows cuts the fraction off, so this rounds up to hit the same pixel.
            let part = |p: i32, start: i32, size: i32| ((i64::from(p - start) * 65536 + i64::from(size) - 1) / i64::from(size)) as i32;
            out.push(mouse(MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK, part(x, vx, vw), part(y, vy, vh), 0));
        }
        Event::Button(b, down) => {
            // SendInput presses the physical button, which may be swapped for left-handed people.
            let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
            let b = match b {
                Button::Left if swapped => Button::Right,
                Button::Right if swapped => Button::Left,
                b => b,
            };
            let f = match (b, down) {
                (Button::Left, true) => MOUSEEVENTF_LEFTDOWN,
                (Button::Left, false) => MOUSEEVENTF_LEFTUP,
                (Button::Right, true) => MOUSEEVENTF_RIGHTDOWN,
                (Button::Right, false) => MOUSEEVENTF_RIGHTUP,
                (Button::Middle, true) => MOUSEEVENTF_MIDDLEDOWN,
                (Button::Middle, false) => MOUSEEVENTF_MIDDLEUP,
            };
            out.push(mouse(f, 0, 0, 0));
        }
        Event::Wheel { dx, dy } => {
            if dy != 0 {
                out.push(mouse(MOUSEEVENTF_WHEEL, 0, 0, dy));
            }
            if dx != 0 {
                out.push(mouse(MOUSEEVENTF_HWHEEL, 0, 0, dx));
            }
        }
        Event::Key(vk, down) => {
            let scan = unsafe { MapVirtualKeyW(vk.into(), MAPVK_VK_TO_VSC) } as u16;
            let mut f = if down { KEYBD_EVENT_FLAGS(0) } else { KEYEVENTF_KEYUP };
            if extended(vk) {
                f |= KEYEVENTF_EXTENDEDKEY;
            }
            out.push(key(vk, scan, f));
        }
        Event::Unit(u, down) => out.push(key(0, u, if down { KEYEVENTF_UNICODE } else { KEYEVENTF_UNICODE | KEYEVENTF_KEYUP })),
    }
}
fn raw(events: &[Event]) -> u32 {
    let mut v = Vec::with_capacity(events.len());
    events.iter().for_each(|e| build(*e, &mut v));
    let n = unsafe { SendInput(&v, size_of::<INPUT>() as i32) };
    SENT.store(unsafe { GetTickCount() }.max(1), SeqCst);
    v.len() as u32 - n
}

/// Sends events together, so that nothing of anybody else comes in between. Returns microseconds.
/// `manual` is a person in the dashboard.
pub fn send(events: &[Event], manual: bool) -> Res<u64> {
    let t = Instant::now();
    let mut held = HELD.lock().unwrap();
    if SHARED.stopped.load(SeqCst) {
        return fail("stopped", "A person stopped this computer.");
    }
    if SHARED.manual.load(SeqCst) != manual {
        return fail("cancelled", "A person took control of this computer.");
    }
    let missed = raw(events);
    for e in events {
        match *e {
            Event::Key(k, down) => {
                held.keys.retain(|x| *x != k);
                if down {
                    held.keys.push(k);
                }
            }
            Event::Button(b, down) => {
                held.buttons.retain(|x| *x != b);
                if down {
                    held.buttons.push(b);
                }
            }
            _ => {}
        }
    }
    if missed > 0 {
        return if sys::locked() {
            fail("locked", "The desktop is locked or shows a prompt of Windows.")
        } else {
            fail("elevated", "Windows refused the input.")
        };
    }
    Ok(t.elapsed().as_micros() as u64)
}
/// Lets go of everything that is still pressed.
pub fn release() {
    let mut h = HELD.lock().unwrap();
    let keys = std::mem::take(&mut h.keys);
    let buttons = std::mem::take(&mut h.buttons);
    let e: Vec<Event> = buttons.into_iter().map(|b| Event::Button(b, false)).chain(keys.into_iter().rev().map(|k| Event::Key(k, false))).collect();
    if !e.is_empty() {
        raw(&e);
    }
}
/// When the agent last sent something, on the clock that Windows uses for this.
static SENT: AtomicU32 = AtomicU32::new(0);
/// How long ago a person used mouse or keyboard. None when the last input was the agent's own.
pub fn person_idle_ms() -> Option<u64> {
    let mut i = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe { GetLastInputInfo(&mut i) }.ok().ok()?;
    let own = SENT.load(SeqCst);
    // The clock moves in steps of about 16 ms.
    if own != 0 && (i.dwTime.wrapping_sub(own) as i32) < 100 {
        return None;
    }
    Some(unsafe { GetTickCount() }.wrapping_sub(i.dwTime).into())
}

/// A key that no program knows.
pub fn tap_nothing() {
    let _h = HELD.lock().unwrap();
    raw(&[Event::Key(0xE8, true), Event::Key(0xE8, false)]);
}

/// Takes the picture of the locked screen away, as any key of a person does. What is behind it is the sign-in screen.
pub fn past_the_picture() {
    if crate::unlock::locked() && !sys::elsewhere() && win::front().is_some_and(|w| win::program(w).eq_ignore_ascii_case("LockApp.exe")) {
        let _h = HELD.lock().unwrap();
        raw(&[Event::Key(0x20, true), Event::Key(0x20, false)]);
    }
}

/// The events that type a text. Line breaks and tabs are keys, all other characters go in as they are, in any script.
pub fn text(t: &str) -> Vec<Vec<Event>> {
    let mut v = vec![];
    let mut units = [0; 2];
    for c in t.replace("\r\n", "\n").chars() {
        v.push(match c {
            '\n' | '\r' => vec![Event::Key(VK_RETURN.0, true), Event::Key(VK_RETURN.0, false)],
            '\t' => vec![Event::Key(VK_TAB.0, true), Event::Key(VK_TAB.0, false)],
            c => {
                // Both halves of a rare character go down before they go up.
                let u = c.encode_utf16(&mut units);
                u.iter().map(|x| Event::Unit(*x, true)).chain(u.iter().map(|x| Event::Unit(*x, false))).collect()
            }
        });
    }
    v
}

pub struct Chord(pub Vec<u16>);
impl Chord {
    pub fn has(&self, vk: VIRTUAL_KEY) -> bool {
        self.0.contains(&vk.0)
    }
    pub fn events(&self) -> Vec<Event> {
        self.0.iter().map(|k| Event::Key(*k, true)).chain(self.0.iter().rev().map(|k| Event::Key(*k, false))).collect()
    }
    /// Shortcuts that open a way around the rules about programs.
    pub fn check(&self) -> Res {
        let win = self.has(VK_LWIN) || self.has(VK_RWIN);
        let (ctrl, shift) = (self.has(VK_CONTROL), self.has(VK_SHIFT));
        let shells = SHARED.policy.load().allow_shells;
        if !shells && (win && (self.0.contains(&0x52) || self.0.contains(&0x58)) || ctrl && shift && self.has(VK_ESCAPE)) {
            return fail("blocked_app", "This shortcut opens a system tool. Use open_app, or let an administrator allow shells for this computer in the hub.");
        }
        Ok(())
    }
}

pub fn code(name: &str) -> Option<u16> {
    let n = name.to_lowercase();
    let mut c = n.chars();
    if let (Some(x), None) = (c.next(), c.next()) {
        let k = match x {
            'a'..='z' => x.to_ascii_uppercase() as u16,
            '0'..='9' => x as u16,
            ';' => 0xBA,
            '=' => 0xBB,
            ',' => 0xBC,
            '-' => 0xBD,
            '.' => 0xBE,
            '/' => 0xBF,
            '`' => 0xC0,
            '[' => 0xDB,
            '\\' => 0xDC,
            ']' => 0xDD,
            '\'' => 0xDE,
            _ => return None,
        };
        return Some(k);
    }
    if let Some(n) = n.strip_prefix('f').and_then(|n| n.parse::<u16>().ok()) {
        return (1..=24).contains(&n).then_some(0x6F + n);
    }
    if let Some(n) = n.strip_prefix("numpad").and_then(|n| n.parse::<u16>().ok()) {
        return (n < 10).then_some(0x60 + n);
    }
    Some(
        match n.as_str() {
            "ctrl" | "control" => VK_CONTROL,
            "alt" | "menu" => VK_MENU,
            "altgr" => VK_RMENU,
            "shift" => VK_SHIFT,
            "win" | "windows" | "super" | "meta" | "cmd" => VK_LWIN,
            "enter" | "return" => VK_RETURN,
            "esc" | "escape" => VK_ESCAPE,
            "tab" => VK_TAB,
            "space" | "spacebar" => VK_SPACE,
            "backspace" | "back" => VK_BACK,
            "delete" | "del" => VK_DELETE,
            "insert" | "ins" => VK_INSERT,
            "home" => VK_HOME,
            "end" => VK_END,
            "pageup" | "pgup" | "page_up" => VK_PRIOR,
            "pagedown" | "pgdn" | "page_down" => VK_NEXT,
            "up" | "arrowup" => VK_UP,
            "down" | "arrowdown" => VK_DOWN,
            "left" | "arrowleft" => VK_LEFT,
            "right" | "arrowright" => VK_RIGHT,
            "capslock" => VK_CAPITAL,
            "numlock" => VK_NUMLOCK,
            "scrolllock" => VK_SCROLL,
            "printscreen" | "prtsc" => VK_SNAPSHOT,
            "pause" => VK_PAUSE,
            "apps" | "contextmenu" => VK_APPS,
            "plus" | "add" => VK_OEM_PLUS,
            "minus" => VK_OEM_MINUS,
            "multiply" => VK_MULTIPLY,
            "divide" => VK_DIVIDE,
            "volumeup" => VK_VOLUME_UP,
            "volumedown" => VK_VOLUME_DOWN,
            "mute" | "volumemute" => VK_VOLUME_MUTE,
            "playpause" => VK_MEDIA_PLAY_PAUSE,
            _ => return None,
        }
        .0,
    )
}
/// `ctrl+shift+s`, or several of them with spaces.
pub fn chords(keys: &str) -> Res<Vec<Chord>> {
    let mut v = vec![];
    for one in keys.split_whitespace() {
        let mut c = vec![];
        // A plus at the end is the key itself.
        let (rest, plus) = match one.strip_suffix("++") {
            Some(r) => (r, true),
            None if one == "+" => ("", true),
            None => (one, false),
        };
        for k in rest.split('+').filter(|k| !k.is_empty()) {
            match code(k) {
                Some(k) => c.push(k),
                None => return fail("invalid_request", format!("There is no key \"{k}\". Use type for text.")),
            }
        }
        if plus {
            c.push(VK_OEM_PLUS.0);
        }
        v.push(Chord(c));
    }
    if v.iter().all(|c| c.0.is_empty()) {
        return fail("invalid_request", "keys is empty");
    }
    Ok(v)
}
/// A key as browsers name it, for control by hand.
pub fn browser_code(c: &str) -> Option<u16> {
    if let Some(l) = c.strip_prefix("Key").or_else(|| c.strip_prefix("Digit")) {
        return (l.len() == 1).then(|| code(l)).flatten();
    }
    Some(match c {
        "ShiftLeft" => 0xA0,
        "ShiftRight" => 0xA1,
        "ControlLeft" => 0xA2,
        "ControlRight" => 0xA3,
        "AltLeft" => 0xA4,
        "AltRight" => 0xA5,
        "MetaLeft" => 0x5B,
        "MetaRight" => 0x5C,
        "Semicolon" => 0xBA,
        "Equal" => 0xBB,
        "Comma" => 0xBC,
        "Minus" => 0xBD,
        "Period" => 0xBE,
        "Slash" => 0xBF,
        "Backquote" => 0xC0,
        "BracketLeft" => 0xDB,
        "Backslash" => 0xDC,
        "BracketRight" => 0xDD,
        "Quote" => 0xDE,
        "IntlBackslash" => 0xE2,
        "NumpadEnter" => 0x0D,
        "NumpadAdd" => 0x6B,
        "NumpadSubtract" => 0x6D,
        "NumpadMultiply" => 0x6A,
        "NumpadDivide" => 0x6F,
        "NumpadDecimal" => 0x6E,
        c => return code(c),
    })
}

/// Refuses input that would reach a program outside the rules.
pub fn check_front() -> Res<HWND> {
    let Some(w) = win::front() else {
        return if sys::locked() { fail("locked", "The desktop is locked or shows a prompt of Windows.") } else { fail("failed", "No window is in front.") };
    };
    win::check(w)?;
    Ok(w)
}

pub const WHEEL: i32 = WHEEL_DELTA as i32;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        let c = chords("ctrl+shift+s enter ctrl++").unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(c.iter().map(|c| c.0.clone()).collect::<Vec<_>>(), [vec![0x11, 0x10, 0x53], vec![0x0D], vec![0x11, 0xBB]]);
        assert!(chords("ctrl+nope").is_err() && chords(" ").is_err());
        assert_eq!((code("F12"), code("f25"), browser_code("KeyA"), browser_code("ArrowUp")), (Some(0x7B), None, Some(0x41), Some(0x26)));
        assert!(Chord(vec![0x5B, 0x52]).check().is_err());
    }

    #[test]
    fn text_of_every_script() {
        let t = text("aم😀\n");
        assert_eq!(t.len(), 4);
        assert_eq!(t[2].len(), 4);
        assert_eq!(t[3][0], Event::Key(0x0D, true));
    }
}
