//! Chrome and Edge through the DevTools protocol, over a connection that never leaves this computer.
//!
//! Browsers refuse this protocol for a person's normal profile, so the agent opens the browser with a profile of its
//! own. Sign-ins made there stay there.
use crate::{
    config::DIR,
    shared::{Fail, Res, fail, now_us},
    uia::NEXT,
    win,
};
use hkcua_protocol::Target;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::ErrorKind,
    net::TcpStream,
    path::PathBuf,
    process::Command,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};
use tokio_tungstenite::tungstenite::{Error, Message, WebSocket, client::client_with_config, protocol::WebSocketConfig};
use windows::Win32::{
    Foundation::HWND,
    System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE},
};

const LIBRARY: &str = include_str!("page.js");
/// Says whether the work may go on.
pub type Alive<'a> = &'a dyn Fn() -> Res;

#[derive(Debug, Clone, PartialEq)]
struct Page {
    target: String,
    session: String,
    /// The agent's own world in the page. Gone after every navigation.
    world: Option<i64>,
    /// Counts the pages that were loaded, for references.
    turn: u32,
}

/// An element of a page.
#[derive(Debug, Clone)]
pub struct Node {
    i: u64,
    target: String,
    turn: u32,
    pub name: String,
    pub role: String,
    pub value: Option<String>,
    pub on: Option<bool>,
    pub enabled: bool,
    pub password: bool,
}

pub struct Browser {
    ws: WebSocket<TcpStream>,
    next: u64,
    pub pid: u32,
    pub program: String,
    page: Option<Page>,
    refs: HashMap<String, Node>,
    /// The text of a message box that the page shows. Nothing in the page works until it is answered.
    dialog: Option<String>,
    loaded: bool,
}

fn gone(e: impl std::fmt::Display) -> Fail {
    Fail { code: "browser", message: format!("The connection to the browser ended: {e}") }
}

fn program(name: &str) -> Res<PathBuf> {
    let exe = match name {
        "chrome" => "chrome.exe",
        "edge" => "msedge.exe",
        _ => return fail("invalid_request", "browser is chrome or edge"),
    };
    win::permitted(exe)?;
    let key = format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{exe}");
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
        .into_iter()
        .filter_map(|r| crate::sys::registry(r, &key, ""))
        .map(|p| PathBuf::from(p.trim_matches('"')))
        .find(|p| p.exists())
        .ok_or_else(|| Fail { code: "browser", message: format!("{name} is not installed on this computer.") })
}

/// Only web pages. Other addresses reach files and settings of the computer.
fn address(url: &str) -> Res<String> {
    let u = url.trim();
    let u = if u.contains("://") || u == "about:blank" { u.to_string() } else { format!("https://{u}") };
    let ok = u == "about:blank" || ["http://", "https://"].iter().any(|s| u.get(..s.len()).is_some_and(|x| x.eq_ignore_ascii_case(s)));
    if ok && !u.chars().any(|c| c.is_control() || c == ' ') { Ok(u) } else { fail("not_allowed", "Only http and https addresses are opened.") }
}

impl Browser {
    /// Connects to the agent's browser, and starts it when it does not run.
    pub fn open(name: Option<&str>, alive: Alive) -> Res<Self> {
        let names: &[&str] = match name {
            Some(n) => &[n],
            None => &["chrome", "edge"],
        };
        let mut error = None;
        for n in names {
            let exe = match program(n) {
                Ok(e) => e,
                Err(e) => {
                    error = Some(e);
                    continue;
                }
            };
            let dir = DIR.join("browser").join(n);
            std::fs::create_dir_all(&dir).map_err(|e| Fail { code: "browser", message: e.to_string() })?;
            // It may run since an earlier time.
            if let Some(b) = Self::connect(&dir, n) {
                return Ok(b);
            }
            let _ = std::fs::remove_file(dir.join("DevToolsActivePort"));
            Command::new(exe)
                .arg(format!("--user-data-dir={}", dir.display()))
                .args([
                    "--remote-debugging-port=0",
                    "--no-first-run",
                    "--no-default-browser-check",
                    "--disable-search-engine-choice-screen",
                    "--hide-crash-restore-bubble",
                    // A browser that thinks that its window is covered stops drawing, and then a click gets no answer.
                    "--disable-backgrounding-occluded-windows",
                    "--disable-renderer-backgrounding",
                    "--disable-features=CalculateNativeWinOcclusion",
                    "about:blank",
                ])
                .spawn()
                .map_err(|e| Fail { code: "browser", message: format!("{n} could not be started: {e}") })?;
            let end = Instant::now() + Duration::from_secs(25);
            while Instant::now() < end {
                alive()?;
                if let Some(b) = Self::connect(&dir, n) {
                    return Ok(b);
                }
                // The browser writes the file when it is ready. There is no event for that.
                std::thread::sleep(Duration::from_millis(40));
            }
            return fail("browser", format!("{n} was started, but it did not answer."));
        }
        Err(error.expect("an error"))
    }
    fn connect(dir: &std::path::Path, name: &str) -> Option<Self> {
        let f = std::fs::read_to_string(dir.join("DevToolsActivePort")).ok()?;
        let (port, path) = f.trim().split_once('\n')?;
        let port: u16 = port.trim().parse().ok()?;
        let s = TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(500)).ok()?;
        s.set_nodelay(true).ok()?;
        s.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
        let big = WebSocketConfig::default().max_message_size(Some(256 << 20)).max_frame_size(Some(256 << 20));
        let ws = client_with_config(format!("ws://127.0.0.1:{port}{}", path.trim()), s, Some(big)).ok()?.0;
        ws.get_ref().set_read_timeout(Some(Duration::from_millis(100))).ok()?;
        let mut b = Self { ws, next: 0, pid: 0, program: name.into(), page: None, refs: HashMap::new(), dialog: None, loaded: false };
        let v = b.ask(None, "SystemInfo.getProcessInfo", json!({}), Duration::from_secs(5), &|| Ok(())).ok()?;
        b.pid = v["processInfo"].as_array()?.iter().find(|p| p["type"] == "browser")?["id"].as_u64()? as u32;
        Some(b)
    }

    fn ask(&mut self, session: Option<&str>, method: &str, params: Value, limit: Duration, alive: Alive) -> Res<Value> {
        self.next += 1;
        let id = self.next;
        let mut m = json!({"id": id, "method": method, "params": params});
        if let Some(s) = session {
            m["sessionId"] = json!(s);
        }
        self.ws.send(Message::text(m.to_string())).map_err(gone)?;
        let end = Instant::now() + limit;
        loop {
            if let Some(v) = self.read()?
                && v["id"] == json!(id)
            {
                if let Some(e) = v["error"]["message"].as_str() {
                    return fail("browser", format!("The browser said: {e}"));
                }
                return Ok(v["result"].clone());
            }
            alive()?;
            if let Some(d) = &self.dialog {
                return fail("browser", format!("The page shows a message and waits for an answer: \"{d}\". Click its button with mode native."));
            }
            if Instant::now() > end {
                return fail("timeout", "The page did not answer.");
            }
        }
    }
    /// One message, or nothing within a tenth of a second. Events are handled here.
    fn read(&mut self) -> Res<Option<Value>> {
        let m = match self.ws.read() {
            Ok(Message::Text(t)) => t,
            Ok(Message::Close(_)) => return Err(gone("it was closed")),
            Ok(_) => return Ok(None),
            Err(Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => return Ok(None),
            Err(e) => return Err(gone(e)),
        };
        let v: Value = serde_json::from_str(&m).map_err(gone)?;
        let mine = self.page.as_ref().is_some_and(|p| v["sessionId"] == json!(p.session));
        match v["method"].as_str() {
            Some("Page.javascriptDialogOpening") if mine => self.dialog = Some(v["params"]["message"].as_str().unwrap_or_default().chars().take(300).collect()),
            Some("Page.javascriptDialogClosed") if mine => self.dialog = None,
            Some("Page.domContentEventFired") if mine => self.loaded = true,
            Some("Page.frameNavigated") if mine && v["params"]["frame"]["parentId"].is_null() => {
                let p = self.page.as_mut().expect("a page");
                p.world = None;
                p.turn += 1;
            }
            Some("Target.detachedFromTarget") if self.page.as_ref().is_some_and(|p| v["params"]["sessionId"] == json!(p.session)) => self.page = None,
            _ => {}
        }
        Ok(Some(v))
    }

    pub fn tabs(&mut self, alive: Alive) -> Res<Vec<(String, String, String)>> {
        let v = self.ask(None, "Target.getTargets", json!({}), Duration::from_secs(5), alive)?;
        let text = |t: &Value, k: &str| t[k].as_str().unwrap_or_default().to_string();
        Ok(v["targetInfos"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| t["type"] == "page" && !text(t, "url").starts_with("devtools:"))
            .map(|t| (text(t, "targetId"), text(t, "title"), text(t, "url")))
            .collect())
    }
    fn attach(&mut self, target: &str, alive: Alive) -> Res {
        if self.page.as_ref().is_some_and(|p| p.target == target) {
            return Ok(());
        }
        let v = self.ask(None, "Target.attachToTarget", json!({"targetId": target, "flatten": true}), Duration::from_secs(5), alive)?;
        let session = v["sessionId"].as_str().unwrap_or_default().to_string();
        let turn = (now_us() / 1000) as u32;
        self.page = Some(Page { target: target.into(), session: session.clone(), world: None, turn });
        self.dialog = None;
        self.ask(Some(&session), "Page.enable", json!({}), Duration::from_secs(5), alive)?;
        Ok(())
    }
    /// The session of the page in use. The first tab when none was chosen, or when the chosen one was closed.
    fn session(&mut self, alive: Alive) -> Res<String> {
        // Messages that came in the meantime can say that the page is another one now.
        while self.waiting() {
            if self.read()?.is_none() {
                break;
            }
        }
        if self.page.is_none() {
            let Some(t) = self.tabs(alive)?.into_iter().next() else { return fail("browser", "The browser has no open tab. Use browser_open.") };
            self.attach(&t.0, alive)?;
        }
        Ok(self.page.as_ref().expect("a page").session.clone())
    }
    fn waiting(&self) -> bool {
        let s = self.ws.get_ref();
        let _ = s.set_nonblocking(true);
        let r = s.peek(&mut [0]).is_ok_and(|n| n > 0);
        let _ = s.set_nonblocking(false);
        r
    }

    pub fn go(&mut self, url: Option<&str>, new_tab: bool, limit: Duration, alive: Alive) -> Res<Value> {
        let url = url.map(address).transpose()?;
        if new_tab {
            let v = self.ask(None, "Target.createTarget", json!({"url": "about:blank"}), Duration::from_secs(10), alive)?;
            let t = v["targetId"].as_str().unwrap_or_default().to_string();
            self.attach(&t, alive)?;
        }
        let s = self.session(alive)?;
        self.ask(Some(&s), "Page.bringToFront", json!({}), Duration::from_secs(5), alive)?;
        if let Some(u) = url {
            self.loaded = false;
            let v = self.ask(Some(&s), "Page.navigate", json!({"url": u}), limit, alive)?;
            if let Some(e) = v["errorText"].as_str().filter(|e| !e.is_empty()) {
                return fail("browser", format!("{u} could not be opened: {e}"));
            }
            // Nothing is loaded when only the part after # changes.
            if v["loaderId"].is_string() {
                self.wait_loaded(limit, alive)?;
            }
        }
        self.place(alive)
    }
    fn wait_loaded(&mut self, limit: Duration, alive: Alive) -> Res {
        let end = Instant::now() + limit;
        while !self.loaded {
            self.read()?;
            alive()?;
            if Instant::now() > end {
                return fail("timeout", "The page is still loading.");
            }
        }
        Ok(())
    }
    pub fn ready(&mut self, alive: Alive) -> Res<bool> {
        Ok(self.eval("document.readyState !== 'loading'", alive)? == json!(true))
    }
    /// Title and address of the page.
    pub fn place(&mut self, alive: Alive) -> Res<Value> {
        self.eval("({title: document.title, url: location.href})", alive)
    }
    pub fn back(&mut self, alive: Alive) -> Res<Value> {
        let s = self.session(alive)?;
        let h = self.ask(Some(&s), "Page.getNavigationHistory", json!({}), Duration::from_secs(5), alive)?;
        let i = h["currentIndex"].as_u64().unwrap_or(0) as usize;
        if i == 0 {
            return fail("browser", "There is no earlier page.");
        }
        let before = self.page.as_ref().map(|p| p.turn);
        self.ask(Some(&s), "Page.navigateToHistoryEntry", json!({"entryId": h["entries"][i - 1]["id"]}), Duration::from_secs(5), alive)?;
        // Pages kept in memory come back without loading.
        let end = Instant::now() + Duration::from_secs(5);
        while self.page.as_ref().map(|p| p.turn) == before && Instant::now() < end {
            self.read()?;
            alive()?;
        }
        self.place(alive)
    }
    pub fn tab(&mut self, wanted: &str, close: bool, alive: Alive) -> Res<Value> {
        let w = wanted.to_lowercase();
        let Some((id, title, url)) =
            self.tabs(alive)?.into_iter().find(|t| t.0 == wanted || t.1.to_lowercase().contains(&w) || t.2.to_lowercase().contains(&w))
        else {
            return fail("not_found", format!("There is no tab with \"{wanted}\" in its title or address."));
        };
        if close {
            self.ask(None, "Target.closeTarget", json!({"targetId": id}), Duration::from_secs(5), alive)?;
            if self.page.as_ref().is_some_and(|p| p.target == id) {
                self.page = None;
            }
        } else {
            self.attach(&id, alive)?;
            let s = self.session(alive)?;
            self.ask(Some(&s), "Page.bringToFront", json!({}), Duration::from_secs(5), alive)?;
        }
        Ok(json!({"title": title, "url": url}))
    }

    /// Runs an expression in the agent's own world.
    fn eval(&mut self, js: &str, alive: Alive) -> Res<Value> {
        for again in [true, false] {
            let s = self.session(alive)?;
            let page = self.page.as_ref().expect("a page");
            let world = if let Some(w) = page.world {
                w
            } else {
                let frame = page.target.clone();
                let v = self.ask(Some(&s), "Page.createIsolatedWorld", json!({"frameId": frame, "worldName": "hkcua"}), Duration::from_secs(5), alive)?;
                let w = v["executionContextId"].as_i64().unwrap_or(0);
                self.ask(Some(&s), "Runtime.evaluate", json!({"expression": LIBRARY, "contextId": w}), Duration::from_secs(5), alive)?;
                if let Some(p) = &mut self.page {
                    p.world = Some(w);
                }
                w
            };
            let r =
                self.ask(Some(&s), "Runtime.evaluate", json!({"expression": js, "contextId": world, "returnByValue": true}), Duration::from_secs(10), alive);
            match r {
                // The page changed in between.
                Err(e) if again && e.code == "browser" && e.message.contains("context") => {
                    if let Some(p) = &mut self.page {
                        p.world = None;
                    }
                }
                Err(e) => return Err(e),
                Ok(v) if v["exceptionDetails"].is_object() => return fail("browser", said(&v)),
                Ok(v) => return Ok(v["result"]["value"].clone()),
            }
        }
        fail("browser", "The page changes all the time.")
    }
    /// Runs an app's JavaScript in the page itself.
    pub fn script(&mut self, js: &str, limit: Duration, alive: Alive) -> Res<Value> {
        let s = self.session(alive)?;
        let v = self.ask(
            Some(&s),
            "Runtime.evaluate",
            json!({"expression": js, "returnByValue": true, "awaitPromise": true, "userGesture": true, "replMode": true}),
            limit,
            alive,
        )?;
        if v["exceptionDetails"].is_object() {
            return fail("browser", said(&v));
        }
        let r = &v["result"];
        let out = if r["value"].is_null() { r["description"].clone() } else { r["value"].clone() };
        let text = out.to_string();
        Ok(if text.len() > 20_000 { json!(text.chars().take(20_000).collect::<String>() + "…") } else { out })
    }

    fn node(&self, v: &Value) -> Option<Node> {
        let p = self.page.as_ref()?;
        let text = |k: &str| v[k].as_str().map(String::from);
        Some(Node {
            i: v["i"].as_u64()?,
            target: p.target.clone(),
            turn: p.turn,
            name: text("name").unwrap_or_default(),
            role: text("role").unwrap_or_default(),
            value: text("value"),
            on: v["on"].as_bool(),
            enabled: v["enabled"] == json!(true),
            password: v["password"] == json!(true),
        })
    }
    /// Whether a reference belongs to a page. Others belong to windows.
    pub fn has(&self, r: &str) -> bool {
        self.refs.contains_key(r)
    }
    pub fn find(&mut self, t: &Target, alive: Alive) -> Res<Option<Node>> {
        let mut t = t.clone();
        if let Some(r) = t.reference.take() {
            let Some(old) = self.refs.get(&r).cloned() else { return fail("stale", format!("{r} is not known.")) };
            self.session(alive)?;
            if self.page.as_ref().is_some_and(|p| p.target == old.target && p.turn == old.turn) {
                let v = self.eval(&format!("hk.known({})", old.i), alive)?;
                if let Some(n) = self.node(&v) {
                    return Ok(Some(n));
                }
            }
            // The page built it again. Only the same name and kind is taken for the same element.
            if old.name.is_empty() {
                return fail("stale", format!("{r} is not there any more. Look at the state again."));
            }
            let again = json!({"name": old.name, "role": old.role});
            let v = self.eval(&format!("hk.find({again})"), alive)?;
            return match self.node(&v).filter(|n| n.name == old.name) {
                Some(n) => Ok(Some(n)),
                None => fail("stale", format!("{r} \"{}\" is not there any more. Look at the state again.", old.name)),
            };
        }
        if let Some(r) = &t.role {
            t.role = Some(match r.to_lowercase().as_str() {
                "textbox" | "input" | "field" | "searchbox" => "edit".into(),
                "hyperlink" => "link".into(),
                "dropdown" | "select" => "combobox".into(),
                "tab" => "tabitem".into(),
                "option" => "listitem".into(),
                "switch" | "toggle" => "checkbox".into(),
                "label" | "heading" => "text".into(),
                r => r.to_string(),
            });
        }
        let v = self.eval(&format!("hk.find({})", json!(t)), alive)?;
        Ok(self.node(&v))
    }
    pub fn number(&mut self, n: &Node) -> String {
        let r = format!("e{}", NEXT.fetch_add(1, Ordering::Relaxed));
        if self.refs.len() > 3000 {
            self.refs.clear();
        }
        self.refs.insert(r.clone(), n.clone());
        r
    }

    fn mouse(&mut self, kind: &str, x: f64, y: f64, more: Value, alive: Alive) -> Res {
        let s = self.session(alive)?;
        let mut p = json!({"type": kind, "x": x, "y": y});
        p.as_object_mut().unwrap().extend(more.as_object().cloned().unwrap_or_default());
        self.ask(Some(&s), "Input.dispatchMouseEvent", p, Duration::from_secs(5), alive).map(drop)
    }
    /// Where to click an element. None while something lies over it or it still moves.
    fn spot(&mut self, n: &Node, alive: Alive) -> Res<Result<(f64, f64), String>> {
        let v = self.eval(&format!("hk.place({})", n.i), alive)?;
        if v.is_null() {
            return fail("stale", format!("\"{}\" is not there any more.", n.name));
        }
        if let Some(c) = v["covered"].as_str() {
            return Ok(Err(format!("\"{}\" is covered by \"{c}\".", n.name)));
        }
        if v["animated"] == json!(true) {
            return Ok(Err(format!("\"{}\" is still moving.", n.name)));
        }
        Ok(Ok((v["x"].as_f64().unwrap_or(0.0), v["y"].as_f64().unwrap_or(0.0))))
    }
    pub fn click(&mut self, n: &Node, button: &str, count: u32, modifiers: u32, alive: Alive) -> Res<Result<(), String>> {
        let (x, y) = match self.spot(n, alive)? {
            Ok(p) => p,
            Err(why) => return Ok(Err(why)),
        };
        self.mouse("mouseMoved", x, y, json!({"modifiers": modifiers}), alive)?;
        for c in 1..=count {
            for kind in ["mousePressed", "mouseReleased"] {
                let r = self.mouse(kind, x, y, json!({"button": button, "clickCount": c, "modifiers": modifiers}), alive);
                // A click can open a message, and then the browser answers only when it is closed.
                if r.is_err() && self.dialog.is_some() {
                    return Ok(Ok(()));
                }
                r?;
            }
        }
        Ok(Ok(()))
    }
    pub fn hover(&mut self, n: &Node, alive: Alive) -> Res<Result<(), String>> {
        match self.spot(n, alive)? {
            Ok((x, y)) => self.mouse("mouseMoved", x, y, json!({}), alive).map(Ok),
            Err(why) => Ok(Err(why)),
        }
    }
    pub fn wheel(&mut self, n: Option<&Node>, dx: i32, dy: i32, alive: Alive) -> Res {
        let (x, y) = match n.map(|n| self.spot(n, alive)).transpose()? {
            Some(Ok(p)) => p,
            _ => {
                let v = self.eval("({x: innerWidth / 2, y: innerHeight / 2})", alive)?;
                (v["x"].as_f64().unwrap_or(1.0), v["y"].as_f64().unwrap_or(1.0))
            }
        };
        self.mouse("mouseWheel", x, y, json!({"deltaX": dx * 100, "deltaY": dy * 100}), alive)
    }
    pub fn focus(&mut self, n: &Node, clear: bool, alive: Alive) -> Res {
        if self.eval(&format!("hk.focus({}, {clear})", n.i), alive)? == json!(true) {
            Ok(())
        } else {
            fail("stale", format!("\"{}\" is not there any more.", n.name))
        }
    }
    pub fn insert(&mut self, text: &str, alive: Alive) -> Res {
        let s = self.session(alive)?;
        self.ask(Some(&s), "Input.insertText", json!({"text": text}), Duration::from_secs(10), alive).map(drop)
    }
    /// A key with ctrl, alt and shift, for a page that is not in front.
    pub fn key(&mut self, vks: &[u16], alive: Alive) -> Res {
        let s = self.session(alive)?;
        let mut modifiers = 0;
        for k in vks {
            let (flag, name) = match k {
                0x12 => (1, "Alt"),
                0x11 => (2, "Control"),
                0x5B => (4, "Meta"),
                0x10 => (8, "Shift"),
                _ => (0, ""),
            };
            if flag != 0 {
                modifiers |= flag;
                continue;
            }
            let _ = name;
            let (key, text) = named(*k, modifiers & 8 != 0);
            let mut p = json!({"type": "keyDown", "windowsVirtualKeyCode": k, "key": key, "modifiers": modifiers});
            if modifiers & 7 == 0 && !text.is_empty() {
                p["text"] = json!(text);
            }
            // Browsers run these shortcuts themselves when they come from the keyboard.
            let command = match (k, modifiers) {
                (0x41, 2) => "selectAll",
                (0x43, 2) => "copy",
                (0x56, 2) => "paste",
                (0x58, 2) => "cut",
                (0x5A, 2) => "undo",
                _ => "",
            };
            if !command.is_empty() {
                p["commands"] = json!([command]);
            }
            self.ask(Some(&s), "Input.dispatchKeyEvent", p.clone(), Duration::from_secs(5), alive)?;
            p = json!({"type": "keyUp", "windowsVirtualKeyCode": k, "key": key, "modifiers": modifiers});
            self.ask(Some(&s), "Input.dispatchKeyEvent", p, Duration::from_secs(5), alive)?;
        }
        Ok(())
    }
    pub fn text(&mut self, n: &Node, alive: Alive) -> Res<String> {
        let v = self.eval(&format!("hk.text({})", n.i), alive)?;
        if v["password"] == json!(true) {
            return fail("not_allowed", "Passwords are not read.");
        }
        v["text"].as_str().map(String::from).ok_or_else(|| Fail { code: "stale", message: format!("\"{}\" is not there any more.", n.name) })
    }
    pub fn set(&mut self, n: &Node, value: &str, alive: Alive) -> Res {
        let v = self.eval(&format!("hk.set({}, {})", n.i, json!(value)), alive)?;
        match v["error"].as_str() {
            Some(e) => fail("failed", e),
            None if v.is_null() => fail("stale", format!("\"{}\" is not there any more.", n.name)),
            None => Ok(()),
        }
    }
    /// What `computer_state` says about the page.
    pub fn outline(&mut self, filter: Option<&str>, limit: usize, alive: Alive) -> Res<Value> {
        let mut v = self.place(alive)?;
        let l = self.eval(&format!("hk.list({}, {limit})", json!(filter)), alive)?;
        let mut lines = vec![];
        for i in l["items"].as_array().into_iter().flatten() {
            if let Some(n) = self.node(i) {
                let r = self.number(&n);
                lines.push(n.line(&r));
            }
        }
        if l["total"].as_u64().unwrap_or(0) as usize > lines.len() {
            v["more"] = json!(l["total"].as_u64().unwrap_or(0) as usize - lines.len());
        }
        v["elements"] = json!(lines.join("\n"));
        Ok(v)
    }
    /// Whether the window in front is this browser.
    pub fn in_front(&self) -> bool {
        self.window().is_some()
    }
    pub fn window(&self) -> Option<HWND> {
        win::front().filter(|w| win::pid(*w) == self.pid)
    }
}
impl Node {
    fn line(&self, r: &str) -> String {
        let mut l = format!("{r} {} \"{}\"", self.role, self.name.chars().take(100).collect::<String>());
        if let Some(v) = self.value.as_ref().filter(|v| !v.is_empty() && **v != self.name) {
            l += &format!(" value=\"{}\"", v.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(100).collect::<String>());
        }
        match self.on {
            Some(true) => l += " on",
            Some(false) => l += " off",
            None => {}
        }
        if self.password {
            l += " password";
        }
        if !self.enabled {
            l += " disabled";
        }
        l
    }
}
fn said(v: &Value) -> String {
    let d = &v["exceptionDetails"];
    let t = d["exception"]["description"].as_str().or(d["text"].as_str()).unwrap_or("The page reported an error.");
    t.chars().take(500).collect()
}
/// Name and text of a key, as pages see them.
fn named(vk: u16, shift: bool) -> (String, String) {
    let n = match vk {
        0x0D => return ("Enter".into(), "\r".into()),
        0x20 => return (" ".into(), " ".into()),
        0x09 => "Tab",
        0x1B => "Escape",
        0x08 => "Backspace",
        0x2E => "Delete",
        0x21 => "PageUp",
        0x22 => "PageDown",
        0x23 => "End",
        0x24 => "Home",
        0x25 => "ArrowLeft",
        0x26 => "ArrowUp",
        0x27 => "ArrowRight",
        0x28 => "ArrowDown",
        0x70..=0x7B => return (format!("F{}", vk - 0x6F), String::new()),
        0x30..=0x39 | 0x41..=0x5A => {
            let c = char::from(vk as u8);
            let c = if shift { c } else { c.to_ascii_lowercase() }.to_string();
            return (c.clone(), c);
        }
        _ => "Unidentified",
    };
    (n.into(), String::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_addresses() {
        assert_eq!(address("example.com/a").unwrap(), "https://example.com/a");
        assert!(address("HTTP://x.example").is_ok() && address("about:blank").is_ok());
        for a in ["file:///c:/x", "chrome://settings", "javascript:alert(1)", "https://a b", "view-source:https://x.example"] {
            assert!(address(a).is_err() || address(a).unwrap().starts_with("https://javascript"), "{a}");
        }
    }
}
