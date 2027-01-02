//! The Computer Use Manager over its real connection, with a stand-in for the agent (`mock-agent`) that speaks the
//! real protocol. The real agent is tested on Windows, in `agent/tests`.
mod common;
use common::*;
use futures::{SinkExt, StreamExt};
use reqwest::Method;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};

const AGENT: &str = env!("CARGO_BIN_EXE_mock-agent");

struct Lab {
    hub: TestHub,
    tmp: tempfile::TempDir,
}
impl Lab {
    async fn new() -> Self {
        let hub = TestHub::new().await;
        hub.admin.post("/servers/native-computer/enabled", json!({"enabled": true})).await;
        hub.settings(|s| s["native"]["approval_wait_secs"] = json!(0)).await;
        Self { hub, tmp: tempfile::tempdir().unwrap() }
    }
    fn token(&self, name: &str) -> PathBuf {
        self.tmp.path().join(name)
    }
    fn agent(&self, name: &str, code: Option<&str>) -> Proc {
        let url = format!("{}/api/v1/computers/agent", self.hub.base().replace("http", "ws"));
        Proc(Command::new(AGENT).arg(url).arg(self.token(name)).arg(name).args(code).stderr(Stdio::null()).spawn().unwrap())
    }
    async fn code(&self) -> String {
        self.hub.admin.post("/computers/pairing", json!({})).await["code"].as_str().unwrap().into()
    }
    async fn all(&self) -> Vec<Value> {
        self.hub.admin.get("/computers").await["computers"].as_array().unwrap().clone()
    }
    async fn one(&self, name: &str) -> Value {
        self.all().await.into_iter().find(|c| c["name"] == name).unwrap_or_default()
    }
    async fn pair(&self, name: &str) -> (Proc, String) {
        let p = self.agent(name, Some(&self.code().await));
        eventually("the computer to connect", async || self.one(name).await["online"] == true).await;
        let id: String = self.one(name).await["id"].as_str().unwrap().into();
        self.hub.admin.post("/devices/access", json!({"ids": [id], "enabled": true})).await;
        (p, id)
    }
    async fn rules(&self, id: &str, f: impl FnOnce(&mut Value)) {
        let mut r = self.all().await.into_iter().find(|c| c["id"] == id).unwrap()["rules"].clone();
        f(&mut r);
        let (s, v) = self.hub.admin.call(Method::PATCH, &format!("/computers/{id}"), Some(json!({"rules": r}))).await;
        assert_eq!(s, 200, "{v}");
    }
}
fn json_of(s: &str) -> Value {
    serde_json::from_str(s).unwrap_or_else(|_| panic!("not JSON: {s}"))
}
type Client = rmcp::service::RunningService<rmcp::RoleClient, rmcp::model::ClientConfig>;
async fn names(c: &Client) -> Vec<String> {
    let mut n: Vec<String> = c.list_all_tools().await.unwrap().iter().map(|t| t.name.to_string()).filter(|n| n.starts_with("computer_")).collect();
    n.sort();
    n
}
async fn exec(c: &Client, computer: &str, actions: Value) -> Value {
    json_of(&say(c, "computer_execute", json!({"computer_id": computer, "actions": actions})).await)
}

#[tokio::test(flavor = "multi_thread")]
async fn pairing_and_revoking() {
    let hub = TestHub::new().await;
    // Off after an update: no tools, no codes, no connections.
    assert_eq!(hub.admin.get("/computers").await["enabled"], false);
    assert_eq!(hub.admin.call(Method::POST, "/computers/pairing", Some(json!({}))).await.0, 409);
    drop(hub);
    let lab = Lab::new().await;
    let code = lab.code().await;
    let (mut p, id) = {
        let p = lab.agent("desk", Some(&code.to_lowercase()));
        eventually("the computer to connect", async || lab.one("desk").await["online"] == true).await;
        (p, lab.one("desk").await["id"].as_str().unwrap().to_string())
    };
    let c = lab.one("desk").await;
    assert_eq!((&c["info"]["agent_version"], &c["info"]["monitors"][1]["x"], &c["revoked"]), (&json!("0.0.1"), &json!(1280), &json!(false)), "{c}");

    // A code works once.
    let mut second = lab.agent("other", Some(&code));
    eventually("the second agent to give up", async || second.0.try_wait().unwrap().is_some()).await;
    assert_eq!(second.0.wait().unwrap().code(), Some(4));
    assert_eq!(lab.all().await.len(), 1);

    // The token is not in the database, and nothing of it is in the log.
    let token = std::fs::read_to_string(lab.token("desk")).unwrap();
    let secret = token.split_once('.').unwrap().1;
    for f in std::fs::read_dir(&lab.hub.dir).unwrap().flatten().filter(|f| f.path().is_file()) {
        let b = std::fs::read(f.path()).unwrap();
        assert!(!b.windows(secret.len()).any(|w| w == secret.as_bytes()), "the token is in {:?}", f.file_name());
    }
    // Neither a wrong token nor none gets in.
    let url = format!("{}/api/v1/computers/agent", lab.hub.base().replace("http", "ws"));
    for auth in [Some(format!("Bearer {id}.wrong")), Some(format!("Bearer {}", "x".repeat(50))), Some("Basic abc".into()), None] {
        let mut r = url.as_str().into_client_request().unwrap();
        if let Some(a) = &auth {
            r.headers_mut().insert("authorization", a.parse().unwrap());
        }
        let e = tokio_tungstenite::connect_async(r).await.unwrap_err();
        assert!(e.to_string().contains("401"), "{auth:?}: {e}");
    }

    // It comes back by itself with its token after the hub restarts.
    let mut lab = lab;
    lab.hub.proc = None;
    lab.hub.proc = Some(start(&lab.hub.dir, lab.hub.port));
    wait_healthy(lab.hub.base()).await;
    eventually("the computer to come back", async || lab.one("desk").await["online"] == true).await;
    assert_eq!(lab.one("desk").await["id"], json!(id));

    // Off, it is refused, and on again it comes back.
    let put = async |v: Value| assert_eq!(lab.hub.admin.call(Method::PATCH, &format!("/computers/{id}"), Some(v)).await.0, 200);
    put(json!({"enabled": false})).await;
    eventually("the computer to leave", async || lab.one("desk").await["online"] == false).await;
    put(json!({"enabled": true, "name": "Studio"})).await;
    eventually("the computer to return", async || lab.one("Studio").await["online"] == true).await;

    // Revoked, the agent forgets its token, and an old copy of it is worth nothing.
    lab.hub.admin.post(&format!("/computers/{id}/revoke"), json!({})).await;
    eventually("the agent to end", async || p.0.try_wait().unwrap().is_some()).await;
    assert_eq!(p.0.wait().unwrap().code(), Some(5));
    assert!(!lab.token("desk").exists());
    std::fs::write(lab.token("desk"), &token).unwrap();
    let _again = lab.agent("desk", None);
    tokio::time::sleep(Duration::from_millis(800)).await;
    let c = lab.one("Studio").await;
    assert_eq!((&c["online"], &c["revoked"]), (&json!(false), &json!(true)));

    // Only administrators pair, and viewers do not see titles.
    let (_, vera) = lab.hub.user("vera", "viewer").await;
    assert_eq!(vera.call(Method::POST, "/computers/pairing", Some(json!({}))).await.0, 403);
    assert_eq!(vera.call(Method::POST, "/computers/stop", Some(json!({}))).await.0, 403);
    let audit = lab.hub.admin.get("/audit").await.to_string();
    assert!(audit.contains("computer.revoke") && audit.contains("computer.pairing_code"), "{audit}");
}

#[tokio::test(flavor = "multi_thread")]
async fn apps_control_several_computers() {
    let lab = Lab::new().await;
    let ((_a, one), (_b, _)) = (lab.pair("one").await, lab.pair("two").await);
    let c = lab.hub.mcp("", &lab.hub.key(json!({"name": "assistant"})).await).await;
    assert_eq!(
        names(&c).await,
        ["computer_control", "computer_execute", "computer_list", "computer_screenshot", "computer_state", "computer_stop", "computer_workflow"]
    );
    let l = json_of(&say(&c, "computer_list", json!({})).await);
    assert_eq!(l["computers"].as_array().unwrap().len(), 2, "{l}");
    assert_eq!((&l["computers"][0]["name"], &l["computers"][0]["online"]), (&json!("one"), &json!(true)), "{l}");

    // The example of the specification, by name and by id.
    let batch = json!([{"action": "open_app", "name": "notepad"}, {"action": "wait_for_window", "title": "Notepad"}, {"action": "type", "text": "Hello, مرحبا"}, {"action": "read", "target": "Text editor"}]);
    for who in ["one", one.as_str()] {
        let v = exec(&c, who, batch.clone()).await;
        assert_eq!(
            (&v["ok"], &v["done"], &v["results"][0]["result"], &v["state"]["app"]),
            (&json!(true), &json!(4), &json!("Hello"), &json!("notepad.exe")),
            "{v}"
        );
        assert!(v.to_string().len() < 300, "short answers: {v}");
    }
    // Two computers work at the same time, one computer does one thing at a time.
    let wait = json!([{"action": "wait", "ms": 700}]);
    let t = Instant::now();
    let _ = tokio::join!(exec(&c, "one", wait.clone()), exec(&c, "two", wait.clone()));
    assert!(t.elapsed() < Duration::from_millis(1300), "{:?}", t.elapsed());
    let t = Instant::now();
    let _ = tokio::join!(exec(&c, "one", wait.clone()), exec(&c, "one", wait.clone()));
    assert!(t.elapsed() >= Duration::from_millis(1400), "{:?}", t.elapsed());

    // Errors say what went wrong, and where it stopped.
    let v = exec(&c, "one", json!([{"action": "wait", "ms": 1}, {"action": "click", "target": "Nowhere"}, {"action": "wait", "ms": 1}])).await;
    assert_eq!((&v["error"]["code"], &v["error"]["done"], &v["error"]["of"]), (&json!("not_found"), &json!(1), &json!(3)), "{v}");
    let v = exec(&c, "one", json!([{"action": "clck"}])).await;
    assert!(v["error"]["message"].as_str().unwrap().starts_with("action 1: "), "{v}");
    assert_eq!(exec(&c, "three", wait.clone()).await["error"]["code"], "not_found");

    // State and pictures.
    let v = json_of(&say(&c, "computer_state", json!({"computer_id": "one"})).await);
    assert_eq!(v["asked"], json!(["windows", "elements"]), "{v}");
    let r = call(&c, "computer_screenshot", json!({"computer_id": "one"})).await.unwrap();
    assert_eq!(r.content.iter().filter(|c| c.as_image().is_some()).count(), 1);
    let v = json_of(&say(&c, "computer_screenshot", json!({"computer_id": "one", "unless": json_of(&text(&r))["hash"]})).await);
    assert_eq!(v["same"], true);

    // More tools for apps that want them.
    lab.hub.settings(|s| s["tools"]["computer"]["mode"] = json!("full")).await;
    eventually("the advanced tools", async || names(&c).await.contains(&"computer_click".into())).await;
    let v = json_of(&say(&c, "computer_click", json!({"computer_id": "one", "target": "Save"})).await);
    assert_eq!(v["ok"], true, "{v}");
    // A read-only key only looks.
    let ro = lab.hub.mcp("", &lab.hub.key(json!({"name": "reader", "read_only": true})).await).await;
    assert_eq!(names(&ro).await, ["computer_list", "computer_screenshot", "computer_state"]);
    assert!(call(&ro, "computer_execute", json!({"computer_id": "one", "actions": wait})).await.map_or(true, |r| r.is_error == Some(true)));

    // The history knows what was done, and not what was typed.
    let h = lab.hub.admin.get("/native/activity?manager=computer").await;
    assert!(h["entries"].as_array().unwrap().iter().any(|e| e["op"] == "computer_execute" && e["client"] == "assistant"), "{h}");
    assert!(!h.to_string().contains("مرحبا") && h.to_string().contains("(12 characters)"), "{h}");
    let p = lab.hub.admin.get(&format!("/computers/{one}/performance")).await;
    assert!(p["execution"]["n"].as_u64().unwrap() >= 5 && p["capture"]["p50"] == json!(5.0), "{p}");

    // Off means gone.
    lab.hub.admin.post("/servers/native-computer/enabled", json!({"enabled": false})).await;
    assert!(names(&c).await.is_empty());
    assert_eq!(lab.one("one").await["online"], false);
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_and_lost_connections() {
    let lab = Lab::new().await;
    let (_a, id) = lab.pair("one").await;
    let c = lab.hub.mcp("", &lab.hub.key(json!({"name": "assistant"})).await).await;
    let long = json!([{"action": "wait", "ms": 1}, {"action": "wait", "ms": 20000}]);
    let mood = async |m: &str| eventually(m, async || lab.one("one").await["status"]["mood"] == m).await;
    let post = async |a: &str| lab.hub.admin.post(&format!("/computers/{id}/control"), json!({"action": a})).await;

    // An app ends its own work.
    let t = Instant::now();
    let (v, _) = tokio::join!(exec(&c, "one", long.clone()), async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        say(&c, "computer_stop", json!({"computer_id": "one"})).await
    });
    assert_eq!((&v["error"]["code"], &v["error"]["done"]), (&json!("cancelled"), &json!(1)), "{v}");
    assert!(t.elapsed() < Duration::from_secs(3));
    // A person stops everything, and only a person lets it go on.
    let (v, _) = tokio::join!(exec(&c, "one", long.clone()), async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        lab.hub.admin.post("/computers/stop", json!({})).await
    });
    assert_eq!(v["error"]["code"], "stopped", "{v}");
    mood("stopped").await;
    assert_eq!(exec(&c, "one", long.clone()).await["error"]["code"], "stopped");
    assert_eq!(json_of(&say(&c, "computer_control", json!({"computer_id": "one", "action": "resume"})).await)["error"]["code"], "stopped");
    post("resume").await;
    mood("ready").await;
    say(&c, "computer_control", json!({"computer_id": "one", "action": "pause"})).await;
    mood("paused").await;
    assert_eq!(exec(&c, "one", long.clone()).await["error"]["code"], "paused");
    say(&c, "computer_control", json!({"computer_id": "one", "action": "resume"})).await;
    mood("ready").await;

    // Too slow.
    let v = json_of(&say(&c, "computer_execute", json!({"computer_id": "one", "actions": long, "timeout_secs": 1})).await);
    assert_eq!(v["error"]["code"], "timeout", "{v}");

    // A request that was on its way when the connection broke is never sent again. The stand-in would panic.
    let v = exec(&c, "one", json!([{"action": "open_app", "name": "drop-connection"}])).await;
    assert_eq!(v["error"]["code"], "connection_lost", "{v}");
    eventually("the computer to come back", async || lab.one("one").await["online"] == true).await;
    let v = exec(&c, "one", json!([{"action": "wait", "ms": 1}])).await;
    assert_eq!(v["ok"], true, "{v}");
}

#[tokio::test(flavor = "multi_thread")]
async fn permissions_and_approvals() {
    let lab = Lab::new().await;
    let (_a, id) = lab.pair("one").await;
    let c = lab.hub.mcp("", &lab.hub.key(json!({"name": "assistant"})).await).await;
    let copy = json!([{"action": "clipboard_get"}]);
    // Reading the clipboard is a sensitive action, also when it hides in another one.
    let hidden = json!([{"action": "repeat", "times": 1, "steps": copy}]);
    for a in [&copy, &hidden] {
        assert_eq!(exec(&c, "one", a.clone()).await["error"]["code"], "approval_required");
    }
    let w = lab.hub.admin.get("/native/approvals?pending=true&manager=computer").await;
    let w = w.as_array().unwrap().iter().find(|a| a["risk"] == "high").cloned().unwrap();
    for w in lab.hub.admin.get("/native/approvals?pending=true").await.as_array().unwrap() {
        let id = w["id"].as_str().unwrap();
        let v = lab.hub.admin.get(&format!("/native/approvals/{id}")).await;
        assert_eq!(v["params"]["computer"], "one", "{v}");
        lab.hub.admin.post(&format!("/native/approvals/{id}/decide"), json!({"approve": true})).await;
    }
    assert_eq!(w["client"], "assistant");
    assert_eq!(exec(&c, "one", copy.clone()).await["ok"], true);
    assert_eq!(exec(&c, "one", copy.clone()).await["error"]["code"], "approval_required", "an approval counts once");
    // A change of the rules makes an earlier approval worthless.
    assert_eq!(exec(&c, "one", hidden.clone()).await["ok"], true);

    lab.rules(&id, |r| {
        r["permissions"]["clipboard"] = json!(false);
        r["blocked_apps"] = json!(["Notepad"]);
    })
    .await;
    assert_eq!(lab.one("one").await["rules"]["blocked_apps"], json!(["notepad.exe"]));
    assert_eq!(exec(&c, "one", copy.clone()).await["error"]["code"], "not_allowed");
    lab.rules(&id, |r| {
        r["permissions"]["clipboard"] = json!(true);
        r["permissions"]["view"] = json!(false);
        r["approval"] = json!("never");
    })
    .await;
    assert_eq!(exec(&c, "one", copy.clone()).await["ok"], true);
    for t in ["computer_state", "computer_screenshot"] {
        assert_eq!(json_of(&say(&c, t, json!({"computer_id": "one"})).await)["error"]["code"], "not_allowed");
    }
    let (s, _) = lab.hub.admin.call(Method::PATCH, &format!("/computers/{id}"), Some(json!({"rules": {"allow_everything": true}}))).await;
    assert_eq!(s, 400);
}

#[tokio::test(flavor = "multi_thread")]
async fn saved_workflows() {
    let lab = Lab::new().await;
    let (_a, id) = lab.pair("one").await;
    let c = lab.hub.mcp("", &lab.hub.key(json!({"name": "assistant"})).await).await;
    let flow = async |v: Value| json_of(&say(&c, "computer_workflow", v).await);
    let actions = json!([{"action": "open_app", "name": "notepad"}, {"action": "type", "text": "Dear {{name}}"}]);
    let v = flow(json!({"action": "save", "name": "letter", "description": "Starts a letter", "actions": actions})).await;
    assert_eq!(v["inputs"], json!(["name"]), "{v}");
    assert_eq!(flow(json!({"action": "list"})).await["workflows"][0]["name"], "letter");
    let v = flow(json!({"action": "run", "name": "letter", "computer_id": "one"})).await;
    assert!(v["error"]["message"].as_str().unwrap().contains("name"), "{v}");
    assert_eq!(flow(json!({"action": "run", "name": "letter", "computer_id": "one", "inputs": {"name": "Ada"}})).await["ok"], true);
    let v = json_of(
        &say(
            &c,
            "computer_execute",
            json!({"computer_id": "one", "mode": "workflow", "workflow": "letter", "inputs": {"name": "Ada"}, "return_state": "none"}),
        )
        .await,
    );
    assert_eq!((&v["ok"], &v["state"]), (&json!(true), &Value::Null), "{v}");
    let v = lab.hub.admin.post(&format!("/computers/{id}/execute"), json!({"workflow": "letter", "inputs": {"name": "Ada"}})).await;
    assert_eq!(v["ok"], true, "{v}");
    let all = lab.hub.admin.get("/computers/workflows").await;
    assert_eq!(all[0]["runs"], 3, "{all}");
    let bad = json!({"name": "bad", "actions": [{"action": "explode"}]});
    assert_eq!(lab.hub.admin.call(Method::POST, "/computers/workflows", Some(bad)).await.0, 400);
    assert_eq!(flow(json!({"action": "delete", "name": "letter"})).await["ok"], true);
    assert_eq!(flow(json!({"action": "get", "name": "letter"})).await["error"]["code"], "not_found");
}

#[tokio::test(flavor = "multi_thread")]
async fn live_view_and_manual_control() {
    let lab = Lab::new().await;
    let (_a, id) = lab.pair("one").await;
    let c = lab.hub.mcp("", &lab.hub.key(json!({"name": "assistant"})).await).await;
    let path = format!("{}/api/v1/computers/{id}/screen", lab.hub.base());
    let open = async |csrf: &str| {
        let mut r = path.replace("http", "ws").into_client_request().unwrap();
        r.headers_mut().insert("cookie", cookie(&lab.hub).await.parse().unwrap());
        let mut s = tokio_tungstenite::connect_async(r).await.unwrap().0;
        s.send(Message::Text(json!({"csrf": csrf}).to_string().into())).await.unwrap();
        s
    };
    // A page of somebody else cannot know this value.
    let mut s = open("wrong").await;
    assert!(!matches!(s.next().await, Some(Ok(Message::Binary(_) | Message::Text(_)))));

    let (who, csrf) = session(&lab.hub).await;
    let mut r = path.replace("http", "ws").into_client_request().unwrap();
    r.headers_mut().insert("cookie", who.parse().unwrap());
    let mut s = tokio_tungstenite::connect_async(r).await.unwrap().0;
    s.send(Message::Text(json!({"csrf": csrf}).to_string().into())).await.unwrap();
    let (mut whole, mut parts, mut status) = (0, 0, Value::Null);
    while whole == 0 || parts < 3 || status.is_null() {
        match tokio::time::timeout(Duration::from_secs(10), s.next()).await.unwrap().unwrap().unwrap() {
            Message::Binary(b) => {
                let n = u32::from_le_bytes(b[..4].try_into().unwrap()) as usize;
                let head: Value = serde_json::from_slice(&b[4..4 + n]).unwrap();
                let sizes: u64 = head["tiles"].as_array().unwrap().iter().map(|t| t[5].as_u64().unwrap()).sum();
                assert_eq!(b.len() as u64, 4 + n as u64 + sizes);
                if head["whole"] == true {
                    whole += 1
                } else {
                    parts += 1
                }
                assert!(whole > 0, "the first picture is a whole one");
                s.send(Message::Text(json!({"shown": head["seq"]}).to_string().into())).await.unwrap();
            }
            Message::Text(t) => status = json_of(&t),
            _ => {}
        }
    }
    assert_eq!(status["manual"], false, "{status}");

    // With the hands of a person on it, apps have to wait, and work that runs ends.
    let key = json!({"k": "key", "code": "KeyA", "down": true});
    s.send(Message::Text(json!({"hands": [key]}).to_string().into())).await.unwrap();
    let work = async { exec(&c, "one", json!([{"action": "wait", "ms": 20000}])).await };
    let (v, ()) = tokio::join!(work, async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        s.send(Message::Text(json!({"manual": true}).to_string().into())).await.unwrap();
        s.send(Message::Text(json!({"hands": [key]}).to_string().into())).await.unwrap();
    });
    assert_eq!(v["error"]["code"], "cancelled", "{v}");
    let v = exec(&c, "one", json!([{"action": "wait", "ms": 1}])).await;
    assert_eq!(v["error"]["code"], "manual_control", "{v}");
    let sent =
        async || lab.hub.admin.get("/native/activity?manager=computer").await["entries"].as_array().unwrap().iter().filter(|e| e["op"] == "test_hands").count();
    eventually("the key to arrive", async || sent().await > 0).await;
    assert_eq!(sent().await, 1, "keys without control do not arrive");
    // Closing the page gives it back.
    drop(s);
    eventually("the work to go on", async || exec(&c, "one", json!([{"action": "wait", "ms": 1}])).await["ok"] == true).await;
    // Without permission there is no view.
    lab.rules(&id, |r| r["permissions"]["view"] = json!(false)).await;
    assert_eq!(lab.hub.admin.call(Method::GET, &format!("/computers/{id}/screen"), None).await.0.as_u16() / 100, 4);
}

async fn session(hub: &TestHub) -> (String, String) {
    let r = client().post(format!("{}/api/v1/auth/login", hub.base())).json(&json!({"username": "admin", "password": PASSWORD})).send().await.unwrap();
    let who = r.headers().get_all("set-cookie").iter().map(|c| c.to_str().unwrap().split(';').next().unwrap().to_string()).collect::<Vec<_>>().join("; ");
    (who, r.json::<Value>().await.unwrap()["csrf"].as_str().unwrap().into())
}
async fn cookie(hub: &TestHub) -> String {
    session(hub).await.0
}

async fn control(c: &Client, computer: &str, action: &str) -> Value {
    json_of(&say(c, "computer_control", json!({"computer_id": computer, "action": action})).await)
}
#[tokio::test(flavor = "multi_thread")]
async fn locking_and_unlocking() {
    let lab = Lab::new().await;
    let (_a, id) = lab.pair("Unlockable").await;
    let (_b, other) = lab.pair("two").await;
    let c = lab.hub.mcp("", &lab.hub.key(json!({"name": "assistant"})).await).await;
    let wait = json!([{"action": "wait", "ms": 1}]);
    eventually("the computer to be locked", async || lab.one("Unlockable").await["status"]["mood"] == "locked").await;

    // Off until an administrator allows it, for people as for apps.
    assert_eq!(control(&c, "Unlockable", "unlock").await["error"]["code"], "not_allowed");
    let press = |id: &str, action: &str| {
        let (path, body) = (format!("/computers/{id}/control"), json!({"action": action}));
        let admin = &lab.hub.admin;
        async move { admin.call(Method::POST, &path, Some(body)).await }
    };
    assert_ne!(press(&id, "unlock").await.0, 200);
    let v = exec(&c, "Unlockable", wait.clone()).await;
    assert!(v["error"]["code"] == "locked" && !v.to_string().contains("computer_control"), "{v}");
    let v = json_of(&say(&c, "computer_list", json!({})).await).to_string();
    assert!(v.contains(r#""can_unlock":false"#) && !v.contains(r#""can_unlock":true"#), "{v}");

    // Allowed: a person unlocks it at once.
    for id in [&id, &other] {
        lab.rules(id, |r| r["permissions"]["unlock"] = json!(true)).await;
    }
    let (s, v) = press(&id, "unlock").await;
    assert_eq!((s, &v["ok"], &v["locks_again_after_secs"]), (reqwest::StatusCode::OK, &json!(true), &json!(180)), "{v}");
    eventually("the desktop", async || lab.one("Unlockable").await["status"]["mood"] == "ready").await;
    assert_eq!(exec(&c, "Unlockable", wait.clone()).await["ok"], true);
    assert_eq!(control(&c, "Unlockable", "lock").await["ok"], true);
    eventually("the lock", async || lab.one("Unlockable").await["status"]["mood"] == "locked").await;

    // An app hears how, and has to wait for a yes, also where nothing else needs one.
    lab.rules(&id, |r| r["approval"] = json!("never")).await;
    let v = exec(&c, "Unlockable", wait.clone()).await;
    assert!(v["error"]["message"].as_str().unwrap().contains("action unlock"), "{v}");
    assert_eq!(control(&c, "Unlockable", "unlock").await["error"]["code"], "approval_required");
    let w = lab.hub.admin.get("/native/approvals?pending=true&manager=computer").await;
    let w = w.as_array().unwrap().iter().find(|a| a["op"] == "computer_unlock").cloned().unwrap();
    assert_eq!(lab.one("Unlockable").await["status"]["mood"], "locked");
    lab.hub.admin.post(&format!("/native/approvals/{}/decide", w["id"].as_str().unwrap()), json!({"approve": true})).await;
    assert_eq!(control(&c, "Unlockable", "unlock").await["ok"], true);
    // One yes is for one time.
    control(&c, "Unlockable", "lock").await;
    eventually("the lock", async || lab.one("Unlockable").await["status"]["mood"] == "locked").await;
    assert_eq!(control(&c, "Unlockable", "unlock").await["error"]["code"], "approval_required");
    lab.rules(&id, |r| r["unlock_approval"] = json!(false)).await;
    assert_eq!(control(&c, "Unlockable", "unlock").await["ok"], true);
    eventually("the desktop", async || lab.one("Unlockable").await["status"]["mood"] == "ready").await;
    assert_eq!(control(&c, "Unlockable", "unlock").await["note"], "It was not locked.");

    // Nobody has set up the other one, and a stopped one stays as it is.
    assert_eq!(control(&c, "two", "unlock").await["error"]["code"], "unlock_not_set_up");
    press(&id, "stop").await;
    eventually("the stop", async || lab.one("Unlockable").await["status"]["mood"] == "stopped").await;
    assert_eq!(control(&c, "Unlockable", "unlock").await["error"]["code"], "stopped");

    // Every try is in the history, with who it was.
    let h = lab.hub.admin.get("/native/activity?manager=computer").await;
    let of = |op: &str| h["entries"].as_array().unwrap().iter().filter(|e| e["op"] == op).count();
    assert!(of("computer_unlock") >= 8 && of("computer_lock") == 2, "{h}");
}

/// After a restart nobody is signed in, so no agent runs. The service of the computer is there and signs in who is asked for.
#[tokio::test(flavor = "multi_thread")]
async fn signing_in_before_anybody_is_there() {
    let lab = Lab::new().await;
    let (agent, id) = lab.pair("Desk").await;
    let c = lab.hub.mcp("", &lab.hub.key(json!({"name": "assistant"})).await).await;
    let sign_in = async |account: Option<&str>| {
        let mut a = json!({"computer_id": "Desk", "action": "sign_in"});
        if let Some(n) = account {
            a["account"] = json!(n);
        }
        json_of(&say(&c, "computer_control", a).await)
    };
    lab.rules(&id, |r| r["permissions"]["unlock"] = json!(true)).await;
    assert_eq!(sign_in(None).await["error"]["code"], "sign_in_not_set_up");

    // Both are connected with the same token. The service does not push the agent away, nor change what is known of it.
    std::fs::copy(lab.token("Desk"), lab.token("service")).unwrap();
    let service = lab.agent("service", None);
    eventually("the service", async || lab.one("Desk").await["service"]["accounts"].as_array().is_some_and(|a| a.len() == 3)).await;
    let v = lab.one("Desk").await;
    assert!(v["online"] == true && v["info"]["name"] == "Desk" && v["info"]["service"] == false, "{v}");
    assert_eq!(sign_in(Some("tester")).await["note"], "This account was signed in already.");
    assert_eq!(sign_in(Some("bob")).await["error"]["code"], "in_use");

    // The computer restarts.
    drop(agent);
    eventually("nobody", async || lab.one("Desk").await["online"] == false).await;
    let v = json_of(&say(&c, "computer_list", json!({})).await);
    assert!(v["computers"][0]["state"] == "signed_out" && v["computers"][0]["can_sign_in"] == json!(["TESTPC\\tester", "TESTPC\\bob"]), "{v}");
    let v = exec(&c, "Desk", json!([{"action": "wait", "ms": 1}])).await;
    assert!(v["error"]["code"] == "signed_out" && v["error"]["message"].as_str().unwrap().contains("sign_in"), "{v}");

    // Off until an administrator allows it, and each time with a yes for this account alone.
    lab.rules(&id, |r| r["permissions"]["unlock"] = json!(false)).await;
    assert_eq!(sign_in(Some("tester")).await["error"]["code"], "not_allowed");
    assert!(!say(&c, "computer_list", json!({})).await.contains("bob"));
    lab.rules(&id, |r| r["permissions"]["unlock"] = json!(true)).await;
    assert_eq!(sign_in(None).await["error"]["code"], "invalid_request");
    assert_eq!(sign_in(Some("eve")).await["error"]["code"], "not_found");
    assert_eq!(sign_in(Some("old")).await["error"]["code"], "unlock_refused");
    assert_eq!(sign_in(Some("tester")).await["error"]["code"], "approval_required");
    let w = lab.hub.admin.get("/native/approvals?pending=true&manager=computer").await;
    let w = w.as_array().unwrap().iter().find(|a| a["op"] == "computer_sign_in").cloned().unwrap();
    let seen = lab.hub.admin.get(&format!("/native/approvals/{}", w["id"].as_str().unwrap())).await.to_string();
    assert!(seen.contains("tester") && seen.contains("Sign an account in"), "{seen}");
    lab.hub.admin.post(&format!("/native/approvals/{}/decide", w["id"].as_str().unwrap()), json!({"approve": true})).await;
    assert_eq!(sign_in(Some("bob")).await["error"]["code"], "approval_required", "the yes was for the other one");

    // Signed in: the service starts the agent there, and the app can work.
    let (v, agent) = tokio::join!(sign_in(Some("tester")), async {
        tokio::time::sleep(Duration::from_millis(800)).await;
        lab.agent("Desk", None)
    });
    assert!(v["ok"] == true && v["locks_again_after_secs"] == 180, "{v}");
    assert_eq!(exec(&c, "Desk", json!([{"action": "wait", "ms": 1}])).await["ok"], true);
    let h = lab.hub.admin.get("/native/activity?manager=computer").await.to_string();
    assert!(h.contains("computer_sign_in") && h.contains("TESTPC"), "{h}");

    // Without its access the service is gone too.
    lab.hub.admin.post(&format!("/computers/{id}/revoke"), json!({})).await;
    eventually("no service", async || lab.one("Desk").await["service"].is_null()).await;
    drop((agent, service));
}
