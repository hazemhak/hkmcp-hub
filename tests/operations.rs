//! Network changes, restarts, backups and moving a hub.
mod common;
use common::*;
use reqwest::Method;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

fn at(u: &User, base: String) -> User {
    User { base, ..u.clone() }
}

#[tokio::test(flavor = "multi_thread")]
async fn network_change_confirmed_at_the_new_address() {
    let mut hub = TestHub::new().await;
    hub.add_mock("Mock", json!({})).await;
    let key = hub.key(json!({"name": "k"})).await;
    let mut n = hub.admin.get("/settings").await["settings"]["network"].clone();
    let (port, mcp) = (free_port(), free_port());
    n["port"] = json!(port);
    n["mcp_port"] = json!(mcp);
    n["mcp_path"] = json!("/connect");
    n["tls"] = json!("self_signed");
    let c = hub.admin.post("/network/apply", json!({"network": n})).await;
    let new = format!("https://127.0.0.1:{port}");
    assert_eq!(c["url"], new);
    wait_healthy(&new).await;
    // Both addresses work until the change is confirmed, and only the new one can confirm it.
    let id = json!({"id": c["id"]});
    assert_eq!(hub.admin.call(Method::POST, "/network/confirm", Some(id.clone())).await.0, 409);
    let moved = at(&hub.admin, new.clone());
    assert_eq!(moved.call(Method::POST, "/network/confirm", Some(id)).await.0, 200);
    let old = hub.base().to_string();
    eventually("the old address to close", async || client().get(format!("{old}/health")).send().await.is_err()).await;
    // Dashboard and MCP are apart now.
    let post = async |url: String| {
        client().post(url).bearer_auth(&key).header("accept", "application/json, text/event-stream").json(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}})).send().await.unwrap().status().as_u16()
    };
    assert_eq!(post(format!("https://127.0.0.1:{mcp}/connect")).await, 200);
    assert_eq!(post(format!("https://127.0.0.1:{port}/connect")).await, 404);
    assert_eq!(client().get(format!("https://127.0.0.1:{mcp}/api/v1/auth/state")).send().await.unwrap().status(), 404);
    // It survives a restart.
    hub.proc = None;
    hub.proc = Some(start(&hub.dir, hub.port));
    wait_healthy(&new).await;
    assert_eq!(moved.get("/settings").await["settings"]["network"]["mcp_path"], "/connect");
}

#[tokio::test(flavor = "multi_thread")]
async fn network_change_rolls_back_after_a_minute() {
    let hub = TestHub::new().await;
    let busy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut n = hub.admin.get("/settings").await["settings"]["network"].clone();
    n["port"] = json!(busy.local_addr().unwrap().port());
    let (s, v) = hub.admin.call(Method::POST, "/network/apply", Some(json!({"network": n}))).await;
    assert_eq!(s, 409, "a busy port is refused: {v}");
    let check = hub.admin.post("/network/check", json!({"bind": "127.0.0.1", "port": n["port"]})).await;
    assert_eq!(check["free"], false);

    let port = free_port();
    n["port"] = json!(port);
    let t = Instant::now();
    hub.admin.post("/network/apply", json!({"network": n})).await;
    wait_healthy(&format!("http://127.0.0.1:{port}")).await;
    // Nobody confirms.
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let s = hub.admin.get("/settings").await;
        if s["pending"].is_null() {
            assert_eq!(s["settings"]["network"]["port"], hub.port);
            assert!(s["last_rollback"].is_string());
            break;
        }
        assert!(t.elapsed().as_secs() < 75, "{s}");
    }
    assert!(t.elapsed().as_secs() >= 59, "rolled back after {:?}", t.elapsed());
    eventually("the new address to close", async || client().get(format!("http://127.0.0.1:{port}/health")).send().await.is_err()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn settings_history_and_rollback() {
    let hub = TestHub::new().await;
    hub.settings(|s| s["general"]["server_name"] = json!("Second")).await;
    hub.settings(|s| s["general"]["server_name"] = json!("Third")).await;
    let h = hub.admin.get("/settings/history").await;
    assert_eq!(h[0]["changes"], json!(["general.server_name"]), "{h}");
    hub.admin.post("/settings/rollback", json!({"id": h[0]["id"]})).await;
    assert_eq!(hub.admin.get("/auth/state").await["server_name"], "Second");
    let mut s = hub.admin.get("/settings").await["settings"].clone();
    s["gateway"]["call_timeout_secs"] = json!(0);
    assert_eq!(hub.admin.call(Method::PUT, "/settings", Some(json!({"settings": s}))).await.0, 400);
}

#[tokio::test(flavor = "multi_thread")]
async fn restart_keeps_everything() {
    let hub = TestHub::new().await;
    hub.add_mock("Mock", json!({})).await;
    let key = hub.key(json!({"name": "k"})).await;
    let before = hub.admin.get("/system").await["started_at"].as_i64().unwrap();
    hub.admin.post("/system/restart", json!({})).await;
    eventually("the restart", async || {
        let r = hub.admin.http.get(format!("{}/api/v1/system", hub.base())).send().await;
        match r {
            Ok(r) if r.status() == 200 => r.json::<Value>().await.unwrap()["started_at"].as_i64().unwrap() > before,
            _ => false,
        }
    })
    .await;
    let c = hub.mcp("", &key).await;
    assert_eq!(say(&c, "mock__echo", json!({"text": "back"})).await, "back");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn stops_cleanly_on_sigterm() {
    let mut hub = TestHub::new().await;
    hub.add_mock("Mock", json!({})).await;
    let c = hub.mcp("", &hub.key(json!({"name": "k"})).await).await;
    let pid: i32 = say(&c, "mock__instance", json!({})).await.split('/').next().unwrap().parse().unwrap();
    let p = hub.proc.as_mut().unwrap();
    let t = Instant::now();
    unsafe { libc::kill(p.0.id() as i32, libc::SIGTERM) };
    let st = tokio::task::block_in_place(|| p.0.wait()).unwrap();
    assert!(st.success() && t.elapsed() < Duration::from_secs(10), "{st} after {:?}", t.elapsed());
    assert_ne!(unsafe { libc::kill(pid, 0) }, 0, "the server process is gone too");
}

#[tokio::test(flavor = "multi_thread")]
async fn backup_moves_a_hub_to_another_machine() {
    let hub = TestHub::new().await;
    hub.add(json!({"name": "Mock", "kind": "stdio", "config": {"command": MOCK}, "secrets": {"env": {"API_TOKEN": "moved-secret"}}})).await;
    let key = hub.key(json!({"name": "k"})).await;
    let b = hub.admin.post("/backups", json!({"passphrase": "correct horse battery"})).await;
    let file = hub.admin.http.get(format!("{}/api/v1/backups/{}", hub.base(), b["name"].as_str().unwrap())).send().await.unwrap().bytes().await.unwrap();
    assert!(file.starts_with(b"age-encryption.org/v1"));

    let other = TestHub::new().await;
    let up = other.admin.http.post(format!("{}/api/v1/backup-upload", other.base())).header("x-csrf-token", &other.admin.csrf).body(file).send().await.unwrap();
    let name = up.json::<Value>().await.unwrap()["name"].as_str().unwrap().to_string();
    let path = format!("/backups/{name}/restore");
    assert_eq!(other.admin.call(Method::POST, &path, Some(json!({"check": true}))).await.0, 400);
    let r = other.admin.post(&path, json!({"check": true, "passphrase": "correct horse battery"})).await;
    assert_eq!((r["users"].as_i64(), r["servers"].as_i64()), (Some(1), Some(1)), "{r}");
    other.admin.post(&path, json!({"passphrase": "correct horse battery"})).await;
    // The restored hub keeps the first one's settings, so it moves to that port once it is free.
    drop(hub.proc);
    let base = hub.admin.base.clone();
    wait_healthy(&base).await;
    let again = User::login(&base, "admin", PASSWORD).await;
    assert_eq!(again.get("/servers").await.as_array().unwrap().len(), 1);
    let moved = TestHubAt { user: again };
    assert_eq!(moved.echo(&key).await, "moved-secret");
}
struct TestHubAt {
    user: User,
}
impl TestHubAt {
    /// Reads the secret through the restored server, which proves it was decrypted.
    async fn echo(&self, key: &str) -> String {
        let r = self.user.post("/playground/default/run", json!({"kind": "tool", "name": "mock__env", "arguments": {"name": "API_TOKEN"}})).await;
        assert!(!key.is_empty() && r["ok"] == true, "{r}");
        r["result"]["content"][0]["text"].as_str().unwrap().into()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn configuration_export_and_import() {
    let hub = TestHub::new().await;
    let id = hub.add(json!({"name": "Mock", "kind": "stdio", "config": {"command": MOCK}, "secrets": {"env": {"API_TOKEN": "x-secret-x"}}})).await;
    hub.admin.post("/groups", json!({"slug": "home", "name": "Home", "servers": [{"server_id": id, "tools": ["echo"]}]})).await;
    let e = hub.admin.get("/config/export").await;
    let other = TestHub::new().await;
    let dry = other.admin.post("/config/import", json!({"data": e, "dry_run": true})).await;
    assert_eq!((dry["servers"][0].as_str(), dry["groups"][0].as_str()), (Some("Mock"), Some("Home")), "{dry}");
    assert_eq!(other.admin.get("/servers").await, json!([]));
    other.admin.post("/config/import", json!({"data": e})).await;
    let s = other.admin.get("/servers").await;
    assert_eq!((s[0]["name"].as_str(), s[0]["enabled"].as_bool()), (Some("Mock"), Some(false)), "off until its credential is entered");
    let g = other.admin.get("/groups").await;
    assert_eq!(g[1]["servers"][0]["tools"], json!(["echo"]), "{g}");

    let j = json!({"mcpServers": {"a": {"command": MOCK}, "b": {"command": "bash"}, "c": {"url": "https://example.com/mcp"}}}).to_string();
    let r = other.admin.post("/servers/import", json!({"json": j})).await;
    let ok: Vec<_> = r["servers"].as_array().unwrap().iter().map(|s| s["ok"].as_bool().unwrap()).collect();
    assert_eq!(ok, [true, false, true], "{r}");
    assert!(other.admin.get("/servers/export").await["file"]["mcpServers"]["a"]["command"] == MOCK);
}

#[tokio::test(flavor = "multi_thread")]
async fn command_line_tools() {
    let mut hub = TestHub::new().await;
    let run = |args: &[&str], input: &str| {
        use std::io::Write;
        let mut c = std::process::Command::new(HUB)
            .arg("--data-dir")
            .arg(&hub.dir)
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        c.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        let o = c.wait_with_output().unwrap();
        (o.status.code().unwrap(), String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr))
    };
    let (code, out) = run(&["status"], "");
    assert!(code == 0 && out.contains("ok at"), "{out}");
    assert_eq!(run(&["healthcheck"], "").0, 0);
    let out_file = hub.dir.join("copy.hkbak");
    let (code, out) = run(&["backup", "-o", out_file.to_str().unwrap()], "");
    assert!(code == 0 && out_file.exists(), "{out}");
    let (code, out) = run(&["restore", "--check", out_file.to_str().unwrap()], "");
    assert!(code == 0 && out.contains("1 users"), "{out}");
    assert_eq!(run(&["reset-password", "nobody"], "another long password\n").0, 1);
    assert_eq!(run(&["reset-password", "admin"], "another long password\n").0, 0);
    User::login(hub.base(), "admin", "another long password").await;
    hub.proc = None;
    assert_eq!(run(&["status"], "").0, 3);
    let run = |args: &[&str]| std::process::Command::new(HUB).arg("--data-dir").arg(&hub.dir).args(args).output().unwrap().status.code().unwrap();
    assert_eq!(run(&["reset-network"]), 0);
}
