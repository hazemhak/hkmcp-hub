//! The real agent on a real Windows desktop: an MCP client, the hub, the agent, and programs that it controls.
//!
//!   HKCUA_EXE=…\HKCUA.exe HKCUA_LAB=…\lab.exe cargo test --features test-tools --test agent -- --ignored --test-threads 1 --nocapture
//!
//! It moves the mouse and types, so nobody should use the computer in the meantime.
#![cfg(windows)]
mod common;
use common::*;
use futures::{SinkExt, StreamExt};
use reqwest::Method;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    process::Command,
    time::{Duration, Instant},
};
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};

type Client = rmcp::service::RunningService<rmcp::RoleClient, rmcp::model::ClientConfig>;
const NEEDS: &str = "set it to the path of the program";

fn exe(n: &str) -> String {
    std::env::var(n).expect(NEEDS)
}
fn lab(what: &str) -> String {
    let o = Command::new(exe("HKCUA_LAB")).arg(what).output().unwrap();
    assert!(o.status.success());
    String::from_utf8(o.stdout).unwrap()
}
fn now_us() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_micros()
}

/// The screen at a failure, in the log, which is all that a virtual computer leaves behind.
async fn picture(c: &Client, computer: &str) {
    if let Ok(r) = call(c, "computer_screenshot", json!({"computer_id": computer, "max_side": 800})).await {
        if let Some(i) = r.content.iter().find_map(|c| c.as_image()) {
            println!("the screen, as a JPEG in base64:\n{}", i.data);
        }
    }
}
struct Desk {
    hub: TestHub,
    tmp: tempfile::TempDir,
    c: Client,
    agents: Vec<(String, Proc)>,
}
impl Drop for Desk {
    fn drop(&mut self) {
        for (n, _) in &self.agents {
            let _ = Command::new(exe("HKCUA_EXE")).arg("--quit").env("HKCUA_DIR", self.tmp.path().join(n)).status();
        }
        let _ = Command::new("taskkill").args(["/f", "/im", "lab.exe"]).output();
    }
}
impl Desk {
    async fn new() -> Self {
        let _ = Command::new("taskkill").args(["/f", "/im", "lab.exe"]).output();
        let hub = TestHub::new().await;
        hub.admin.post("/servers/native-computer/enabled", json!({"enabled": true})).await;
        hub.settings(|s| s["native"]["approval_wait_secs"] = json!(0)).await;
        let key = hub.key(json!({"name": "assistant"})).await;
        let c = hub.mcp("", &key).await;
        Self { hub, tmp: tempfile::tempdir().unwrap(), c, agents: vec![] }
    }
    fn start(&mut self, name: &str, args: &[&str]) {
        let p = Command::new(exe("HKCUA_EXE")).args(args).env("HKCUA_DIR", self.tmp.path().join(name)).spawn().unwrap();
        self.agents.push((name.into(), Proc(p)));
    }
    async fn pair(&mut self, name: &str) -> String {
        let code = self.hub.admin.post("/computers/pairing", json!({})).await["code"].as_str().unwrap().to_string();
        let url = self.hub.base().to_string();
        self.start(name, &["--tray", "--hub", &url, "--code", &code, "--name", name]);
        eventually("the agent to connect", async || self.one(name).await["online"] == true).await;
        let id = self.one(name).await["id"].as_str().unwrap().to_string();
        self.hub.admin.post("/devices/access", json!({"ids": [id], "enabled": true})).await;
        // Nobody uses this computer, but the runner's own programs may.
        self.rules(&id, |r| {
            r["pause_on_user"] = json!(false);
            r["approval"] = json!("never");
        })
        .await;
        id
    }
    async fn one(&self, name: &str) -> Value {
        self.hub.admin.get("/computers").await["computers"].as_array().unwrap().iter().find(|c| c["name"] == name).cloned().unwrap_or_default()
    }
    async fn rules(&self, id: &str, f: impl FnOnce(&mut Value)) {
        let all = self.hub.admin.get("/computers").await;
        let mut r = all["computers"].as_array().unwrap().iter().find(|c| c["id"] == id).unwrap()["rules"].clone();
        f(&mut r);
        let (s, v) = self.hub.admin.call(Method::PATCH, &format!("/computers/{id}"), Some(json!({"rules": r}))).await;
        assert_eq!(s, 200, "{v}");
    }
    async fn tool(&self, name: &str, a: Value) -> Value {
        let r = say(&self.c, name, a).await;
        // A picture has no text, so this is only the text before it.
        serde_json::from_str(&r).unwrap_or_else(|_| panic!("{name}: {r}"))
    }
    async fn run(&self, computer: &str, actions: Value) -> Value {
        self.tool("computer_execute", json!({"computer_id": computer, "actions": actions})).await
    }
    async fn ok(&self, computer: &str, actions: Value) -> Value {
        let v = self.run(computer, actions).await;
        if v["ok"] != true {
            // What was on the screen helps to understand it.
            let s = self.tool("computer_state", json!({"computer_id": computer})).await;
            picture(&self.c, computer).await;
            panic!("{v:#}\n{s:#}");
        }
        v
    }
    async fn fails(&self, computer: &str, actions: Value) -> (String, String) {
        let v = self.run(computer, actions).await;
        assert!(v["error"].is_object(), "should fail: {v}");
        (v["error"]["code"].as_str().unwrap().into(), v["error"]["message"].as_str().unwrap().into())
    }
    async fn open_lab(&self, computer: &str) {
        self.ok(computer, json!([{"action": "open_app", "name": exe("HKCUA_LAB")}, {"action": "wait_for_window", "title": "HKCUA Lab"}])).await;
    }
    /// The first line of the test program, which says what happened.
    async fn said(&self, computer: &str, want: &str) {
        self.ok(computer, json!([{"action": "wait_for", "element": {"name": want, "role": "text", "window": "HKCUA Lab"}, "timeout_ms": 3000}])).await;
    }
    async fn mood(&self, name: &str, want: &str) {
        eventually(want, async || self.one(name).await["status"]["mood"] == want).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "controls the desktop"]
async fn native_programs() {
    let mut d = Desk::new().await;
    let id = d.pair("desk").await;
    let info = d.one("desk").await["info"].clone();
    println!("{info:#}");
    assert!(info["os"].as_str().unwrap().contains("Windows") && info["monitors"][0]["width"].as_u64().unwrap() >= 800 && info["hotkey"] == true, "{info}");
    assert_eq!(d.fails("desk", json!([{"action": "open_app", "name": "no-such-program-xyz"}])).await.0, "not_found");

    // One call for a whole task, in two scripts.
    let v = d
        .ok(
            "desk",
            json!([
                {"action": "open_app", "name": exe("HKCUA_LAB")},
                {"action": "wait_for_window", "title": "HKCUA Lab"},
                {"action": "type", "text": "Ada مرحبا 😀", "target": {"name": "Name", "role": "edit"}},
                {"action": "type", "text": "first line\nsecond line", "target": {"name": "Notes", "role": "edit"}},
                {"action": "click", "target": "Save"},
                {"action": "wait_for", "element": {"name": "Saved 1", "role": "text"}},
                {"action": "read", "target": {"name": "Saved 1", "role": "text"}},
                {"action": "read", "target": {"name": "Notes", "role": "edit"}}
            ]),
        )
        .await;
    println!("{v}");
    assert_eq!(v["results"][0]["result"], "Saved 1: Ada مرحبا 😀", "{v}");
    assert_eq!(v["results"][1]["result"], "first line\nsecond line", "{v}");
    assert_eq!((&v["state"]["app"], &v["state"]["title"]), (&json!("lab.exe"), &json!("HKCUA Lab")), "{v}");

    // Conditions, waiting for events, and repeating.
    let v = d
        .ok(
            "desk",
            json!([
                {"action": "click", "target": "Later"},
                {"action": "click", "target": "Ready"},
                {"action": "wait_for", "element": {"name": "Ready was pressed"}},
                {"action": "if", "test": {"element": {"name": "Ready was pressed"}}, "then": [{"action": "click", "target": "Save as"}], "else": [{"action": "click", "target": "Ask"}]},
                {"action": "wait_for", "element": {"name": "Saved as", "role": "text"}},
                {"action": "repeat", "times": 3, "steps": [{"action": "click", "target": "Save"}]},
                {"action": "wait_for", "element": {"name": "Saved 4", "role": "text"}},
                {"action": "click", "target": "Ask", "if": {"window": "Not there"}},
                {"action": "click", "target": "Nothing like this", "timeout_ms": 100, "optional": true},
                {"action": "wait_for", "last_ok": false}
            ]),
        )
        .await;
    println!("{v}");
    assert!(v["results"].as_array().unwrap().iter().any(|n| n["skipped"] == true) && v["results"].to_string().contains("Nothing like this"), "{v}");

    // Every kind of control.
    d.ok("desk", json!([{"action": "toggle", "target": "Agree", "on": true}])).await;
    d.ok("desk", json!([{"action": "toggle", "target": "Agree", "on": true}, {"action": "verify", "element": {"name": "Agree", "role": "checkbox"}}])).await;
    d.ok("desk", json!([{"action": "set_value", "target": {"name": "Color", "role": "combobox"}, "value": "Green"}])).await;
    d.said("desk", "Green").await;
    d.ok("desk", json!([{"action": "click", "target": {"name": "Entry 150", "role": "listitem"}}])).await;
    d.said("desk", "Picked 150").await;
    d.ok("desk", json!([{"action": "set_value", "target": {"name": "Name", "role": "edit"}, "value": "سلام"}, {"action": "click", "target": "Save"}])).await;
    d.said("desk", "Saved 5: سلام").await;
    d.ok("desk", json!([{"action": "type", "text": "new", "clear": true, "enter": false, "target": {"name": "Name", "role": "edit"}}, {"action": "key", "keys": "ctrl+a ctrl+c"}, {"action": "clipboard_get"}])).await;
    let v = d.ok("desk", json!([{"action": "clipboard_set", "text": "نص from the clipboard\nline 2"}, {"action": "click", "target": {"name": "Notes", "role": "edit"}}, {"action": "key", "keys": "ctrl+home ctrl+shift+end ctrl+v"}, {"action": "wait_for", "element": {"name": "Notes", "role": "edit"}, "text": "line 2"}, {"action": "read", "target": {"name": "Notes", "role": "edit"}}, {"action": "clipboard_get"}])).await;
    assert_eq!(
        (&v["results"][0]["result"], &v["results"][1]["result"]),
        (&json!("نص from the clipboard\nline 2"), &json!("نص from the clipboard\nline 2")),
        "{v}"
    );

    let v = d.ok("desk", json!([{"action": "type", "text": "only this", "clear": true, "target": {"name": "Notes", "role": "edit"}}, {"action": "read", "target": {"name": "Notes", "role": "edit"}}])).await;
    assert_eq!(v["results"].as_array().unwrap().last().unwrap()["result"], "only this", "{v}");

    // A window that asks something, and passwords that are never read.
    d.ok("desk", json!([{"action": "click", "target": "Ask"}, {"action": "wait_for_window", "title": "Lab question"}, {"action": "click", "target": {"name": "Yes", "role": "button"}}, {"action": "wait_for_window", "title": "Lab question", "gone": true}])).await;
    d.said("desk", "Answer: yes").await;
    d.ok("desk", json!([{"action": "type", "text": "hunter2", "target": {"name": "Secret", "role": "edit"}}])).await;
    assert_eq!(d.fails("desk", json!([{"action": "read", "target": {"name": "Secret", "role": "edit"}}])).await.0, "not_allowed");
    let s = d.tool("computer_state", json!({"computer_id": "desk", "include": ["windows", "elements", "monitors"]})).await;
    println!("{s:#}");
    assert!(!s.to_string().contains("hunter2") && s["elements"].as_str().unwrap().contains("button \"Save\""), "{s}");
    let e = s["elements"].as_str().unwrap().lines().find(|l| l.ends_with("button \"Save as\"")).unwrap().split(' ').next().unwrap().to_string();
    d.ok("desk", json!([{"action": "click", "target": e}])).await;
    d.said("desk", "Saved as").await;
    let (code, _) = d.fails("desk", json!([{"action": "click", "target": "e999999"}])).await;
    assert_eq!(code, "stale");

    // The mouse, in screen pixels.
    d.ok("desk", json!([{"action": "window", "op": "move", "title": "HKCUA Lab", "x": 30, "y": 20, "width": 780, "height": 600}, {"action": "wait_idle"}]))
        .await;
    let s = d.tool("computer_state", json!({"computer_id": "desk", "include": ["windows"]})).await;
    let a = s["windows"].as_array().unwrap().iter().find(|w| w["title"] == "HKCUA Lab").unwrap()["area"].clone();
    assert_eq!((a[0].as_i64().unwrap(), a[1].as_i64().unwrap(), a[2].as_i64().unwrap()), (30, 20, 780), "{a}");
    let (x, y) = (500, 450);
    d.ok("desk", json!([{"action": "drag", "from": {"x": x, "y": y}, "to": {"x": x + 90, "y": y + 30}}])).await;
    d.said("desk", "Dragged 90 30").await;
    d.ok("desk", json!([{"action": "click", "target": {"x": x, "y": y}, "button": "right"}])).await;
    d.said("desk", "Right").await;
    d.ok("desk", json!([{"action": "click", "target": {"x": x, "y": y}}, {"action": "scroll", "dy": 2, "target": {"x": x, "y": y}}])).await;
    d.said("desk", "Wheel -").await;

    // Pictures.
    let r = call(&d.c, "computer_screenshot", json!({"computer_id": "desk"})).await.unwrap();
    let head: Value = serde_json::from_str(&text(&r)).unwrap();
    println!("{head}");
    use base64::Engine;
    let img = base64::engine::general_purpose::STANDARD.decode(&r.content.iter().find_map(|c| c.as_image()).unwrap().data).unwrap();
    assert!(img.starts_with(&[0xFF, 0xD8]) && img.len() > 5000, "{} bytes", img.len());
    if let Ok(dir) = std::env::var("HKCUA_PICTURES") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(PathBuf::from(dir).join("desktop.jpg"), &img).unwrap();
    }
    let v = d.tool("computer_screenshot", json!({"computer_id": "desk", "window": "HKCUA Lab"})).await;
    assert_eq!(v["size"][0], 780, "{v}");
    let again = d.tool("computer_screenshot", json!({"computer_id": "desk", "window": "HKCUA Lab", "unless": v["hash"]})).await;
    assert_eq!(again["same"], true, "{again}");
    let v = d.tool("computer_screenshot", json!({"computer_id": "desk", "region": [10, 10, 100, 50]})).await;
    assert_eq!(v["area"], json!([10, 10, 100, 50]));

    // Rules about programs.
    for n in ["cmd", "powershell", "regedit"] {
        assert_eq!(d.fails("desk", json!([{"action": "open_app", "name": n}])).await.0, "blocked_app");
    }
    assert_eq!(d.fails("desk", json!([{"action": "key", "keys": "win+r"}])).await.0, "blocked_app");
    d.rules(&id, |r| r["blocked_apps"] = json!(["lab.exe"])).await;
    for a in [
        json!({"action": "type", "text": "x"}),
        json!({"action": "click", "target": "Save"}),
        json!({"action": "click", "target": {"x": x, "y": y}}),
        json!({"action": "read", "target": "Save"}),
    ] {
        assert_eq!(d.fails("desk", json!([a])).await.0, "blocked_app", "{a}");
    }
    d.rules(&id, |r| r["blocked_apps"] = json!([])).await;
    // A command window that somebody else opened is out of reach too.
    // Started like by a person: with the input of this test it would end at once.
    let start = "(Start-Process cmd -ArgumentList '/k title HKCUA shell' -PassThru).Id";
    let shell = Command::new("powershell").args(["-NoProfile", "-Command", start]).output().unwrap();
    let shell = String::from_utf8(shell.stdout).unwrap().trim().to_string();
    d.ok("desk", json!([{"action": "wait_for_window", "title": "HKCUA shell", "timeout_ms": 10000}])).await;
    let (code, why) = d.fails("desk", json!([{"action": "focus_window", "title": "HKCUA shell"}, {"action": "type", "text": "exit"}])).await;
    assert!(code == "blocked_app", "{code}: {why}");
    // By its process. Ending it by its title also ended the program that had started these tests on Windows 11.
    assert!(Command::new("taskkill").args(["/f", "/pid", &shell]).status().unwrap().success(), "{shell}");

    d.ok("desk", json!([{"action": "close_app", "name": "lab"}])).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "controls the desktop"]
async fn notepad() {
    let mut d = Desk::new().await;
    d.pair("desk").await;
    d.ok("desk", json!([{"action": "open_app", "name": "notepad"}, {"action": "type", "text": "Hello from HKCUA, مرحبا بكم"}])).await;
    // A new Notepad of Windows 11 explains itself in front of the text, and hides the text from other programs until then.
    // The note comes in with a movement, so a first click can miss it, as that of a person can.
    for i in 1..=5 {
        let v = d.run("desk", json!([{"action": "click", "target": "Got it", "timeout_ms": 2000}])).await;
        if v["ok"] != true {
            break;
        }
        println!("closed the note of Notepad, click {i}: {v}");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let v =
        d.ok("desk", json!([{"action": "wait_for", "element": {"role": "edit"}, "text": "مرحبا بكم"}, {"action": "read", "target": {"role": "edit"}}])).await;
    println!("{v}");
    assert_eq!(v["results"].as_array().unwrap().iter().rev().find(|r| r["action"] == "read").unwrap()["result"], "Hello from HKCUA, مرحبا بكم");
    assert_eq!(v["state"]["app"], "notepad.exe");
    // More after it, and a long text in place of it.
    let long = "The quick brown fox, الثعلب البني السريع. ".repeat(15);
    let read = json!({"action": "read", "target": {"role": "edit"}});
    let v = d.ok("desk", json!([{"action": "type", "text": " and more, و المزيد"}, read, {"action": "type", "text": long, "clear": true}, {"action": "type", "text": "end"}, read])).await;
    println!("{v}");
    let seen: Vec<&str> = v["results"].as_array().unwrap().iter().filter(|r| r["action"] == "read").map(|r| r["result"].as_str().unwrap()).collect();
    assert_eq!(seen, ["Hello from HKCUA, مرحبا بكم and more, و المزيد", &format!("{long}end")]);
    d.ok("desk", json!([{"action": "close_app", "name": "notepad", "force": true}])).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "controls the desktop"]
async fn stopping_pausing_and_people() {
    let mut d = Desk::new().await;
    let id = d.pair("desk").await;
    d.open_lab("desk").await;
    let endless = json!([{"action": "repeat", "times": 100, "steps": [{"action": "type", "text": "x".repeat(2000), "target": {"name": "Notes", "role": "edit"}, "clear": true}]}]);

    // The hotkey stops at once, also in the middle of typing, and only a person lets the work go on.
    let (mut times, mut after) = (vec![], vec![]);
    let notes = json!([{"action": "read", "target": {"name": "Notes", "role": "edit"}}]);
    for _ in 0..5 {
        let (v, at) = tokio::join!(async { (d.run("desk", endless.clone()).await, now_us()) }, async {
            tokio::time::sleep(Duration::from_millis(1200)).await;
            tokio::task::spawn_blocking(|| lab("hotkey").trim().parse::<u128>().unwrap()).await.unwrap()
        });
        let (v, ended) = v;
        assert_eq!(v["error"]["code"], "stopped", "{v}");
        times.push((ended - at) as f64 / 1000.0);
        d.mood("desk", "stopped").await;
        assert_eq!(d.fails("desk", json!([{"action": "wait", "ms": 1}])).await.0, "stopped");
        d.hub.admin.post(&format!("/computers/{id}/control"), json!({"action": "resume"})).await;
        d.mood("desk", "ready").await;
        // Nothing goes on appearing.
        let mut seen = vec![];
        for _ in 0..2 {
            let v = d.ok("desk", notes.clone()).await;
            seen.push(v["results"][0]["result"].as_str().unwrap().len());
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        after.push(seen[1] as i64 - seen[0] as i64);
    }
    println!("BENCH emergency stop, from the key press to the app's answer, ms: {times:.1?}");
    println!("BENCH letters that were on their way when it stopped: {after:?}");
    assert!(after.iter().all(|a| *a <= 80), "letters that appeared later: {after:?}");
    // No key hangs: a letter after it is a letter.
    d.ok("desk", json!([{"action": "type", "text": "ab", "target": {"name": "Name", "role": "edit"}, "clear": true}, {"action": "click", "target": "Save"}]))
        .await;
    d.said("desk", ": ab").await;

    // The agent waits while a person uses the computer.
    d.rules(&id, |r| {
        r["pause_on_user"] = json!(true);
        r["user_quiet_ms"] = json!(1500);
    })
    .await;
    tokio::time::sleep(Duration::from_millis(1600)).await;
    let t = Instant::now();
    let (v, ()) = tokio::join!(
        d.ok("desk", json!([{"action": "wait", "ms": 600}, {"action": "click", "target": "Save"}, {"action": "wait_for", "element": {"name": "Saved 2"}}])),
        async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            tokio::task::spawn_blocking(|| drop(lab("nudge"))).await.unwrap();
            d.mood("desk", "waiting").await;
        }
    );
    assert!(t.elapsed() > Duration::from_millis(1700), "{:?} {v}", t.elapsed());
    d.rules(&id, |r| r["pause_on_user"] = json!(false)).await;

    // Pause holds the work, and resume lets it go on.
    let t = Instant::now();
    let (v, ()) = tokio::join!(d.ok("desk", json!([{"action": "wait", "ms": 500}, {"action": "click", "target": "Save"}])), async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        d.tool("computer_control", json!({"computer_id": "desk", "action": "pause"})).await;
        d.mood("desk", "paused").await;
        tokio::time::sleep(Duration::from_millis(900)).await;
        d.tool("computer_control", json!({"computer_id": "desk", "action": "resume"})).await;
    });
    assert!(t.elapsed() > Duration::from_millis(1000), "{v}");
    d.said("desk", "Saved 3").await;

    // An app ends its own work, and time limits hold.
    let (v, _) = tokio::join!(d.run("desk", endless.clone()), async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        d.tool("computer_stop", json!({"computer_id": "desk"})).await
    });
    assert_eq!(v["error"]["code"], "cancelled", "{v}");
    let v = d.tool("computer_execute", json!({"computer_id": "desk", "actions": endless, "timeout_secs": 1})).await;
    assert_eq!(v["error"]["code"], "timeout", "{v}");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "controls the desktop"]
async fn connection_comes_back() {
    let mut d = Desk::new().await;
    d.pair("desk").await;
    d.open_lab("desk").await;
    d.ok("desk", json!([{"action": "click", "target": "Save"}])).await;
    // The hub ends in the middle of a request.
    let dir = d.hub.dir.clone();
    let port = d.hub.port;
    let hub = d.hub.proc.take();
    let work = d.c.call_tool(
        rmcp::model::CallToolRequestParams::new("computer_execute")
            .with_arguments(args(json!({"computer_id": "desk", "actions": [{"action": "wait", "ms": 1500}, {"action": "click", "target": "Save"}]}))),
    );
    let ((), _) = tokio::join!(
        async {
            tokio::time::sleep(Duration::from_millis(500)).await;
            drop(hub);
        },
        tokio::time::timeout(Duration::from_secs(5), work)
    );
    tokio::time::sleep(Duration::from_millis(1500)).await;
    d.hub.proc = Some(start(&dir, port));
    wait_healthy(d.hub.base()).await;
    let t = Instant::now();
    eventually("the agent to come back", async || d.one("desk").await["online"] == true).await;
    println!("BENCH back after a restart of the hub, ms: {}", t.elapsed().as_millis());
    let key = d.hub.key(json!({"name": "again"})).await;
    d.c = d.hub.mcp("", &key).await;
    // The click after the lost connection did not happen, and is not made up for.
    d.ok("desk", json!([{"action": "click", "target": "Save"}])).await;
    d.said("desk", "Saved 2").await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "controls the desktop"]
async fn two_agents_and_a_certificate_of_the_hub() {
    let mut d = Desk::new().await;
    d.pair("one").await;
    d.pair("two").await;
    let l = d.tool("computer_list", json!({})).await;
    assert_eq!(l["computers"].as_array().unwrap().iter().filter(|c| c["online"] == true).count(), 2, "{l}");
    let t = Instant::now();
    let wait = json!([{"action": "wait", "ms": 800}]);
    tokio::join!(d.ok("one", wait.clone()), d.ok("two", wait.clone()));
    assert!(t.elapsed() < Duration::from_millis(1500), "they work at the same time: {:?}", t.elapsed());
    // A screen has one mouse, so they take turns here.
    d.open_lab("one").await;
    d.ok("two", json!([{"action": "click", "target": "Save"}])).await;
    d.said("one", "Saved 1").await;

    // A hub with a certificate that Windows does not trust: only with the fingerprint that the dashboard shows.
    let mut n = d.hub.admin.get("/settings").await["settings"]["network"].clone();
    let port = free_port();
    n["port"] = json!(port);
    n["tls"] = json!("self_signed");
    let c = d.hub.admin.post("/network/apply", json!({"network": n})).await;
    let secure = format!("https://127.0.0.1:{port}");
    wait_healthy(&secure).await;
    let admin = User { base: secure.clone(), ..d.hub.admin.clone() };
    admin.post("/network/confirm", json!({"id": c["id"]})).await;
    let p = admin.post("/computers/pairing", json!({})).await;
    let (code, print) = (p["code"].as_str().unwrap().to_string(), p["fingerprint"].as_str().unwrap().to_string());
    let online = async |n: &str| admin.get("/computers").await["computers"].as_array().unwrap().iter().any(|c| c["name"] == n && c["online"] == true);
    d.start("wrong", &["--tray", "--hub", &secure, "--code", &code, "--name", "wrong", "--fingerprint", &"ab".repeat(32)]);
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert!(!online("wrong").await, "a wrong fingerprint must not connect");
    d.start("three", &["--tray", "--hub", &secure, "--code", &code, "--name", "three", "--fingerprint", &print]);
    eventually("the agent to connect over https", async || online("three").await).await;
}

const PAGE: &str = r#"<!doctype html><title>Shop</title><style>#far{margin-top:3000px}</style>
<h1>Order</h1><label>Full name <input id=name></label><label>Password <input type=password></label>
<label><input type=checkbox id=news> Newsletter</label>
<label>Size <select id=size><option>Small<option>Large</select></label><button onclick="go()">Send order</button><p id=out role=status></p>
<a href="/two">Second page</a><button id=far onclick="document.title='Far'">Far away</button>
<script>function go(){out.textContent='Wait';setTimeout(()=>out.textContent=`Thanks ${name_()} ${size.value} ${news.checked}`,400)}function name_(){return document.getElementById('name').value}</script>"#;

#[tokio::test(flavor = "multi_thread")]
#[ignore = "controls the desktop"]
async fn browsers() {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let site = format!("http://{}", l.local_addr().unwrap());
    let app = axum::Router::new()
        .route("/", axum::routing::get(|| async { axum::response::Html(PAGE) }))
        .route("/two", axum::routing::get(|| async { axum::response::Html("<title>Second</title><p>The second page</p>") }));
    tokio::spawn(async move { axum::serve(l, app).await });
    let mut d = Desk::new().await;
    d.pair("desk").await;
    assert_eq!(d.fails("desk", json!([{"action": "browser_open", "url": "file:///c:/windows/win.ini"}])).await.0, "not_allowed");
    let mut tried = 0;
    for b in ["chrome", "edge"] {
        let v = d.run("desk", json!([{"action": "browser_open", "url": site, "browser": b, "timeout_ms": 60000}])).await;
        if v["error"]["message"].as_str().is_some_and(|m| m.contains("is not installed")) {
            println!("{b} is not installed here");
            continue;
        }
        assert_eq!(v["ok"], true, "{b}: {v}");
        tried += 1;
        let t = Instant::now();
        let v = d
            .ok(
                "desk",
                json!([
                    {"action": "type", "text": "Ada مرحبا", "target": {"name": "Full name"}},
                    {"action": "toggle", "target": {"name": "Newsletter", "role": "checkbox"}, "on": true},
                    {"action": "set_value", "target": {"selector": "#size"}, "value": "Large"},
                    {"action": "click", "target": "Send order"},
                    {"action": "wait_for", "element": {"name": "Thanks"}},
                    {"action": "read", "target": {"selector": "#out"}},
                    {"action": "click", "target": "Far away"},
                    {"action": "browser_eval", "script": "document.title + ' ' + (1 + 1)"},
                    {"action": "click", "target": {"name": "Second page", "role": "link"}},
                    {"action": "wait_for", "url": "/two"},
                    {"action": "browser_back"},
                    {"action": "browser_open", "url": format!("{site}/two"), "new_tab": true},
                    {"action": "browser_tabs"},
                    {"action": "browser_tab", "tab": "Second", "close": true}
                ]),
            )
            .await;
        println!("BENCH a form in {b}, 14 actions, ms: {}\n{v}", t.elapsed().as_millis());
        assert_eq!(v["results"][0]["result"], "Thanks Ada مرحبا Large true", "{v}");
        assert_eq!(v["results"][1]["result"], "Far 2", "{v}");
        let s = d.tool("computer_state", json!({"computer_id": "desk", "include": ["browser"]})).await;
        assert!(s["page"]["elements"].as_str().unwrap().contains("button \"Send order\""), "{s}");
        // The same page without the protocol, as with a person's own browser: through UI Automation and the mouse.
        let v = d.tool("computer_execute", json!({"computer_id": "desk", "mode": "native", "actions": [{"action": "click", "target": {"name": "Send order", "role": "button"}, "timeout_ms": 15000}, {"action": "wait_for", "element": {"name": "Thanks"}, "timeout_ms": 8000}]})).await;
        println!("{b} natively: {v}");
        assert_eq!(v["ok"], true, "{b}: {v}");
    }
    assert!(tried > 0, "no browser to test with");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "controls the desktop"]
async fn live_view_and_manual_control() {
    let mut d = Desk::new().await;
    let id = d.pair("desk").await;
    d.open_lab("desk").await;
    d.ok("desk", json!([{"action": "window", "op": "move", "title": "HKCUA Lab", "x": 30, "y": 20, "width": 780, "height": 600}])).await;
    let r = client().post(format!("{}/api/v1/auth/login", d.hub.base())).json(&json!({"username": "admin", "password": PASSWORD})).send().await.unwrap();
    let who = r.headers().get_all("set-cookie").iter().map(|c| c.to_str().unwrap().split(';').next().unwrap().to_string()).collect::<Vec<_>>().join("; ");
    let csrf = r.json::<Value>().await.unwrap()["csrf"].clone();
    let mut r = format!("{}/api/v1/computers/{id}/screen", d.hub.base().replace("http", "ws")).into_client_request().unwrap();
    r.headers_mut().insert("cookie", who.parse().unwrap());
    let mut s = tokio_tungstenite::connect_async(r).await.unwrap().0;
    let order = |v: Value| Message::Text(v.to_string().into());
    s.send(order(json!({"csrf": csrf}))).await.unwrap();
    s.send(order(json!({"profile": "ultra_fast"}))).await.unwrap();
    let mut n = 0usize;
    let (mut bytes, mut whole, mut capture, mut encode) = (0, 0, vec![], vec![]);
    let started = Instant::now();
    let mut manual = false;
    // Moves the pointer by hand, so that there is something to see.
    while started.elapsed() < Duration::from_secs(8) {
        let Ok(Some(Ok(m))) = tokio::time::timeout(Duration::from_millis(500), s.next()).await else { continue };
        if let Message::Binary(b) = m {
            let k = u32::from_le_bytes(b[..4].try_into().unwrap()) as usize;
            let head: Value = serde_json::from_slice(&b[4..4 + k]).unwrap();
            n += 1;
            bytes += b.len();
            whole += usize::from(head["whole"] == true);
            capture.push(head["capture_us"].as_f64().unwrap() / 1000.0);
            encode.push(head["encode_us"].as_f64().unwrap() / 1000.0);
            s.send(order(json!({"shown": head["seq"]}))).await.unwrap();
        }
        if !manual {
            s.send(order(json!({"manual": true}))).await.unwrap();
            manual = true;
        }
        s.send(order(json!({"hands": [{"k": "move", "x": 0.2 + 0.4 * (n % 50) as f64 / 50.0, "y": 0.8}]}))).await.unwrap();
    }
    capture.sort_by(f64::total_cmp);
    encode.sort_by(f64::total_cmp);
    println!(
        "BENCH live view: {n} pictures in 8 s, {whole} whole, {} KB, capture p50 {:.1} p95 {:.1} ms (0: only the pointer moved), encode p50 {:.1} p95 {:.1} ms",
        bytes / 1024,
        capture[n / 2],
        capture[n * 95 / 100],
        encode[n / 2],
        encode[n * 95 / 100]
    );
    assert!(n > 20 && whole < n / 2, "{n} pictures, {whole} whole");
    assert_eq!(d.fails("desk", json!([{"action": "wait", "ms": 1}])).await.0, "manual_control");
    // A click and a key by hand.
    let before = d.tool("computer_state", json!({"computer_id": "desk", "include": ["windows"]})).await;
    let m = d.one("desk").await["info"]["monitors"][0].clone();
    let (x, y) = ((30.0 + 280.0) / m["width"].as_f64().unwrap(), (20.0 + 82.0) / m["height"].as_f64().unwrap());
    let b = |down| json!({"k": "button", "x": x, "y": y, "button": "left", "down": down});
    let k = |c: &str, down| json!({"k": "key", "code": c, "down": down});
    s.send(order(json!({"hands": [b(true), b(false), k("ShiftLeft", true), k("KeyH", true), k("KeyH", false), k("ShiftLeft", false), k("KeyI", true), k("KeyI", false), {"k": "text", "text": "é"}]}))).await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let after = d.tool("computer_state", json!({"computer_id": "desk", "include": ["windows"]})).await;
    drop(s);
    eventually("the work to go on", async || d.run("desk", json!([{"action": "wait", "ms": 1}])).await["ok"] == true).await;
    let v = d.ok("desk", json!([{"action": "read", "target": {"name": "Name", "role": "edit"}}])).await;
    assert_eq!(v["results"][0]["result"], "Hié", "{v}\nbefore: {before}\nafter: {after}");
}

/// What an administrator sees of the sign-in screen, to understand why it did not answer.
fn sign_in_screen(tmp: &std::path::Path) -> String {
    let (script, out) = (tmp.join("look.ps1"), tmp.join("look.txt"));
    let look = r#"$(
        Get-Process LogonUI | ForEach-Object { "$($_.Id) in $($_.SessionId) since $($_.StartTime): $(($_.Modules | Where-Object ModuleName -like 'hkcua*').FileName)" }
        [IO.Directory]::GetFiles('\\.\pipe\') | Where-Object { $_ -like '*hkcua*' }
        (Get-ItemProperty 'HKLM:\SOFTWARE\Classes\CLSID\{5B1D6D0C-7F0E-4A53-9C5E-2F6A1E0B7D43}\InprocServer32').'(default)'
        Get-ChildItem 'C:\Program Files\HKCUA' | ForEach-Object { "$($_.Name) $($_.Length)" }
        (Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Session Manager').PendingFileRenameOperations
        Get-WinEvent -FilterHashtable @{ LogName = 'Application'; Level = 1, 2; StartTime = (Get-Date).AddMinutes(-10) } | ForEach-Object { "$($_.TimeCreated) $($_.Message)" }
    ) *>&1 | Out-File -Encoding utf8 -FilePath "#;
    std::fs::write(&script, format!("{look}'{}'", out.display())).unwrap();
    let run = format!(
        "Start-Process powershell -ArgumentList '-NoProfile -ExecutionPolicy Bypass -File \"{}\"' -Verb RunAs -WindowStyle Hidden -Wait",
        script.display()
    );
    let _ = Command::new("powershell").args(["-NoProfile", "-Command", &run]).output();
    std::fs::read_to_string(out).unwrap_or_default()
}

/// Somebody uses this computer over Remote Desktop and closes it. The desktop then has no screen, and the computer's own
/// screen waits for anybody to sign in. HKCUA_VISITOR is an address where the test asks for such a visit.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "locks the desktop"]
async fn a_visitor_and_remote_unlock() {
    let (Ok(password), Ok(visitor)) = (std::env::var("HKCUA_PASSWORD"), std::env::var("HKCUA_VISITOR")) else {
        return println!("SKIPPED: nobody comes over Remote Desktop");
    };
    let mut d = Desk::new().await;
    let id = d.pair("desk").await;
    d.rules(&id, |r| {
        r["unlock_approval"] = json!(false);
        r["relock_secs"] = json!(20);
        r["permissions"]["unlock"] = json!(true);
    })
    .await;
    let control = async |action: &str| d.tool("computer_control", json!({"computer_id": "desk", "action": action})).await;
    let sessions = || {
        let o = Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                "quser; Get-Process LogonUI, LockApp -ErrorAction SilentlyContinue | Format-Table Name, Id, SessionId | Out-String",
            ])
            .output()
            .unwrap();
        println!("{}", String::from_utf8_lossy(&o.stdout));
    };
    for round in ["the add-on is newer than the sign-in screen", "the add-on was there first", "a second time"] {
        client().put(&visitor).body("please").send().await.unwrap().error_for_status().unwrap();
        // The visitor takes the desktop along, stays a moment, and leaves it locked.
        tokio::time::sleep(Duration::from_secs(35)).await;
        println!("{round}:");
        sessions();
        d.mood("desk", "locked").await;
        if round.contains("newer") {
            let f = d.tmp.path().join("password.txt");
            std::fs::write(&f, &password).unwrap();
            let mut c = tokio::process::Command::new(exe("HKCUA_EXE"));
            let c = c.args(["--unlock-on", "--password-file"]).arg(&f).arg("--quiet").env("HKCUA_DIR", d.tmp.path().join("desk")).kill_on_drop(true);
            let code = tokio::time::timeout(Duration::from_secs(60), c.status()).await.expect("the setup to end").unwrap().code();
            std::fs::remove_file(f).unwrap();
            assert_eq!(code, Some(0));
            eventually("ready", async || d.one("desk").await["info"]["unlock"] == "ready").await;
            tokio::time::sleep(Duration::from_secs(8)).await;
            sessions();
        }
        let t = Instant::now();
        let v = control("unlock").await;
        println!("BENCH unlock, without a screen, ms: {}\n{v}", t.elapsed().as_millis());
        sessions();
        assert_eq!(v["ok"], true, "{v}");
        d.mood("desk", "ready").await;
        d.open_lab("desk").await;
        let v = d.ok("desk", json!([{"action": "type", "text": "After the visit", "target": {"name": "Name", "role": "edit"}, "clear": true}, {"action": "read", "target": {"name": "Name", "role": "edit"}}])).await;
        assert_eq!(v["results"][0]["result"], "After the visit", "{v}");
        d.ok("desk", json!([{"action": "close_app", "name": "lab"}])).await;
        // Locked again after the work, now on the computer's own screen, and unlocked there as usual.
        let t = Instant::now();
        while d.one("desk").await["status"]["mood"] != "locked" {
            assert!(t.elapsed() < Duration::from_secs(40), "it did not lock again");
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
        let v = control("unlock").await;
        assert_eq!(v["ok"], true, "{v}");
    }
    // The next test starts without it, and with a desktop that a person unlocked: the agent locks the hub's when it ends,
    // and a sign-in screen that is open by then does not know what is set up later.
    control("lock").await;
    d.mood("desk", "locked").await;
    client().put(std::env::var("HKCUA_TYPIST").unwrap()).body("please").send().await.unwrap().error_for_status().unwrap();
    d.mood("desk", "ready").await;
    let mut c = Command::new(exe("HKCUA_EXE"));
    assert!(c.args(["--unlock-off", "--quiet"]).env("HKCUA_DIR", d.tmp.path().join("desk")).status().unwrap().success());
}

/// Locks the desktop and signs in again through the add-on for Windows' sign-in screen. It needs the password of the
/// person who runs it (HKCUA_PASSWORD), and changes it. HKCUA_TYPIST is an address where the test asks somebody at the
/// keyboard to type the password.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "locks the desktop"]
async fn remote_unlock() {
    let Ok(password) = std::env::var("HKCUA_PASSWORD") else { return println!("SKIPPED: no HKCUA_PASSWORD") };
    let mut d = Desk::new().await;
    let id = d.pair("desk").await;
    if d.one("desk").await["info"]["unlock"] == "unsupported" {
        return println!("SKIPPED: this computer cannot load the add-on");
    }
    let state = async |want: &str| eventually(want, async || d.one("desk").await["info"]["unlock"] == want).await;
    let control = async |action: &str| d.tool("computer_control", json!({"computer_id": "desk", "action": action})).await;
    // The person at the computer. Nobody has to agree to administrator rights on a test computer.
    let person = async |args: Vec<String>| {
        let mut c = tokio::process::Command::new(exe("HKCUA_EXE"));
        let c = c.args(args).arg("--quiet").env("HKCUA_DIR", d.tmp.path().join("desk")).kill_on_drop(true);
        tokio::time::timeout(Duration::from_secs(60), c.status()).await.expect("the setup to end").unwrap().code().unwrap()
    };
    let set_up = async |p: &str| {
        let f = d.tmp.path().join("password.txt");
        std::fs::write(&f, p).unwrap();
        let r = person(vec!["--unlock-on".into(), "--password-file".into(), f.display().to_string()]).await;
        std::fs::remove_file(f).unwrap();
        r
    };
    let registered = || {
        let k = r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Authentication\Credential Providers\{5B1D6D0C-7F0E-4A53-9C5E-2F6A1E0B7D43}";
        Command::new("reg").args(["query", k]).output().unwrap().status.success()
    };
    let unlock = async |what: &str| {
        // As in real use, the sign-in screen has been there for a while.
        tokio::time::sleep(Duration::from_secs(5)).await;
        let t = Instant::now();
        let v = control("unlock").await;
        println!("BENCH unlock, {what}, ms: {}\n{v}", t.elapsed().as_millis());
        if v["ok"] != true {
            // Who was in front, and whether the sign-in screen has the add-on.
            println!("{}", d.one("desk").await["status"]);
            for args in [["/m", "hkcua*"], ["/fi", "imagename eq LogonUI.exe"], ["/fi", "imagename eq LockApp.exe"]] {
                println!("{}", String::from_utf8_lossy(&Command::new("tasklist").args(args).output().unwrap().stdout));
            }
            println!("{}", sign_in_screen(d.tmp.path()));
        }
        v
    };

    // Off on both sides until people turn it on.
    d.rules(&id, |r| {
        r["unlock_approval"] = json!(false);
        r["relock_secs"] = json!(20);
    })
    .await;
    assert_eq!(control("unlock").await["error"]["code"], "not_allowed");
    d.rules(&id, |r| r["permissions"]["unlock"] = json!(true)).await;
    assert_eq!(control("unlock").await["error"]["code"], "unlock_not_set_up");
    assert_ne!(set_up("not the password").await, 0);
    assert!(!registered());
    assert_eq!(set_up(&password).await, 0);
    assert!(registered());
    state("ready").await;
    // The person who runs the agent cannot read it, not even encrypted.
    println!("{}", String::from_utf8_lossy(&Command::new("reg").args(["query", r"HKLM\SOFTWARE\HKCUA\Unlock", "/s"]).output().unwrap().stdout));

    // Locked: no work. Unlocked by an app: work. Quiet: locked again.
    assert_eq!(control("lock").await["ok"], true);
    d.mood("desk", "locked").await;
    let (code, why) = d.fails("desk", json!([{"action": "wait", "ms": 1}])).await;
    assert!(code == "locked" && why.contains("action unlock"), "{why}");
    let v = unlock("first").await;
    assert!(v["ok"] == true && v["locks_again_after_secs"] == 20, "{v}");
    d.open_lab("desk").await;
    let v = d.ok("desk", json!([{"action": "type", "text": "After the lock", "target": {"name": "Name", "role": "edit"}}, {"action": "read", "target": {"name": "Name", "role": "edit"}}, {"action": "wait", "ms": 25000}])).await;
    assert_eq!(v["results"][0]["result"], "After the lock", "{v}");
    let t = Instant::now();
    assert_eq!(d.one("desk").await["status"]["mood"], "ready", "work keeps it unlocked");
    while d.one("desk").await["status"]["mood"] != "locked" {
        assert!(t.elapsed() < Duration::from_secs(40), "it did not lock again");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    println!("locked again after {} s", t.elapsed().as_secs());
    assert!(t.elapsed() > Duration::from_secs(10));

    // An emergency stop locks at once, and then no app gets in.
    assert_eq!(unlock("again").await["ok"], true);
    d.hub.admin.post(&format!("/computers/{id}/control"), json!({"action": "stop"})).await;
    d.mood("desk", "stopped").await;
    assert_eq!(control("unlock").await["error"]["code"], "stopped");
    tokio::time::sleep(Duration::from_secs(3)).await;
    d.hub.admin.post(&format!("/computers/{id}/control"), json!({"action": "resume"})).await;
    d.mood("desk", "locked").await;

    // Signing in by hand works as before, with the add-on in place.
    if let Ok(typist) = std::env::var("HKCUA_TYPIST") {
        client().put(typist).body("please").send().await.unwrap().error_for_status().unwrap();
        d.mood("desk", "ready").await;
        println!("signed in by hand");
        // Nothing locks a computer that a person unlocked.
        tokio::time::sleep(Duration::from_secs(25)).await;
        assert_eq!(d.one("desk").await["status"]["mood"], "ready");
        control("lock").await;
        d.mood("desk", "locked").await;
    } else {
        assert_eq!(unlock("after a stop").await["ok"], true);
        control("lock").await;
        d.mood("desk", "locked").await;
    }

    // The password changed. One try, then it is forgotten, so that Windows does not lock the account.
    let new = "Bb2-changed-while-locked";
    let me = std::env::var("USERNAME").unwrap();
    // As with Ctrl+Alt+Del, so that what Windows encrypted for this person stays readable.
    let change = format!("([ADSI]'WinNT://./{me},user').ChangePassword('{password}', '{new}')");
    let run = |c: &str| Command::new("powershell").args(["-NoProfile", "-Command", c]).output().unwrap().status.success();
    // Some computers let only administrators change it.
    let reset = format!("$p = Start-Process net -ArgumentList 'user','{me}','{new}','/y' -Verb RunAs -WindowStyle Hidden -Wait -PassThru; exit $p.ExitCode");
    assert!(run(&change) || run(&reset), "the password did not change");
    let v = unlock("old password").await;
    assert_eq!(v["error"]["code"], "unlock_refused", "{v}");
    state("refused").await;
    assert_eq!(control("unlock").await["error"]["code"], "unlock_refused");
    assert_eq!(set_up(new).await, 0);
    state("ready").await;
    let v = unlock("new password").await;
    assert_eq!(v["ok"], true, "{v}");

    // Off: nothing of it is left.
    assert_eq!(person(vec!["--unlock-off".into()]).await, 0);
    state("off").await;
    assert!(!registered() && !Command::new("reg").args(["query", r"HKLM\SOFTWARE\HKCUA\Unlock"]).output().unwrap().status.success());
    assert_eq!(control("unlock").await["error"]["code"], "unlock_not_set_up");
    let h = d.hub.admin.get("/native/activity?manager=computer").await.to_string();
    assert!(h.contains("computer_unlock") && !h.contains(&password) && !h.contains(new));
}

/// Windows has started and nobody has signed in. This test runs as Windows itself, with the hub, and the hub signs two
/// accounts in, one after the other. HKCUA_ACCOUNTS is `name:password,name:password`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "only for a computer at its sign-in screen, as SYSTEM"]
async fn sign_in_before_anybody() {
    let Ok(accounts) = std::env::var("HKCUA_ACCOUNTS") else { return println!("SKIPPED: no HKCUA_ACCOUNTS") };
    let accounts: Vec<(&str, &str)> = accounts.split(',').map(|a| a.split_once(':').unwrap()).collect();
    let (one, two) = (accounts[0].0, accounts[1].0);
    let sessions = || {
        let look = "quser 2>&1 | Out-String; Get-Process LogonUI, HKCUA, explorer -ErrorAction SilentlyContinue | Format-Table Name, Id, SessionId, Path | Out-String -Width 200; Get-ItemProperty HKLM:\\SOFTWARE\\HKCUA\\Service | Out-String";
        let o = Command::new("powershell").args(["-NoProfile", "-Command", look]).output().unwrap();
        println!("{}", String::from_utf8_lossy(&o.stdout));
    };
    sessions();
    let mut d = Desk::new().await;
    // A person paired it before the restart.
    let id = d.pair("desk").await;
    d.rules(&id, |r| {
        r["unlock_approval"] = json!(false);
        r["relock_secs"] = json!(40);
        r["permissions"]["unlock"] = json!(true);
    })
    .await;
    let dir = d.tmp.path().join("desk");
    let agent = async |args: Vec<&str>| {
        let mut c = tokio::process::Command::new(exe("HKCUA_EXE"));
        let c = c.args(args).env("HKCUA_DIR", &dir).kill_on_drop(true);
        tokio::time::timeout(Duration::from_secs(90), c.status()).await.expect("it to end").unwrap().code().unwrap()
    };
    let add = async |name: &str, password: &str| {
        let f = d.tmp.path().join("password.txt");
        std::fs::write(&f, password).unwrap();
        agent(vec!["--sign-in-add", "--account", name, "--password-file", &f.display().to_string(), "--quiet"]).await
    };
    let there = |what: &[&str]| Command::new(what[0]).args(&what[1..]).output().unwrap().status.success();
    let service = ["sc", "query", "HKCUA"];
    assert_ne!(add(one, "not the password").await, 0);
    assert!(!there(&service));
    for (n, p) in &accounts {
        assert_eq!(add(n, p).await, 0);
    }
    let o = Command::new("sc").args(["qc", "HKCUA"]).output().unwrap();
    println!("{}", String::from_utf8_lossy(&o.stdout));
    assert!(String::from_utf8_lossy(&o.stdout).contains("AUTO_START"));
    agent(vec!["--quit"]).await;
    eventually("only the service", async || {
        let c = d.one("desk").await;
        c["online"] == false && c["service"]["accounts"].as_array().is_some_and(|a| a.len() == 2)
    })
    .await;
    println!("{}", d.one("desk").await["service"]);

    let control = async |a: Value| {
        let mut v = json!({"computer_id": "desk"});
        v.as_object_mut().unwrap().extend(a.as_object().unwrap().clone());
        let t = Instant::now();
        let r = d.tool("computer_control", v).await;
        println!("BENCH {a}, ms: {}\n{r}", t.elapsed().as_millis());
        sessions();
        if a["action"] == "sign_in" && r["ok"] != true {
            println!("{}", sign_in_screen(d.tmp.path()));
        }
        r
    };
    let sign_in = async |n: &str| control(json!({"action": "sign_in", "account": n})).await;
    let lock = async || {
        assert_eq!(control(json!({"action": "lock"})).await["ok"], true);
        d.mood("desk", "locked").await;
    };

    // Signed in, and work on that desktop. Windows replaces its sign-in screen at the same moment, as it may after a start,
    // and a request can get lost with the old one.
    // Adding an account replaced it too, and for a moment there is none.
    let mut console = None;
    for _ in 0..60 {
        let all = Command::new("qwinsta").output().unwrap();
        let all = String::from_utf8_lossy(&all.stdout).into_owned();
        console = all.lines().find(|l| l.contains("console")).and_then(|l| l.split_whitespace().find(|w| w.parse::<u32>().is_ok())).map(String::from);
        if console.is_some() {
            println!("{all}");
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    // It asks whether that is meant.
    let reset = ["/c", &format!("echo y| rwinsta {}", console.expect("a session"))];
    let mut reset = Command::new("cmd").args(reset).spawn().unwrap();
    let v = sign_in(one).await;
    println!("the replacement ended with {:?}", reset.try_wait());
    let _ = reset.kill();
    assert!(v["ok"] == true && v["locks_again_after_secs"] == 40, "{v}");
    assert_eq!(d.one("desk").await["info"]["user"], one);
    d.open_lab("desk").await;
    d.ok("desk", json!([{"action": "type", "text": "Of the first", "target": {"name": "Name", "role": "edit"}}])).await;
    picture(&d.c, "desk").await;
    // Nobody takes an open desktop away.
    assert_eq!(sign_in(two).await["error"]["code"], "in_use");

    // Another account, while the first one's programs run on. Then the first one again.
    lock().await;
    let v = sign_in(two).await;
    assert_eq!(v["ok"], true, "{v}");
    assert_eq!(d.one("desk").await["info"]["user"], two);
    let v = d.ok("desk", json!([{"action": "wait", "ms": 100}])).await;
    println!("{v}");
    picture(&d.c, "desk").await;
    lock().await;
    let v = sign_in(one).await;
    assert_eq!(v["ok"], true, "{v}");
    let v = d.ok("desk", json!([{"action": "read", "target": {"name": "Name", "role": "edit"}}])).await;
    assert_eq!(v["results"][0]["result"], "Of the first", "{v}");

    // It locks again after the work.
    let t = Instant::now();
    while d.one("desk").await["status"]["mood"] != "locked" {
        assert!(t.elapsed() < Duration::from_secs(70), "it did not lock again");
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    println!("locked again after {} s", t.elapsed().as_secs());
    assert!(t.elapsed() > Duration::from_secs(20));
    let h = d.hub.admin.get("/native/activity?manager=computer").await.to_string();
    assert!(h.contains("computer_sign_in") && accounts.iter().all(|a| !h.contains(a.1)));

    // Turned off at the computer: nothing is left.
    assert_eq!(agent(vec!["--sign-in-off", "--quiet"]).await, 0);
    sessions();
    assert!(!there(&service) && !there(&["reg", "query", r"HKLM\SOFTWARE\HKCUA\Unlock"]) && !there(&["reg", "query", r"HKLM\SOFTWARE\HKCUA\Service"]));
    assert!(!std::path::Path::new(r"C:\Program Files\HKCUA\HKCUA.exe").exists());
    eventually("no service", async || d.one("desk").await["service"].is_null()).await;
}

/// The targets of the specification, measured by the agent itself and by the hub. Nothing is asserted here but that
/// the work was done: the numbers belong to the computer that they were measured on.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "controls the desktop"]
async fn speed() {
    let mut d = Desk::new().await;
    println!("BENCH input of Windows itself, without the agent:\n{}", lab("speed"));
    let id = d.pair("desk").await;
    // At rest: no frame, no hooks, nobody watching.
    tokio::time::sleep(Duration::from_secs(8)).await;
    let mut rest = vec![];
    for _ in 0..8 {
        tokio::time::sleep(Duration::from_secs(2)).await;
        let s = d.one("desk").await["status"].clone();
        rest.push((s["agent_cpu"].as_f64().unwrap(), s["agent_memory"].as_f64().unwrap() / 1048576.0));
    }
    let cpu = rest.iter().map(|r| r.0).sum::<f64>() / rest.len() as f64;
    println!("BENCH idle: processor {cpu:.2} %, memory {:.1} MB", rest.last().unwrap().1);

    d.open_lab("desk").await;
    let t = Instant::now();
    for _ in 0..30 {
        d.ok("desk", json!([{"action": "click", "target": "Save"}])).await;
    }
    println!(
        "BENCH one click for each call, with the network of this computer and the wait for a quiet screen, ms: {:.1}",
        t.elapsed().as_secs_f64() * 1000.0 / 30.0
    );
    let t = Instant::now();
    for _ in 0..30 {
        let v = d.tool("computer_execute", json!({"computer_id": "desk", "actions": [{"action": "click", "target": "Save"}], "return_state": "none"})).await;
        assert_eq!(v["ok"], true, "{v}");
    }
    println!("BENCH one click for each call without a state, ms: {:.1}", t.elapsed().as_secs_f64() * 1000.0 / 30.0);
    let v = d.ok("desk", json!([{"action": "repeat", "times": 100, "steps": [{"action": "click", "target": "Save"}]}])).await;
    println!("BENCH 100 clicks in one call, ms: {}", v["ms"]);
    let v = d.ok("desk", json!([{"action": "type", "text": "The quick brown fox. ".repeat(50), "target": {"name": "Notes", "role": "edit"}}])).await;
    println!("BENCH 1050 characters typed and checked, ms: {}", v["ms"]);
    for i in 0..30 {
        // Something changes, so that every picture is a new one.
        d.tool("computer_execute", json!({"computer_id": "desk", "actions": [{"action": "type", "text": i.to_string(), "target": {"name": "Name", "role": "edit"}}], "return_state": "none"})).await;
        d.tool("computer_screenshot", json!({"computer_id": "desk"})).await;
    }
    println!("BENCH input of Windows itself, beside the agent:\n{}", lab("speed"));
    let p = d.hub.admin.get(&format!("/computers/{id}/performance")).await;
    for k in ["latency_ms", "input", "find", "find_cached", "capture", "encode", "execution", "around"] {
        println!("BENCH {k}: {}", p[k]);
    }
    let r = d.tool("computer_execute", json!({"computer_id": "desk", "actions": [{"action": "screenshot"}]})).await;
    println!("BENCH picture: {}", r["picture"]);
    let i = d.one("desk").await;
    println!("BENCH on {} {} with {}", i["info"]["os"], i["info"]["arch"], i["info"]["monitors"][0]);
    println!("BENCH working: memory {:.1} MB", i["status"]["agent_memory"].as_f64().unwrap() / 1048576.0);
}

/// Stands in for an AI provider: gives prepared answers and keeps what it was asked.
struct Provider {
    address: String,
    asked: std::sync::Arc<std::sync::Mutex<Vec<Value>>>,
}
impl Provider {
    async fn new(answers: Vec<Value>) -> Self {
        use axum::{Json, Router, routing};
        let asked = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let (all, left) = (asked.clone(), std::sync::Arc::new(std::sync::Mutex::new(answers.into_iter())));
        let app = Router::new()
            .route("/v1/models", routing::get(async || Json(json!({"data": [{"id": "small"}, {"id": "large"}]}))))
            .route(
                "/v1/chat/completions",
                routing::post(async move |Json(b): Json<Value>| {
                    all.lock().unwrap().push(b);
                    let a = left.lock().unwrap().next().unwrap_or(json!({"content": "Nothing prepared."}));
                    let end = if a["tool_calls"].is_array() { "tool_calls" } else { "stop" };
                    let v = json!({"choices": [{"delta": a, "finish_reason": end}]});
                    ([("content-type", "text/event-stream")], format!("data: {v}\n\ndata: [DONE]\n\n"))
                }),
            )
            // Pictures are larger than the usual limit.
            .layer(axum::extract::DefaultBodyLimit::max(64 << 20));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}/v1", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        Self { address, asked }
    }
    /// The results that the model got for its calls, in the last question.
    fn results(&self) -> Vec<String> {
        let all = self.asked.lock().unwrap();
        let m = all.last().map(|b| b["messages"].as_array().unwrap().clone()).unwrap_or_default();
        m.iter().filter(|m| m["role"] == "tool").map(|m| m["content"].as_str().unwrap().to_string()).collect()
    }
}
fn call_of(name: &str, args: Value) -> Value {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    json!({"tool_calls": [{"index": 0, "id": format!("c{n}"), "function": {"name": name, "arguments": args.to_string()}}]})
}

/// An agent without a hub, that somebody writes to. A second agent stands in for the person: it opens the windows of
/// the first one, types and clicks there.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "controls the desktop"]
async fn chat_without_a_hub() {
    let name = json!({"name": "Name", "role": "edit"});
    let run = |a: Value| call_of("computer_execute", json!({"actions": a}));
    let p = Provider::new(vec![
        run(json!([{"action": "open_app", "name": exe("HKCUA_LAB")}, {"action": "wait_for_window", "title": "HKCUA Lab"}, {"action": "type", "text": "from the chat", "target": name, "clear": true}, {"action": "click", "target": "Save"}])),
        call_of("computer_state", json!({})),
        call_of("computer_screenshot", json!({})),
        json!({"content": "Saved it. تم الحفظ"}),
        run(json!([{"action": "clipboard_get"}])),
        json!({"content": "Then not."}),
        run(json!([{"action": "clipboard_get"}])),
        run(json!([{"action": "open_app", "name": "powershell"}])),
        json!({"content": "Not possible."}),
        run(json!([{"action": "repeat", "times": 100, "steps": [{"action": "type", "text": "x".repeat(500), "target": {"name": "Notes", "role": "edit"}, "clear": true}]}])),
    ])
    .await;
    let mut d = Desk::new().await;
    // Windows gives the stop key to the first program that asks for it.
    d.start("alone", &[]);
    tokio::time::sleep(Duration::from_secs(3)).await;
    d.pair("person").await;

    // Nothing is set up yet, so it shows its settings. From there to the AI models.
    let w = "HK Computer Use Agent";
    d.ok("person", json!([{"action": "wait_for_window", "title": w, "timeout_ms": 15000}, {"action": "click", "target": {"name": "AI models…", "role": "button", "window": w}}, {"action": "wait_for_window", "title": "AI models"}])).await;
    picture_of(&d, "AI models").await;
    let s = d.tool("computer_state", json!({"computer_id": "person", "window": "AI models"})).await;
    println!("{s:#}");
    let models = |t: Value| {
        let mut t = t;
        t["window"] = json!("AI models");
        t
    };
    d.ok("person", json!([
        {"action": "set_value", "target": models(json!({"role": "combobox", "index": 0})), "value": "My own provider (OpenAI-compatible)"},
        {"action": "wait_for", "element": models(json!({"name": "Address, such as https://api.example.com/v1"}))},
        {"action": "type", "text": p.address, "target": models(json!({"name": "Address, such as https://api.example.com/v1", "role": "edit"})), "clear": true},
        {"action": "click", "target": models(json!({"name": "Save", "role": "button"}))},
        {"action": "wait_for", "element": models(json!({"name": "It works. Models to choose from: 2", "role": "text"})), "timeout_ms": 10000}
    ])).await;
    picture_of(&d, "AI models").await;
    d.ok(
        "person",
        json!([{"action": "click", "target": models(json!({"name": "Open the chat", "role": "button"}))}, {"action": "wait_for_window", "title": CHAT}]),
    )
    .await;
    let s = d.tool("computer_state", json!({"computer_id": "person", "window": CHAT})).await;
    println!("{s:#}");

    // A whole task: a program, the windows, a picture, and the answer.
    write(&d, "Write something and save it").await;
    seen(&d, "Saved it. تم الحفظ").await;
    d.said("person", "Saved 1: from the chat").await;
    let r = p.results();
    println!("{r:#?}");
    assert!(r.len() == 3 && r[0].contains("\"ok\":true") && r[1].contains("Saved 1: from the chat"), "{r:#?}");
    {
        let all = p.asked.lock().unwrap();
        let last = all.last().unwrap();
        assert_eq!((&last["model"], &last["messages"][1]["content"]), (&json!("small"), &json!("Write something and save it")));
        let m = last["messages"].as_array().unwrap().last().unwrap();
        assert!(m["content"][1]["image_url"]["url"].as_str().unwrap().len() > 10_000, "a picture");
    }
    picture_of(&d, CHAT).await;

    // The clipboard needs a yes, and a no is a no.
    write(&d, "Read my clipboard").await;
    d.ok("person", json!([{"action": "wait_for_window", "title": "Allow this?"}])).await;
    picture_of(&d, "Allow this?").await;
    d.ok("person", json!([{"action": "click", "target": {"name": "No", "role": "button", "window": "Allow this?"}, "timeout_ms": 10000}])).await;
    seen(&d, "Then not.").await;
    assert!(p.results().last().unwrap().contains("did not allow"), "{:?}", p.results());
    // Stopping takes the question away too.
    write(&d, "Read it again").await;
    d.ok("person", json!([{"action": "wait_for_window", "title": "Allow this?"}, {"action": "click", "target": {"name": "Stop", "role": "button", "window": CHAT}}, {"action": "wait_for_window", "title": "Allow this?", "gone": true}])).await;
    seen(&d, "Stopped.").await;
    // A new chat starts empty. Shells stay out of reach.
    d.ok("person", json!([{"action": "click", "target": {"name": "New chat", "role": "button", "window": CHAT}}])).await;
    write(&d, "Open a shell").await;
    seen(&d, "Not possible.").await;
    assert!(p.results().last().unwrap().contains("blocked_app"), "{:?}", p.results());

    // The stop key ends the chat's work and the answer.
    write(&d, "Write a lot").await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    let n = p.asked.lock().unwrap().len();
    tokio::task::spawn_blocking(|| lab("hotkey")).await.unwrap();
    seen(&d, "Stopped.").await;
    assert_eq!(p.asked.lock().unwrap().len(), n, "no question after the stop");

    // Closing it keeps the conversation.
    d.ok("person", json!([{"action": "window", "op": "close", "title": CHAT}, {"action": "wait_for_window", "title": CHAT, "gone": true}])).await;
    d.start("alone", &[]);
    d.ok("person", json!([{"action": "wait_for_window", "title": CHAT}])).await;
    seen(&d, "Not possible.").await;
}
const CHAT: &str = "Chat with this computer";
async fn write(d: &Desk, text: &str) {
    d.ok("person", json!([{"action": "type", "text": text, "target": {"name": "Your message", "role": "edit", "window": CHAT}, "clear": true}, {"action": "click", "target": {"name": "Send", "role": "button", "window": CHAT}}])).await;
}
/// Waits until the conversation has this in it.
async fn seen(d: &Desk, text: &str) {
    let mut last = Value::Null;
    for _ in 0..60 {
        last = d.run("person", json!([{"action": "read", "target": {"role": "document", "index": 0, "window": CHAT}, "timeout_ms": 1000}])).await;
        if last["results"][0]["result"].as_str().is_some_and(|t| t.contains(text)) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let s = d.tool("computer_state", json!({"computer_id": "person", "window": CHAT, "include": ["windows", "elements"]})).await;
    panic!("\"{text}\" is not in the chat: {last:#}\n{s:#}");
}
/// Keeps a picture of a window.
async fn picture_of(d: &Desk, window: &str) {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let r = call(&d.c, "computer_screenshot", json!({"computer_id": "person", "window": window, "max_side": 640})).await.unwrap();
    let data = r.content.iter().find_map(|c| c.as_image()).unwrap().data.clone();
    if let Ok(dir) = std::env::var("HKCUA_PICTURES") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(PathBuf::from(dir).join(format!("{}.jpg", window.replace(|c: char| !c.is_ascii_alphanumeric(), "-"))), STANDARD.decode(&data).unwrap())
            .unwrap();
    }
}
