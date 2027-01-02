//! The SSH Manager against real OpenSSH servers on this machine, and the kept PowerShell sessions where `pwsh` is installed.
//! Everything happens in temporary folders. No account or setting of the machine
//! is changed.
#![cfg(target_os = "linux")]
mod common;
#[path = "common/ssh.rs"]
mod ssh;
use common::*;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use ssh::*;
use std::time::{Duration, Instant};

async fn manager_on(hub: &TestHub, m: &str) {
    hub.admin.post(&format!("/servers/native-{m}/enabled"), json!({"enabled": true})).await;
}
async fn add(hub: &TestHub, mut t: Value, more: Value) -> String {
    t.as_object_mut().unwrap().extend(more.as_object().cloned().unwrap());
    hub.admin.post("/native/targets", t).await["id"].as_str().unwrap().into()
}
async fn try_run(u: &User, op: &str, params: Value) -> (StatusCode, Value) {
    u.call(Method::POST, "/native/run", Some(json!({"op": op, "params": params, "confirm": true}))).await
}
async fn run(hub: &TestHub, op: &str, params: Value) -> Value {
    let (s, v) = try_run(&hub.admin, op, params).await;
    assert_eq!(s, 200, "{op}: {v}");
    v
}
async fn fails(hub: &TestHub, op: &str, params: Value) -> String {
    let (s, v) = try_run(&hub.admin, op, params).await;
    assert_ne!(s, 200, "{op} should fail: {v}");
    v["error"]["code"].as_str().unwrap_or_default().into()
}
async fn sh(hub: &TestHub, id: &str, command: &str) -> Value {
    run(hub, "ssh_execute", json!({"server_id": id, "command": command})).await
}
fn result(s: &str) -> Value {
    serde_json::from_str(s).unwrap_or_else(|_| panic!("not JSON: {s}"))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_is_added_checked_and_watched() {
    let (hub, sshd) = (TestHub::new().await, Sshd::new());
    // Both managers are off after an update, and nothing of them shows.
    let servers = hub.admin.get("/servers").await;
    assert_eq!(servers.as_array().unwrap().len(), 0);
    let cat = hub.admin.get("/native/catalog").await;
    assert!(cat["enabled"].as_object().is_some_and(|m| m.len() == 5 && m.values().all(|v| *v == false)), "{}", cat["enabled"]);
    manager_on(&hub, "ssh").await;

    // The key of an unknown server is shown and never accepted silently.
    let mut t = sshd.target("ssh", "box");
    t.as_object_mut().unwrap().remove("host_key");
    let (s, v) = hub.admin.call(Method::POST, "/native/test", Some(t.clone())).await;
    assert_eq!((s.as_u16(), v["error"]["code"].as_str()), (502, Some("host_key_unknown")), "{v}");
    assert_eq!(v["error"]["fingerprint"], json!(sshd.fingerprint()));
    assert!(!sshd.log().contains("Accepted "), "signed in before the key was confirmed");
    // Saved without a key, the server stays unusable until an administrator confirms it.
    let id = hub.admin.post("/native/targets", t.clone()).await["id"].as_str().unwrap().to_string();
    assert_eq!(fails(&hub, "ssh_connect", json!({"server_id": id})).await, "host_key_unknown");
    let v = hub.admin.get(&format!("/native/targets/{id}")).await;
    assert_eq!(v["seen_fingerprint"], json!(sshd.fingerprint()));
    let (s, _) = hub.admin.call(Method::POST, &format!("/native/targets/{id}/host-key"), Some(json!({"fingerprint": "SHA256:other", "trust": true}))).await;
    assert_eq!(s, 409);
    hub.admin.post(&format!("/native/targets/{id}/host-key"), json!({"fingerprint": sshd.fingerprint(), "trust": true})).await;
    let v = run(&hub, "ssh_connect", json!({"server_id": id})).await;
    assert_eq!(v["state"], "connected", "{v}");

    // Detection and the standard answers.
    let v = hub.admin.get(&format!("/native/targets/{id}")).await;
    assert!(v["facts"]["os"].as_str().is_some_and(|o| !o.is_empty()) && v["facts"]["sftp"] == true, "{v}");
    assert_eq!(v["profile"], "monitoring");
    let v = run(&hub, "ssh_system_status", json!({"server_id": "BOX"})).await;
    assert!(v["memory"]["total"].as_u64().unwrap() > 1 << 20 && v["disks"].as_array().is_some_and(|d| !d.is_empty()), "{v}");
    assert!((0.0..=100.0).contains(&v["cpu"]["percent"].as_f64().unwrap()), "{v}");
    let v = run(&hub, "ssh_list_processes", json!({"server_id": id, "filter": "sshd"})).await;
    assert!(v["total"].as_u64().unwrap() > 0, "{v}");
    let v = run(&hub, "ssh_network_status", json!({"server_id": id})).await;
    assert!(v["interfaces"].as_array().is_some_and(|i| !i.is_empty()), "{v}");
    let v = run(&hub, "ssh_list_packages", json!({"server_id": id, "filter": "openssh"})).await;
    assert!(v["total"].as_u64().unwrap() > 0, "{v}");
    let v = hub.admin.get("/native/status?manager=ssh").await;
    assert!(v[&id]["sample"]["values"]["memory"]["percent"].is_number(), "{v}");

    // One connection served all of this.
    assert_eq!(sshd.logins(), 1);
    run(&hub, "ssh_disconnect", json!({"server_id": id})).await;
    hub.admin.get("/native/status?manager=ssh").await;
    assert_eq!(sshd.logins(), 1, "looking at the dashboard reopened a connection that was closed on purpose");

    // A key with a passphrase, with the wrong one, and an address nobody listens on.
    let mut l = sshd.target("ssh", "locked");
    l["secret"] = json!({"key": sshd.key("locked"), "passphrase": "wrong"});
    let (s, v) = hub.admin.call(Method::POST, "/native/test", Some(l.clone())).await;
    assert_eq!((s.as_u16(), v["error"]["code"].as_str()), (400, Some("bad_key")), "{v}");
    l["secret"]["passphrase"] = json!("key passphrase");
    let v = hub.admin.post("/native/test", l.clone()).await;
    assert!(v["latency_ms"].is_number(), "{v}");
    l["port"] = json!(free_port());
    let (_, v) = hub.admin.call(Method::POST, "/native/test", Some(l.clone())).await;
    assert_eq!(v["error"]["code"], "refused", "{v}");
    for bad in [json!({"host": "http://x"}), json!({"host": "-oProxyCommand=x"}), json!({"port": 0}), json!({"name": ""}), json!({"username": ""})] {
        let mut t = sshd.target("ssh", "bad");
        t.as_object_mut().unwrap().extend(bad.as_object().cloned().unwrap());
        let (s, v) = hub.admin.call(Method::POST, "/native/targets", Some(t)).await;
        assert_eq!(s, 400, "{v}");
    }

    // Secrets never come back, and are encrypted on disk.
    // Several people adding servers at the same moment do not lose each other's credentials.
    let all = futures::future::join_all((0..12).map(|i| add(&hub, sshd.target("ssh", &format!("many {i}")), json!({})))).await;
    for id in &all {
        assert_eq!(hub.admin.call(Method::DELETE, &format!("/native/targets/{id}"), None).await.0, 200);
    }
    let secret = sshd.key("user");
    let line = secret.lines().nth(1).unwrap();
    for p in [format!("/native/targets/{id}"), "/native/targets".into(), "/native/credentials".into(), "/config/export".into(), "/native/activity".into()] {
        let (_, v) = hub.admin.call(Method::GET, &p, None).await;
        assert!(!v.to_string().contains(line), "{p} shows the key");
    }
    for f in ["hub.db", "hub.db-wal"] {
        let d = std::fs::read(hub.dir.join(f)).unwrap_or_default();
        assert!(!d.windows(line.len()).any(|w| w == line.as_bytes()), "{f} holds the key as text");
    }
    assert!(!hub.log().contains(line));

    // A copy has no secret and is off.
    let v = hub.admin.post(&format!("/native/targets/{id}/duplicate"), json!({})).await;
    assert_eq!((v["name"].as_str(), v["enabled"].as_bool(), v["credential_id"].is_null()), (Some("box 2"), Some(false), true), "{v}");
    let (s, _) = hub.admin.call(Method::POST, &format!("/native/targets/{}/enabled", v["id"].as_str().unwrap()), Some(json!({"enabled": true}))).await;
    assert_eq!(s, 400);
    // The same machine as a Windows computer, without storing the key again.
    let v = hub.admin.post("/native/import", json!({"from": id})).await;
    assert_eq!((v["manager"].as_str(), v["fingerprint"].as_str()), (Some("windows"), Some(sshd.fingerprint().as_str())), "{v}");
    assert_eq!(hub.admin.get("/native/credentials").await.as_array().unwrap().len(), 1);
    hub.admin.call(Method::DELETE, &format!("/native/targets/{id}"), None).await;
    assert_eq!(hub.admin.get("/native/targets?manager=ssh").await.as_array().unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn clients_get_only_what_was_allowed() {
    let (hub, sshd) = (TestHub::new().await, Sshd::new());
    manager_on(&hub, "ssh").await;
    let id = add(&hub, sshd.target("ssh", "box"), json!({})).await;
    let key = hub.key(json!({"name": "assistant"})).await;
    let c = hub.mcp("", &key).await;
    let names = async |c: &rmcp::service::RunningService<_, _>| -> Vec<String> {
        rmcp::Peer::list_all_tools(c).await.unwrap().iter().map(|t| t.name.to_string()).collect()
    };

    // Compact mode, and Monitoring for a new server: nothing that runs commands or reads files.
    let n = names(&c).await;
    assert!(n.contains(&"ssh_servers".into()) && n.contains(&"ssh_status".into()), "{n:?}");
    assert!(!n.iter().any(|t| ["ssh_execute", "ssh_files", "ssh_power", "ssh_system_status"].contains(&t.as_str()) || t.starts_with("windows")), "{n:?}");
    let v = result(&say(&c, "ssh_servers", json!({"action": "list"})).await);
    assert_eq!((v["total"].as_u64(), v["servers"][0]["permissions"].as_str()), (Some(1), Some("monitoring")), "{v}");
    let v = result(&say(&c, "ssh_status", json!({"action": "memory", "server_id": "box"})).await);
    assert!(v["memory"]["total"].is_number(), "{v}");
    // Hidden actions are refused too, also when they are guessed.
    let r = call(&c, "ssh_execute", json!({"action": "run", "server_id": "box", "command": "id"})).await;
    assert!(r.as_ref().map_or(true, |r| r.is_error == Some(true)), "{r:?}");
    assert!(call(&c, "ssh_system_status", json!({"server_id": "box"})).await.is_err(), "a Full mode tool answers in Compact mode");
    // Nobody can name an address of their own.
    let r = say(&c, "ssh_status", json!({"action": "memory", "server_id": "127.0.0.1"})).await;
    assert!(r.contains("not_found"), "{r}");
    let r = call(&c, "ssh_status", json!({"action": "memory", "server_id": "box", "host": "10.0.0.1"})).await;
    assert!(r.as_ref().map_or(true, |r| r.is_error == Some(true)), "{r:?}");

    // Administrator still has to ask for commands.
    hub.settings(|s| s["native"]["approval_wait_secs"] = json!(0)).await;
    hub.admin.post(&format!("/native/targets/{id}/permissions"), json!({"rule": {"profile": "administrator"}})).await;
    assert!(names(&c).await.contains(&"ssh_execute".into()));
    let run = async |cmd: &str| result(&say(&c, "ssh_execute", json!({"action": "run", "server_id": "box", "command": cmd})).await);
    let dir = tempfile::tempdir().unwrap();
    let mark = format!("echo x >> {}/count", dir.path().display());
    let v = run(&mark).await;
    assert_eq!(v["error"]["code"], "approval_required", "{v}");
    let waiting = hub.admin.get("/native/approvals?pending=true").await;
    assert_eq!(waiting.as_array().unwrap().len(), 1, "{waiting}");
    let a = waiting[0]["id"].as_str().unwrap();
    let v = hub.admin.get(&format!("/native/approvals/{a}")).await;
    assert_eq!((v["params"]["command"].as_str(), v["client"].as_str(), v["risk"].as_str()), (Some(mark.as_str()), Some("assistant"), Some("high")), "{v}");
    // Only a signed-in administrator decides.
    let (_, op) = hub.user("olga", "operator").await;
    let (s, _) = op.call(Method::POST, &format!("/native/approvals/{a}/decide"), Some(json!({"approve": true}))).await;
    assert_eq!(s, 403);
    assert_eq!(op.get("/native/approvals").await, json!([]));
    let r = client().post(format!("{}/api/v1/native/approvals/{a}/decide", hub.base())).bearer_auth(&key).json(&json!({"approve": true})).send().await.unwrap();
    assert_eq!(r.status(), 401);
    hub.admin.post(&format!("/native/approvals/{a}/decide"), json!({"approve": true})).await;
    // It fits this request only, and once.
    assert_eq!(run(&format!("{mark}; id")).await["error"]["code"], "approval_required");
    let both = tokio::join!(run(&mark), run(&mark), run(&mark));
    let ran = [&both.0, &both.1, &both.2].iter().filter(|v| v["exit_code"] == 0).count();
    assert_eq!(ran, 1, "{both:?}");
    assert_eq!(std::fs::read_to_string(dir.path().join("count")).unwrap(), "x\n");
    // Rejected stays rejected.
    let waiting = hub.admin.get("/native/approvals?pending=true").await;
    for w in waiting.as_array().unwrap() {
        hub.admin.post(&format!("/native/approvals/{}/decide", w["id"].as_str().unwrap()), json!({"approve": false})).await;
    }
    assert_eq!(run(&mark).await["error"]["code"], "rejected");
    // A call that waits goes on by itself once it is approved.
    hub.settings(|s| s["native"]["approval_wait_secs"] = json!(20)).await;
    let (v, ()) = tokio::join!(run("echo waited"), async {
        eventually("the request shows", async || {
            let w = hub.admin.get("/native/approvals?pending=true").await;
            let Some(id) = w[0]["id"].as_str() else { return false };
            hub.admin.post(&format!("/native/approvals/{id}/decide"), json!({"approve": true})).await;
            true
        })
        .await;
    });
    assert_eq!(v["stdout"], "waited\n", "{v}");
    hub.settings(|s| s["native"]["approval_wait_secs"] = json!(0)).await;

    // Limits of one client: other servers disappear, and denied tools too.
    let keys = hub.admin.get("/native/clients").await;
    let me = keys.as_array().unwrap().iter().find(|k| k["name"] == "assistant").unwrap()["id"].as_str().unwrap().to_string();
    let limit = async |v: Value| {
        let mut b = json!({"id": me});
        b.as_object_mut().unwrap().extend(v.as_object().cloned().unwrap());
        let (s, v) = hub.admin.call(Method::PUT, "/native/clients", Some(b)).await;
        assert_eq!(s, 200, "{v}");
    };
    limit(json!({"targets": []})).await;
    assert_eq!(result(&say(&c, "ssh_servers", json!({"action": "list"})).await)["total"], 0);
    limit(json!({"rule": {"deny": ["category:commands"]}})).await;
    assert!(!names(&c).await.contains(&"ssh_execute".into()));
    limit(json!({"mode": "full"})).await;
    let n = names(&c).await;
    assert!(
        n.contains(&"ssh_system_status".into()) && n.contains(&"ssh_reboot".into()) && !n.contains(&"ssh_servers".into()) && !n.contains(&"ssh_files".into()),
        "{n:?}"
    );
    limit(json!({"rule": {"profile": "monitoring"}, "mode": "full"})).await;
    assert!(!names(&c).await.contains(&"ssh_reboot".into()));
    limit(json!({})).await;
    // A whole category off.
    hub.settings(|s| s["native"]["ssh_categories_off"] = json!(["commands", "power"])).await;
    let n = names(&c).await;
    assert!(!n.contains(&"ssh_execute".into()) && !n.contains(&"ssh_power".into()) && n.contains(&"ssh_files".into()), "{n:?}");
    // A read-only key never sees what changes something.
    let ro = hub.mcp("", &hub.key(json!({"name": "reader", "read_only": true})).await).await;
    hub.settings(|s| s["native"]["ssh_categories_off"] = json!([])).await;
    let tools = rmcp::Peer::list_all_tools(&ro).await.unwrap();
    let files = tools.iter().find(|t| t.name == "ssh_files").unwrap();
    let schema = serde_json::to_string(&files.input_schema).unwrap();
    assert!(schema.contains("\"list\"") && !schema.contains("\"delete\""), "{schema}");
    // One tool switched off for everyone.
    hub.admin.call(Method::PATCH, "/tools", Some(json!({"tools": [{"server_id": "native-ssh", "name": "ssh_reboot"}], "enabled": false}))).await;

    // Off means gone, connections included.
    hub.admin.post("/servers/native-ssh/enabled", json!({"enabled": false})).await;
    assert!(names(&c).await.is_empty());
    let (s, _) = try_run(&hub.admin, "ssh_connect", json!({"server_id": id})).await;
    assert_eq!(s, 409);
    // The history knows who did what, without the output.
    let v = hub.admin.get("/native/activity?q=waited").await;
    let e = &v["entries"][0];
    assert_eq!((e["client"].as_str(), e["op"].as_str(), e["approval"].as_str()), (Some("assistant"), Some("ssh_execute"), Some("approved by admin")), "{v}");
}

#[tokio::test(flavor = "multi_thread")]
async fn files_stay_whole_and_inside() {
    let (hub, sshd) = (TestHub::new().await, Sshd::new());
    manager_on(&hub, "ssh").await;
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path().canonicalize().unwrap();
    let id = add(&hub, sshd.target("ssh", "box"), json!({"config": {"allowed_paths": [d.join("ok")]}, "rule": {"profile": "operator"}})).await;
    std::fs::create_dir_all(d.join("ok/sub")).unwrap();
    std::fs::write(d.join("secret"), "s").unwrap();
    std::os::unix::fs::symlink(d.join("secret"), d.join("ok/way-out")).unwrap();
    std::os::unix::fs::symlink(&d, d.join("ok/out")).unwrap();
    use std::os::unix::ffi::OsStrExt;
    let _ = std::fs::write(d.join("ok/sub").join(std::ffi::OsStr::from_bytes(b"caf\xe9.txt")), "latin");
    let p = |s: &str| d.join(s).display().to_string();
    let with = |v: Value| {
        let mut a = json!({"server_id": id});
        a.as_object_mut().unwrap().extend(v.as_object().cloned().unwrap());
        a
    };

    // Names in any language, quotes and all.
    let odd = p("ok/ملف \"quoted\" $(touch x) 'and' 文件.txt");
    run(&hub, "ssh_write_file", with(json!({"path": odd, "content": "héllo\n"}))).await;
    assert_eq!(std::fs::read_to_string(&odd).unwrap(), "héllo\n");
    let v = run(&hub, "ssh_read_file", with(json!({"path": odd}))).await;
    assert_eq!(v["content"], "héllo\n");
    assert_eq!(fails(&hub, "ssh_write_file", with(json!({"path": odd, "content": "x"}))).await, "exists");
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o640);
    std::fs::set_permissions(&odd, mode).unwrap();
    let v = run(&hub, "ssh_write_file", with(json!({"path": odd, "content": "new", "overwrite": true, "backup": true}))).await;
    assert_eq!(std::fs::read_to_string(v["backup"].as_str().unwrap()).unwrap(), "héllo\n");
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&odd).unwrap().permissions()) & 0o777, 0o640);
    // A listing with a name that is not UTF-8 still works.
    let v = run(&hub, "ssh_list_directory", with(json!({"path": p("ok/sub")}))).await;
    assert_eq!(v["total"], 1, "{v}");
    run(&hub, "ssh_create_directory", with(json!({"path": p("ok/a/b/c")}))).await;
    run(&hub, "ssh_copy", with(json!({"path": odd, "to": p("ok/a/copy.txt")}))).await;
    run(&hub, "ssh_move", with(json!({"path": p("ok/a/copy.txt"), "to": p("ok/a/b/moved.txt")}))).await;
    run(&hub, "ssh_rename", with(json!({"path": p("ok/a/b/moved.txt"), "name": "named.txt"}))).await;
    let v = run(&hub, "ssh_search_files", with(json!({"path": p("ok"), "name": "NAMED"}))).await;
    assert_eq!(v["entries"][0]["path"], json!(p("ok/a/b/named.txt")), "{v}");
    let v = run(&hub, "ssh_file_info", with(json!({"path": p("ok/a/b/named.txt")}))).await;
    assert_eq!(v["size"], 3, "{v}");
    assert_eq!(fails(&hub, "ssh_delete", with(json!({"path": p("ok/a")}))).await, "not_empty");
    run(&hub, "ssh_delete", with(json!({"path": p("ok/a"), "recursive": true}))).await;
    assert!(!d.join("ok/a").exists());

    // A client of the Operator profile stays in the allowed folder, whatever way it tries.
    let c = hub.mcp("", &hub.key(json!({"name": "op"})).await).await;
    hub.settings(|s| s["native"]["approval_wait_secs"] = json!(0)).await;
    let ask = async |action: &str, path: String| {
        result(&say(&c, "ssh_files", json!({"action": action, "server_id": "box", "path": path})).await)["error"]["code"].as_str().unwrap_or("ok").to_string()
    };
    assert_eq!(ask("list", p("ok")).await, "ok");
    for (action, path) in [
        ("list", p("")),
        ("read", p("secret")),
        ("read", p("ok/way-out")),
        ("list", p("ok/out")),
        ("read", p("ok/out/secret")),
        ("read", "/etc/passwd".into()),
        ("create_directory", p("ok/out/new")),
        ("create_directory", p("okay")),
    ] {
        assert_eq!(ask(action, path.clone()).await, "outside", "{action} {path}");
    }
    assert_eq!(ask("read", p("ok/../secret")).await, "invalid_request");
    assert_eq!(ask("delete", odd.clone()).await, "approval_required");
    let r = result(&say(&c, "ssh_files", json!({"action": "write", "server_id": "box", "path": odd, "content": "x", "overwrite": true})).await);
    assert_eq!(r["error"]["code"], "approval_required", "{r}");

    // Large files go through as streams, whole or not at all.
    let big: Vec<u8> = (0..20_000_003u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
    let url = |rest: &str| format!("{}/api/v1/native/targets/{id}/{rest}", hub.base());
    let target = percent_encoding::utf8_percent_encode(&p("ok/big.bin"), percent_encoding::NON_ALPHANUMERIC).to_string();
    let send = async |q: &str, body: reqwest::Body| {
        hub.admin.http.post(url(&format!("upload?path={target}{q}"))).header("x-csrf-token", &hub.admin.csrf).body(body).send().await
    };
    let r = send("", big.clone().into()).await.unwrap();
    assert_eq!(r.status(), 200, "{}", r.text().await.unwrap());
    assert!(std::fs::read(d.join("ok/big.bin")).unwrap() == big);
    let r = send("", "x".into()).await.unwrap();
    assert_eq!(r.status(), 409);
    let r = send("&overwrite=true", "x".into()).await.unwrap();
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["error"]["code"], "confirm_required", "{v}");
    let r = hub.admin.http.get(url(&format!("download?path={target}"))).send().await.unwrap();
    assert_eq!(r.headers()["content-length"], "20000003");
    assert!(r.bytes().await.unwrap() == big);
    // The dashboard asks first, so that it can show what is wrong.
    let v = hub.admin.get(&format!("/native/targets/{id}/download?path={target}&check=true")).await;
    assert_eq!(v, json!({"name": "big.bin", "size": 20_000_003}));
    let r = hub.admin.http.get(url(&format!("download?path={target}x&check=true"))).send().await.unwrap();
    assert_eq!(r.json::<Value>().await.unwrap()["error"]["code"], "not_found");
    // An upload that breaks off leaves nothing behind.
    let broken = futures::stream::iter([Ok::<_, std::io::Error>(vec![1u8; 100_000]), Err(std::io::Error::other("gone"))]);
    let _ = send("&overwrite=true&confirm=true", reqwest::Body::wrap_stream(broken)).await;
    eventually("the partial file is removed", async || {
        !std::fs::read_dir(d.join("ok")).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().ends_with(".hkmcp"))
    })
    .await;
    assert!(std::fs::read(d.join("ok/big.bin")).unwrap() == big);
    hub.settings(|s| s["native"]["max_transfer_mb"] = json!(1)).await;
    let r = hub.admin.http.get(url(&format!("download?path={target}"))).send().await.unwrap();
    assert_eq!(r.status(), 400);
}

#[tokio::test(flavor = "multi_thread")]
async fn connections_are_kept_repaired_and_limited() {
    let (hub, mut sshd) = (TestHub::new().await, Sshd::new());
    manager_on(&hub, "ssh").await;
    let id = add(&hub, sshd.target("ssh", "box"), json!({})).await;

    // Many requests at once share one connection and wait for each other.
    let t = Instant::now();
    let all = futures::future::join_all((0..12).map(|i| sh(&hub, &id, Box::leak(format!("sleep 0.3; echo {i}").into_boxed_str())))).await;
    for (i, v) in all.iter().enumerate() {
        assert_eq!(v["stdout"], json!(format!("{i}\n")), "{v}");
    }
    assert!(t.elapsed() > Duration::from_millis(850), "more than 4 ran at the same time");
    assert_eq!(sshd.logins(), 1);
    let v = sh(&hub, &id, "echo out; echo err >&2; exit 3").await;
    assert_eq!((v["exit_code"].as_i64(), v["stdout"].as_str(), v["stderr"].as_str()), (Some(3), Some("out\n"), Some("err\n")), "{v}");

    // What takes too long ends on the server too.
    let mark = format!("7{}", free_port());
    let v = run(&hub, "ssh_execute", json!({"server_id": id, "command": format!("echo begun; sleep {mark}"), "timeout_secs": 1})).await;
    assert_eq!((v["timed_out"].as_bool(), v["stdout"].as_str()), (Some(true), Some("begun\n")), "{v}");
    let running = |m: &str| {
        let o = std::process::Command::new("ps").args(["-eo", "args"]).output().unwrap();
        String::from_utf8_lossy(&o.stdout).lines().any(|l| l.starts_with(&format!("sleep {m}")))
    };
    eventually("the command is stopped", async || !running(&mark)).await;
    // And so does what nobody waits for any more.
    let body = json!({"op": "ssh_execute", "params": {"server_id": id, "command": format!("sleep {mark}")}, "confirm": true});
    let _ = tokio::time::timeout(Duration::from_millis(800), hub.admin.call(Method::POST, "/native/run", Some(body))).await;
    eventually("the abandoned command is stopped", async || !running(&mark)).await;
    // A flood of output is cut, and does not fill the memory.
    hub.settings(|s| s["native"]["max_output_kb"] = json!(64)).await;
    let v = sh(&hub, &id, "head -c 50000000 /dev/zero | tr '\\0' x").await;
    assert_eq!((v["truncated"].as_bool(), v["exit_code"].as_i64()), (Some(true), Some(0)), "{}", v["stderr"]);
    assert!(v["stdout"].as_str().unwrap().len() <= 70_000);

    // Background jobs. The usual time limit is shorter than this one.
    hub.settings(|s| s["native"]["command_timeout_secs"] = json!(1)).await;
    let v = run(&hub, "ssh_job_start", json!({"server_id": id, "command": "for i in 1 2 3; do echo $i; sleep 4; done"})).await;
    let job = v["job_id"].as_str().unwrap().to_string();
    let mut seen = String::new();
    let mut cursor = json!(0);
    eventually("the job ends", async || {
        let v = run(&hub, "ssh_job_output", json!({"job_id": job, "cursor": cursor})).await;
        seen += v["output"].as_str().unwrap_or("");
        cursor = v["cursor"].clone();
        run(&hub, "ssh_job_status", json!({"job_id": job})).await["state"] == "done"
    })
    .await;
    let v = run(&hub, "ssh_job_output", json!({"job_id": job, "cursor": cursor})).await;
    assert_eq!(seen + v["output"].as_str().unwrap(), "1\n2\n3\n");
    let v = run(&hub, "ssh_job_start", json!({"server_id": id, "command": format!("sleep {mark}")})).await;
    eventually("the job runs", async || running(&mark)).await;
    run(&hub, "ssh_job_cancel", json!({"job_id": v["job_id"]})).await;
    eventually("the job is stopped", async || !running(&mark)).await;

    // The machine goes away and comes back.
    let before = sshd.logins();
    sshd.stop();
    let state = async || hub.admin.get(&format!("/native/targets/{id}")).await["connection"]["state"].clone();
    eventually("the loss is noticed", async || state().await == "failed").await;
    sshd.start();
    eventually("the hub connects again by itself", async || state().await == "connected").await;
    assert_eq!(sshd.logins(), before + 1);
    assert_eq!(sh(&hub, &id, "echo back").await["stdout"], "back\n");

    // It comes back with another key: nothing is sent until someone looks.
    let old = sshd.fingerprint();
    sshd.stop();
    sshd.new_host_key();
    sshd.start();
    eventually("the changed key is refused", async || hub.admin.get(&format!("/native/targets/{id}")).await["connection"]["code"] == "host_key_changed").await;
    let logins = sshd.logins();
    assert_eq!(fails(&hub, "ssh_execute", json!({"server_id": id, "command": "id"})).await, "host_key_changed");
    assert_eq!(sshd.logins(), logins);
    let v = hub.admin.get(&format!("/native/targets/{id}")).await;
    assert_eq!((v["fingerprint"].as_str(), v["seen_fingerprint"].as_str()), (Some(old.as_str()), Some(sshd.fingerprint().as_str())), "{v}");
    hub.admin.post(&format!("/native/targets/{id}/host-key"), json!({"fingerprint": sshd.fingerprint(), "trust": true})).await;
    assert_eq!(sh(&hub, &id, "echo new").await["stdout"], "new\n");

    // Two servers at once, where one is down.
    let other = Sshd::new();
    let two = add(&hub, other.target("ssh", "second"), json!({})).await;
    let v = run(&hub, "ssh_execute_multiple", json!({"server_ids": [id, two], "commands": ["echo a", "echo b"]})).await;
    let r = v["results"].as_array().unwrap();
    assert!(r.len() == 2 && r.iter().all(|x| x["commands"][1]["stdout"] == "b\n"), "{v}");
    drop(other);
    let v = run(&hub, "ssh_execute_multiple", json!({"server_ids": [id, two], "commands": ["echo a"]})).await;
    let r = v["results"].as_array().unwrap();
    assert_eq!(r.iter().filter(|x| x["error"]["code"].is_string()).count(), 1, "{v}");
}

#[tokio::test(flavor = "multi_thread")]
async fn prepared_commands_and_roles() {
    let (hub, sshd) = (TestHub::new().await, Sshd::new());
    manager_on(&hub, "ssh").await;
    let g = hub.admin.post("/native/groups", json!({"manager": "ssh", "name": "home", "rule": {"profile": "operator"}})).await["id"].clone();
    let id = add(&hub, sshd.target("ssh", "box"), json!({"group_id": g})).await;
    hub.admin.post("/native/presets", json!({"manager": "ssh", "name": "say", "command": "printf '%s|' {what} {more}"})).await;
    let c = hub.mcp("", &hub.key(json!({"name": "a"})).await).await;
    let say_it = async |v: Value| result(&say(&c, "ssh_execute", json!({"action": "preset", "server_id": "box", "preset": "say", "arguments": v})).await);
    // Values stay values.
    let v = say_it(json!({"what": "$(id); `id` && x", "more": "a'b\"c"})).await;
    assert_eq!(v["stdout"], "$(id); `id` && x|a'b\"c|", "{v}");
    assert_eq!(say_it(json!({"what": "-n", "more": "x"})).await["error"]["code"], "invalid_request");
    let v = result(&say(&c, "ssh_execute", json!({"action": "preset", "server_id": "box"})).await);
    assert_eq!(v["presets"][0]["arguments"], json!(["what", "more"]), "{v}");
    let r = call(&c, "ssh_execute", json!({"action": "run", "server_id": "box", "command": "id"})).await;
    assert!(r.as_ref().map_or(true, |r| r.is_error == Some(true)), "{r:?}");

    let (_, viewer) = hub.user("vera", "viewer").await;
    let (_, operator) = hub.user("omar", "operator").await;
    let (s, v) = try_run(&viewer, "ssh_memory_usage", json!({"server_id": id})).await;
    assert_eq!(s, 200, "{v}");
    for op in ["ssh_list_directory", "ssh_disconnect", "ssh_execute"] {
        let (s, v) = try_run(&viewer, op, json!({"server_id": id, "path": "/tmp", "command": "id"})).await;
        assert!(s == 403 || s == 400, "{op}: {s} {v}");
    }
    let (s, _) = try_run(&operator, "ssh_list_directory", json!({"server_id": id, "path": "/"})).await;
    assert_eq!(s, 403, "an operator is not limited to the allowed folders");
    for (u, path) in [(&viewer, "/native/credentials"), (&operator, "/native/credentials"), (&viewer, "/native/activity"), (&operator, "/native/clients")] {
        assert_eq!(u.call(Method::GET, path, None).await.0, 403, "{path}");
    }
    for (m, path) in [(Method::POST, "/native/targets"), (Method::POST, "/native/test"), (Method::POST, "/servers/native-ssh/enabled")] {
        let (s, v) = operator
            .call(
                m,
                path,
                Some(
                    sshd.target("ssh", "x")
                        .as_object()
                        .map(|o| {
                            let mut o = o.clone();
                            o.insert("enabled".into(), json!(false));
                            json!(o)
                        })
                        .unwrap(),
                ),
            )
            .await;
        assert_eq!(s, 403, "{path}: {v}");
    }
    let v = viewer.get(&format!("/native/targets/{id}")).await;
    assert!(v.get("credential_id").is_none(), "{v}");
    // The managers cannot be deleted, copied into an export or changed like other servers.
    let (s, _) = hub.admin.call(Method::DELETE, "/servers/native-ssh", None).await;
    assert_eq!(s, 400);
    let (s, v) = hub.admin.call(Method::POST, "/servers", Some(json!({"name": "x", "kind": "native", "config": {}}))).await;
    assert_eq!(s, 400, "{v}");
}

type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;
use futures::{SinkExt, StreamExt};
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};

async fn socket(u: &User, cookie: &str, id: &str, csrf: &str, from: Option<u64>) -> Socket {
    let mut r = format!("{}/api/v1/native/terminals/{id}/socket", u.base.replace("http", "ws")).into_client_request().unwrap();
    r.headers_mut().insert("cookie", cookie.parse().unwrap());
    let mut s = tokio_tungstenite::connect_async(r).await.unwrap().0;
    s.send(Message::text(json!({"csrf": csrf, "from": from}).to_string())).await.unwrap();
    s
}
/// Reads until the output holds a text. Returns the first greeting, the output and the last message.
async fn until(s: &mut Socket, want: &str) -> (Value, String, Value) {
    let (mut hello, mut out, mut over) = (Value::Null, vec![], Value::Null);
    let read = async {
        while let Some(Ok(m)) = s.next().await {
            match m {
                Message::Binary(b) => out.extend_from_slice(&b),
                Message::Text(t) => {
                    let v = result(&t);
                    if !v["hello"].is_null() && hello.is_null() {
                        hello = v["hello"].clone();
                    }
                    if !v["over"].is_null() {
                        over = v["over"].clone();
                    }
                }
                _ => {}
            }
            if !want.is_empty() && String::from_utf8_lossy(&out).contains(want) {
                return;
            }
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(15), read).await;
    (hello, String::from_utf8_lossy(&out).into(), over)
}
async fn say_in(s: &mut Socket, text: &str) {
    s.send(Message::binary(text.as_bytes().to_vec())).await.unwrap();
}

/// Terminals: who may have them, coming back to one, much output while nobody looks, and when they end.
#[tokio::test(flavor = "multi_thread")]
async fn terminals() {
    let (hub, sshd) = (TestHub::new().await, Sshd::new());
    manager_on(&hub, "ssh").await;
    let id = add(&hub, sshd.target("ssh", "box"), json!({})).await;
    let new = format!("/native/targets/{id}/terminals");
    let size = json!({"cols": 90, "rows": 25, "keep": true});

    // Only administrators, and only their own.
    let (_, operator) = hub.user("omar", "operator").await;
    assert_eq!(operator.call(Method::POST, &new, Some(size.clone())).await.0, 403);
    assert_eq!(operator.call(Method::GET, "/native/terminals", None).await.0, 403);
    let (ada_id, ada) = hub.user("ada", "admin").await;
    let term = ada.post(&new, size.clone()).await["id"].as_str().unwrap().to_string();
    let path = format!("/native/terminals/{term}");
    assert_eq!(hub.admin.get("/native/terminals").await, json!([]));
    for (m, p) in [(Method::DELETE, path.clone()), (Method::POST, format!("{path}/input")), (Method::GET, format!("{path}/stream"))] {
        let body = (m != Method::GET).then(|| json!({"data": ""}));
        assert_eq!(hub.admin.call(m, &p, body).await.0, 404, "{p}");
    }

    // Another site can open a socket with the person's cookie. Without the page's token it learns nothing.
    let r = client().post(format!("{}/api/v1/auth/login", ada.base)).json(&json!({"username": "ada", "password": PASSWORD})).send().await.unwrap();
    let cookie = r.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();
    let csrf = r.json::<Value>().await.unwrap()["csrf"].as_str().unwrap().to_string();
    let mut s = socket(&ada, &cookie, &term, "guess", None).await;
    let (hello, out, _) = until(&mut s, "").await;
    assert!(hello.is_null() && out.is_empty(), "{hello} {out}");

    // The size, colours and typing.
    let mut s = socket(&ada, &cookie, &term, &csrf, None).await;
    say_in(&mut s, "stty size; echo $TERM; echo a$((1+1))b\n").await;
    let (hello, out, _) = until(&mut s, "a2b").await;
    assert_eq!((&hello["cols"], &hello["reset"], &hello["old_until"]), (&json!(90), &json!(true), &json!(0)), "{hello}");
    assert!(out.contains("25 90") && out.contains("xterm-256color"), "{out}");
    s.send(Message::text(json!({"size": [120, 40]}).to_string())).await.unwrap();
    say_in(&mut s, "stty size\n").await;
    let (_, out, _) = until(&mut s, "40 120").await;
    assert!(out.contains("40 120"), "{out}");

    // A second window takes it, and the first is told.
    let mut two = socket(&ada, &cookie, &term, &csrf, None).await;
    let (hello, out, _) = until(&mut two, "40 120").await;
    assert!(out.contains("a2b") && hello["old_until"].as_u64().unwrap() > 0, "{hello} {out}");
    assert_eq!(until(&mut s, "").await.2, json!({"taken": true}));

    // Nobody looks while far more is written than the hub keeps. The program does not wait, and the end is there.
    let mark = sshd.dir.path().join("finished");
    say_in(&mut two, &format!("printf '\\033[?1006h'; seq 1 400000; touch {}; echo the-$((4+4))-end\n", mark.display())).await;
    until(&mut two, "\n9\r\n").await;
    drop(two);
    eventually("the program to finish", async || mark.exists()).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let mut s = socket(&ada, &cookie, &term, &csrf, None).await;
    let (hello, out, _) = until(&mut s, "the-8-end").await;
    assert!(hello["cut"] == true && hello["from"].as_u64().unwrap() > 1 << 20, "{hello}");
    assert!(hello["before"].as_str().unwrap().contains("\u{1b}[?1006h"), "{hello}");
    assert!(out.contains("400000\r\nthe-8-end") && out.len() <= 1 << 20, "{} bytes", out.len());
    // A window that lost the network goes on where it was.
    let at = hello["from"].as_u64().unwrap() + out.len() as u64;
    drop(s);
    let mut s = socket(&ada, &cookie, &term, &csrf, Some(at)).await;
    say_in(&mut s, "echo b$((2+2))c\n").await;
    let (hello, out, _) = until(&mut s, "b4c").await;
    assert!(hello["reset"] == false && hello["from"] == json!(at) && !out.contains("399999"), "{hello} {out}");

    // Its own connection: Disconnect does not end it, a change of the connection settings does.
    run(&hub, "ssh_disconnect", json!({"server_id": id})).await;
    say_in(&mut s, "echo c$((3+3))d\n").await;
    assert!(until(&mut s, "c6d").await.1.contains("c6d"));
    say_in(&mut s, "exit 3\n").await;
    assert_eq!(until(&mut s, "").await.2["exit_code"], 3);
    ada.call(Method::DELETE, &path, None).await;
    let v = ada.get("/native/activity?manager=ssh").await;
    let line = v["entries"].as_array().unwrap().iter().find(|e| e["op"] == "ssh_terminal").cloned().unwrap_or_else(|| panic!("{v}"));
    assert!(line["user"] == "ada" && line["exit_code"] == 3, "{line}");

    // Without the switch it ends soon after its browser. With it, it stays until its owner may no longer have it.
    let short = ada.post(&new, json!({"cols": 80, "rows": 24})).await["id"].clone();
    let kept = ada.post(&new, size.clone()).await["id"].clone();
    let state = async |id: &Value| ada.get("/native/terminals").await.as_array().unwrap().iter().find(|t| &t["id"] == id).cloned().unwrap();
    eventually("the unattended terminal to close", async || state(&short).await["ended_at"].is_number()).await;
    assert!(state(&kept).await["ended_at"].is_null());
    let mut s = socket(&ada, &cookie, kept.as_str().unwrap(), &csrf, None).await;
    until(&mut s, "$").await;
    hub.admin.post(&format!("/native/targets/{id}/enabled"), json!({"enabled": false})).await;
    assert_eq!(until(&mut s, "").await.2["ended"], true);
    assert_ne!(ada.call(Method::POST, &new, Some(size.clone())).await.0, 200, "a server that is off");
    hub.admin.post(&format!("/native/targets/{id}/enabled"), json!({"enabled": true})).await;
    ada.post(&new, size).await;
    let marker = sshd.log().matches("Disconnected from").count();
    let (st, v) = hub.admin.call(Method::PATCH, &format!("/users/{ada_id}"), Some(json!({"role": "viewer"}))).await;
    assert_eq!(st, 200, "{v}");
    eventually("the terminal of a former administrator to close", async || {
        sshd.log().matches("Disconnected from").count() > marker || sshd.log().matches("disconnected by user").count() > marker
    })
    .await;
}

/// Passwords, and answering a question with the password as Synology asks for it. The server is a small one inside this test,
/// and `sudo` a stand-in that wants the same password, so no account of this machine is needed.
#[tokio::test(flavor = "multi_thread")]
async fn passwords_and_sudo() {
    let hub = TestHub::new().await;
    manager_on(&hub, "ssh").await;
    for (i, ask) in [false, true].into_iter().enumerate() {
        let s = PasswordServer::start("pass w\u{f6}rd $'\"", ask).await;
        let t = |name: &str, pw: &str| json!({"manager": "ssh", "name": format!("{name}{i}"), "host": "127.0.0.1", "port": s.port, "username": "anna", "auth": "password", "secret": {"password": pw}, "host_key": s.host_key, "mcp_enabled": true});
        let (_, v) = hub.admin.call(Method::POST, "/native/test", Some(t("x", "not this one"))).await;
        assert_eq!(v["error"]["code"], "auth_failed", "{v}");
        assert!(!v.to_string().contains("not this one"));
        let a = add(&hub, t("a", &s.password), json!({"config": {"elevation": "sudo_password"}})).await;
        assert_eq!(sh(&hub, &a, "echo hi").await["stdout"], "hi\n");
        let root = |cmd: &str| json!({"server_id": a, "command": cmd, "sudo": true, "timeout_secs": 5});
        let v = run(&hub, "ssh_execute", root("echo \"$FAKE_ROOT\"; cat; exit 4")).await;
        assert_eq!((v["stdout"].as_str(), v["exit_code"].as_i64()), (Some("yes\n"), Some(4)), "{v}");
        // The password is hidden, should a command print it.
        let v = sh(&hub, &a, "cat \"$SUDO_PASSWORD_FILE\"").await;
        assert!(!v["stdout"].as_str().unwrap().contains("w\u{f6}rd"), "{v}");
        let n = add(&hub, t("n", &s.password), json!({})).await;
        assert_eq!(fails(&hub, "ssh_execute", json!({"server_id": n, "command": "id", "sudo": true})).await, "not_allowed");
        // A sudo that refuses is an answer, not a hanging request, and nothing of the command reaches it as a password.
        std::fs::write(s.dir.path().join("password"), "changed").unwrap();
        let t0 = Instant::now();
        let (_, v) = try_run(&hub.admin, "ssh_execute", root("echo reached")).await;
        assert!(!v.to_string().contains("reached") && t0.elapsed() < Duration::from_secs(10), "{v}");
        // Wrong passwords are not tried again and again: that would lock the account.
        let bad = add(&hub, t("bad", "not this one"), json!({})).await;
        assert_eq!(fails(&hub, "ssh_connect", json!({"server_id": bad})).await, "auth_failed");
        let tries = s.refused();
        for _ in 0..3 {
            assert_eq!(fails(&hub, "ssh_connect", json!({"server_id": bad})).await, "auth_failed");
        }
        assert_eq!(s.refused(), tries);
    }
    assert!(!hub.log().contains("w\u{f6}rd"));
}

/// The switch that lets apps do everything on one server.
#[tokio::test(flavor = "multi_thread")]
async fn full_control() {
    let hub = TestHub::new().await;
    manager_on(&hub, "ssh").await;
    hub.settings(|s| s["native"]["approval_wait_secs"] = json!(0)).await;
    let s = PasswordServer::start("pass word", false).await;
    let t = |name: &str| json!({"manager": "ssh", "name": name, "host": "127.0.0.1", "port": s.port, "username": "anna", "auth": "password", "secret": {"password": s.password}, "host_key": s.host_key, "mcp_enabled": true});
    // It cannot come along with something else.
    let id = add(&hub, t("box"), json!({"config": {"full_control": true}, "rule": {"profile": "operator", "deny": ["category:files"]}})).await;
    let url = format!("/native/targets/{id}");
    let state = async || hub.admin.get(&url).await["config"]["full_control"].as_bool().unwrap();
    assert!(!state().await);
    add(&hub, t("other"), json!({"rule": {"profile": "administrator"}})).await;
    let key = hub.key(json!({"name": "assistant"})).await;
    let c = hub.mcp("", &key).await;
    let on = async |server: &str, cmd: &str, sudo: bool| {
        say(&c, "ssh_execute", json!({"action": "run", "server_id": server, "command": cmd, "sudo": sudo, "timeout_secs": 5})).await
    };
    assert!(on("box", "echo hi", false).await.contains("not_allowed"));

    // Only a signed-in administrator who has confirmed the warning turns it on.
    let switch = format!("{url}/full-control");
    let yes = json!({"on": true, "understood": true, "elevation": "sudo_password"});
    let (_, op) = hub.user("olga", "operator").await;
    assert_eq!(op.call(Method::POST, &switch, Some(yes.clone())).await.0, 403);
    let r = client().post(format!("{}/api/v1{switch}", hub.base())).bearer_auth(&key).json(&yes).send().await.unwrap();
    assert_eq!(r.status(), 401);
    assert_eq!(hub.admin.call(Method::POST, &switch, Some(json!({"on": true}))).await.0, 409);
    assert!(!state().await);
    hub.admin.post(&switch, yes.clone()).await;
    assert!(state().await);

    // Root, a restart of the server's own rules and prepared commands: nothing waits.
    let v = result(&on("box", "echo \"$FAKE_ROOT\"", true).await);
    assert_eq!((v["stdout"].as_str(), v["exit_code"].as_i64()), (Some("yes\n"), Some(0)), "{v}");
    hub.admin.post("/native/presets", json!({"manager": "ssh", "name": "Greet", "command": "echo hello", "approval": true})).await;
    let v = say(&c, "ssh_execute", json!({"action": "preset", "server_id": "box", "preset": "Greet"})).await;
    assert!(v.contains("hello"), "{v}");
    assert_eq!(hub.admin.get("/native/approvals").await, json!([]));
    let v = result(&say(&c, "ssh_servers", json!({"action": "list"})).await);
    let of = |n: &str| v["servers"].as_array().unwrap().iter().find(|s| s["name"] == n).unwrap()["full_control"].clone();
    assert_eq!((of("box"), of("other")), (json!(true), json!(false)), "{v}");
    let v = hub.admin.get("/native/activity?q=FAKE_ROOT").await;
    assert_eq!(v["entries"][0]["approval"], "full control", "{v}");
    // The server beside it still asks, also when both are named in one call.
    assert!(on("other", "echo hi", false).await.contains("approval_required"));
    let v = say(&c, "ssh_execute", json!({"action": "run_on_many", "server_ids": ["box", "other"], "commands": ["echo hi"]})).await;
    assert!(v.contains("approval_required"), "{v}");
    // People with the Operator role get nothing from it, and administrators still confirm.
    assert_eq!(try_run(&op, "ssh_execute", json!({"server_id": id, "command": "id"})).await.0, 403);
    let (_, v) = hub.admin.call(Method::POST, "/native/run", Some(json!({"op": "ssh_execute", "params": {"server_id": id, "command": "id"}}))).await;
    assert_eq!(v["error"]["code"], "confirm_required", "{v}");

    // Limits of one app stay, and so does a read-only key.
    let me = hub.admin.get("/native/clients").await.as_array().unwrap().iter().find(|k| k["name"] == "assistant").unwrap()["id"].clone();
    for rule in [json!({"profile": "monitoring"}), json!({"deny": ["ssh_execute"]})] {
        hub.admin.call(Method::PUT, "/native/clients", Some(json!({"id": me, "rule": rule}))).await;
        let v = on("box", "echo hi", false).await;
        assert!(!v.contains("exit_code"), "{v}");
    }
    hub.admin.call(Method::PUT, "/native/clients", Some(json!({"id": me}))).await;
    let ro = hub.mcp("", &hub.key(json!({"name": "reader", "read_only": true})).await).await;
    let r = call(&ro, "ssh_execute", json!({"action": "run", "server_id": "box", "command": "echo hi"})).await;
    assert!(r.as_ref().map_or(true, |r| r.is_error == Some(true)), "{r:?}");

    // An ordinary edit keeps it, a copy does not have it, and another account behind the name loses it.
    let mut b = t("box");
    b.as_object_mut().unwrap().remove("secret");
    b["credential_id"] = hub.admin.get(&url).await["credential_id"].clone();
    b["config"] = json!({"elevation": "sudo_password"});
    let edit = async |b: &Value| {
        let (s, v) = hub.admin.call(Method::PUT, &url, Some(b.clone())).await;
        assert_eq!(s, 200, "{v}");
    };
    edit(&b).await;
    assert!(state().await);
    let v = hub.admin.post(&format!("{url}/duplicate"), json!({})).await;
    assert_eq!(v["config"]["full_control"], false, "{v}");
    b["username"] = json!("berta");
    edit(&b).await;
    assert!(!state().await);
    b["username"] = json!("anna");
    b["config"]["full_control"] = json!(true);
    edit(&b).await;
    assert!(!state().await, "an ordinary edit turned it on");

    // Off means the old rules again, at once.
    hub.admin.post(&switch, yes).await;
    assert!(on("box", "echo hi", true).await.contains("exit_code"));
    hub.admin.post(&switch, json!({"on": false})).await;
    assert!(on("box", "echo hi", false).await.contains("not_allowed"));
    let v = hub.admin.get("/audit").await.to_string();
    assert!(v.contains("native.target.full_control") && v.contains("box: off"), "{v}");
    // Windows computers have the same switch, and it has nothing to do with sudo.
    let mut w = t("pc");
    w["manager"] = json!("windows");
    w["enabled"] = json!(false);
    let w = add(&hub, w, json!({})).await;
    let pc = format!("/native/targets/{w}/full-control");
    assert_eq!(hub.admin.call(Method::POST, &pc, Some(json!({"on": true}))).await.0, 409);
    assert_eq!(hub.admin.call(Method::POST, &pc, Some(json!({"on": true, "understood": true, "elevation": "sudo"}))).await.0, 400);
    assert_eq!(hub.admin.post(&pc, json!({"on": true, "understood": true})).await["config"]["full_control"], true);
    assert_eq!(hub.admin.post(&pc, json!({"on": false})).await["config"]["full_control"], false);
}

/// The kept PowerShell sessions, through a "computer" whose `powershell` is PowerShell 7 on this machine. What needs Windows
/// itself is tested in windows.rs.
#[tokio::test(flavor = "multi_thread")]
async fn powershell_sessions() {
    let Ok(pwsh) = which::which(std::env::var("HKMCP_TEST_PWSH").unwrap_or("pwsh".into())) else {
        eprintln!("skipped: PowerShell 7 is not installed");
        return;
    };
    let bin = tempfile::tempdir().unwrap();
    for n in ["powershell", "pwsh"] {
        std::os::unix::fs::symlink(&pwsh, bin.path().join(n)).unwrap();
    }
    let mut sshd = Sshd::with(&format!("SetEnv PATH={}:/usr/bin:/bin POWERSHELL_TELEMETRY_OPTOUT=1", bin.path().display()));
    let hub = TestHub::new().await;
    manager_on(&hub, "windows").await;
    let id = add(&hub, sshd.target("windows", "pc"), json!({"enabled": false})).await;
    // Detection asks Windows' own services, so this computer is already known.
    let db = sqlx::SqlitePool::connect(&format!("sqlite:{}", hub.dir.join("hub.db").display())).await.unwrap();
    sqlx::query("UPDATE native_targets SET facts='{\"os\":\"Test\",\"pwsh\":true,\"sftp\":true}'").execute(&db).await.unwrap();
    db.close().await;
    hub.admin.post(&format!("/native/targets/{id}/enabled"), json!({"enabled": true})).await;
    let ps = async |cmd: &str| run(&hub, "windows_powershell", json!({"computer_id": id, "command": cmd})).await;
    let out = async |cmd: &str| ps(cmd).await["stdout"].as_str().unwrap().trim().to_string();

    assert_eq!(out("'héllo ' + (1 + 1) + ' مرحبا'").await, "héllo 2 مرحبا");
    let pid = out("$PID").await;
    let v = ps("Write-Output a; Write-Host b; Write-Warning c; Write-Error d; /bin/sh -c 'echo e; echo f >&2; exit 7'").await;
    assert_eq!(v["exit_code"], 7, "{v}");
    let (o, e) = (v["stdout"].as_str().unwrap(), v["stderr"].as_str().unwrap());
    assert!(["a", "b", "e"].iter().all(|x| o.contains(x)) && ["WARNING: c", "d", "f"].iter().all(|x| e.contains(x)), "{v}");
    // What the hub's own scripts refuse keeps its code.
    let (_, v) = hub
        .admin
        .call(
            Method::POST,
            "/native/run",
            Some(json!({"op": "windows_stop_process", "params": {"computer_id": id, "pid": 2_000_000_000, "name": "x"}, "confirm": true})),
        )
        .await;
    assert_eq!((v["error"]["code"].as_str(), v["error"]["message"].as_str()), (Some("not_found"), Some("No process has this id any more.")), "{v}");
    let v = ps("throw 'broken'").await;
    assert!(v["exit_code"] == 1 && v["stderr"].as_str().unwrap().contains("broken"), "{v}");
    // A syntax error is an answer, not a dead session.
    let v = ps("if (").await;
    assert_ne!(v["exit_code"], 0, "{v}");
    let v = run(&hub, "windows_powershell", json!({"computer_id": id, "command": "Get-Item / | Select-Object Name, PSIsContainer", "json": true})).await;
    assert_eq!(v["result"]["PSIsContainer"], true, "{v}");

    // Nothing of one command reaches the next, though the process stays the same.
    ps("$global:x = 1; function global:f { 'left' }; $env:LEFT = 'over'; $env:HOME = '/changed'; Set-Location /tmp; [Environment]::CurrentDirectory = '/tmp'; Set-Alias zz Get-Item -Scope Global; $ErrorActionPreference = 'Stop'").await;
    assert_eq!(out("\"$x|$env:LEFT|$($env:HOME -eq '/changed')|$((Get-Location).Path -eq '/tmp')|$([bool](Get-Command f, zz -ErrorAction SilentlyContinue))|$ErrorActionPreference\"").await, "||False|False|False|Continue");
    assert_eq!(out("$PID").await, pid, "every command started PowerShell again");
    // Another user of the hub gets another process.
    let (_, other) = hub.user("second", "admin").await;
    let (_, v) = try_run(&other, "windows_powershell", json!({"computer_id": id, "command": "$PID"})).await;
    assert_ne!(v["stdout"].as_str().unwrap().trim(), pid);

    // It cannot be asked anything, time limits hold, and the next command works.
    let t = Instant::now();
    let v = run(&hub, "windows_powershell", json!({"computer_id": id, "command": "'before'; Start-Sleep 60", "timeout_secs": 1})).await;
    assert!(v["timed_out"] == true && v["stdout"].as_str().unwrap().contains("before") && t.elapsed() < Duration::from_secs(15), "{v}");
    let v = run(&hub, "windows_powershell", json!({"computer_id": id, "command": "Read-Host 'name'", "timeout_secs": 10})).await;
    assert!(v["exit_code"] != 0 && v["timed_out"] != true, "{v}");
    assert_eq!(out("'again'").await, "again");
    // Four at once, and a flood.
    let t = Instant::now();
    let all = futures::future::join_all((0..4).map(|_| ps("Start-Sleep 2; 'x'"))).await;
    assert!(all.iter().all(|v| v["stdout"] == "x\n"), "{all:?}");
    println!("four parallel commands of 2 s took {:?}", t.elapsed());
    hub.settings(|s| s["native"]["max_output_kb"] = json!(64)).await;
    let v = ps("1..200000 | ForEach-Object { 'line of output ' + $_ }").await;
    assert!(v["truncated"] == true && v["stdout"].as_str().unwrap().len() < 80_000, "{}", v["stderr"]);

    // Jobs, presets with values, and a computer that goes away.
    let v = run(&hub, "windows_job_start", json!({"computer_id": id, "command": "1..3 | ForEach-Object { $_; Start-Sleep -Milliseconds 200 }"})).await;
    let job = v["job_id"].clone();
    eventually("the job ends", async || run(&hub, "windows_job_status", json!({"job_id": job})).await["state"] == "done").await;
    assert_eq!(run(&hub, "windows_job_output", json!({"job_id": job})).await["output"], "1\n2\n3\n");
    hub.admin.post("/native/presets", json!({"manager": "windows", "name": "say", "command": "\"[\" + {what} + \"]\""})).await;
    let v = run(&hub, "windows_run_preset", json!({"computer_id": id, "preset": "say", "arguments": {"what": "$(Get-Date); 'x' \"; exit"}})).await;
    assert_eq!(v["stdout"], "[$(Get-Date); 'x' \"; exit]\n", "{v}");
    sshd.stop();
    sshd.start();
    eventually("PowerShell works again", async || {
        try_run(&hub.admin, "windows_powershell", json!({"computer_id": id, "command": "'up'"})).await.1["stdout"] == "up\n"
    })
    .await;
    // Idle sessions end, so that a computer nobody uses runs nothing.
    let c = hub.admin.get("/native/connections?manager=windows").await;
    assert!(c["connections"][0]["powershell_sessions"].as_u64().unwrap() >= 1, "{c}");
}

/// The hub's script is a plain file, and a block by an antivirus or a policy is said and not gone around.
#[tokio::test(flavor = "multi_thread")]
async fn a_blocked_powershell_script() {
    let bin = tempfile::tempdir().unwrap();
    let (log, says) = (bin.path().join("log"), bin.path().join("says"));
    for n in ["powershell", "pwsh"] {
        let p = bin.path().join(n);
        std::fs::write(&p, format!("#!/bin/sh\necho \"{n} $*\" >> {}\ncat {} >&2\nexit 1\n", log.display(), says.display())).unwrap();
        std::process::Command::new("chmod").arg("755").arg(&p).status().unwrap();
    }
    let sshd = Sshd::with(&format!("SetEnv PATH={}:/usr/bin:/bin", bin.path().display()));
    let hub = TestHub::new().await;
    manager_on(&hub, "windows").await;
    for (text, code, starts) in [
        ("At line:1\n + FullyQualifiedErrorId : ScriptContainedMali\nciousContent", "blocked", 2),
        ("x.ps1 cannot be loaded. See about_Execution_Policies at https:/go.microsoft.com/fwlink/?LinkID=135170.", "policy", 2),
        // Only a missing program is a reason to try the other PowerShell.
        ("sh: powershell: not found", "no_powershell", 4),
    ] {
        std::fs::write(&says, text).unwrap();
        let _ = std::fs::remove_file(&log);
        let (_, v) = hub.admin.call(Method::POST, "/native/test", Some(sshd.target("windows", "pc"))).await;
        assert_eq!(v["error"]["code"], code, "{v}");
        let ran = std::fs::read_to_string(&log).unwrap();
        assert_eq!(ran.lines().count(), starts, "{ran}");
        assert!(ran.contains("-File") && !ran.contains("-Command") && !ran.contains("Bypass"), "{ran}");
        let file = ran.lines().next().unwrap().split("-File ").nth(1).unwrap();
        assert_eq!(std::fs::read_to_string(file).unwrap(), include_str!("../src/native/worker.ps1"));
        // Someone else's change does not stay.
        std::fs::write(file, "'changed'").unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_backup_moves_the_servers() {
    let (mut hub, sshd) = (TestHub::new().await, Sshd::new());
    manager_on(&hub, "ssh").await;
    let id = add(&hub, sshd.target("ssh", "box"), json!({"rule": {"profile": "operator"}})).await;
    let b = hub.admin.post("/backups", json!({"passphrase": "correct horse battery"})).await;
    let file = hub.admin.http.get(format!("{}/api/v1/backups/{}", hub.base(), b["name"].as_str().unwrap())).send().await.unwrap().bytes().await.unwrap();
    let other = TestHub::new().await;
    let up = other.admin.http.post(format!("{}/api/v1/backup-upload", other.base())).header("x-csrf-token", &other.admin.csrf).body(file).send().await.unwrap();
    let name = up.json::<Value>().await.unwrap()["name"].as_str().unwrap().to_string();
    other.admin.post(&format!("/backups/{name}/restore"), json!({"passphrase": "correct horse battery"})).await;
    // The restored hub takes over the first one's port once it is free.
    hub.proc = None;
    let base = hub.admin.base.clone();
    wait_healthy(&base).await;
    let u = User::login(&base, "admin", PASSWORD).await;
    let t = u.get(&format!("/native/targets/{id}")).await;
    assert_eq!((t["profile"].as_str(), t["fingerprint"].as_str()), (Some("operator"), Some(sshd.fingerprint().as_str())), "{t}");
    let (s, v) = try_run(&u, "ssh_execute", json!({"server_id": id, "command": "echo moved"})).await;
    assert_eq!((s.as_u16(), v["stdout"].as_str()), (200, Some("moved\n")), "{v}");
}

fn at(v: &mut [Duration], p: f64) -> f64 {
    v.sort_unstable();
    v[((v.len() - 1) as f64 * p) as usize].as_secs_f64() * 1000.0
}
/// Memory in MB and processor time in seconds of a process.
fn cost(pid: u32) -> (f64, f64) {
    let s = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    let kb = s.lines().find_map(|l| l.strip_prefix("VmRSS:")).unwrap().trim().trim_end_matches(" kB").parse::<f64>().unwrap();
    let s = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let f: Vec<&str> = s.rsplit(") ").next().unwrap().split(' ').collect();
    (kb / 1024.0, (f[11].parse::<f64>().unwrap() + f[12].parse::<f64>().unwrap()) / 100.0)
}

/// The numbers in docs/PERFORMANCE.md: `cargo test --release --features test-tools --test native -- --ignored --nocapture speed`
#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement, not a check"]
async fn speed() {
    let (hub, sshd) = (TestHub::new().await, Sshd::new());
    let pid = hub.proc.as_ref().unwrap().0.id();
    println!("memory, managers off: {:.1} MB", cost(pid).0);
    manager_on(&hub, "ssh").await;
    let id = add(&hub, sshd.target("ssh", "box"), json!({})).await;
    let many = tempfile::tempdir().unwrap();
    for i in 0..100 {
        std::fs::write(many.path().join(format!("file {i}")), "x").unwrap();
    }
    std::fs::write(many.path().join("big"), "line\n".repeat(20_000)).unwrap();

    let mut v = vec![];
    for _ in 0..15 {
        run(&hub, "ssh_disconnect", json!({"server_id": id})).await;
        let t = Instant::now();
        run(&hub, "ssh_execute", json!({"server_id": id, "command": "hostname"})).await;
        v.push(t.elapsed());
    }
    println!("connect and first command: median {:.1} ms, P95 {:.1} ms", at(&mut v, 0.5), at(&mut v, 0.95));
    let mut v = vec![];
    for _ in 0..15 {
        let t = Instant::now();
        let o = tokio::process::Command::new("ssh")
            .args(["-p", &sshd.port.to_string(), "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null", "-o", "LogLevel=ERROR", "-i"])
            .arg(sshd.dir.path().join("user"))
            .args([&format!("{}@127.0.0.1", me()), "hostname"])
            .output()
            .await
            .unwrap();
        assert!(o.status.success());
        v.push(t.elapsed());
    }
    println!("the ssh program, a new connection for one command: median {:.1} ms, P95 {:.1} ms", at(&mut v, 0.5), at(&mut v, 0.95));

    let folder = many.path().display().to_string();
    for (op, p) in [
        ("ssh_execute", json!({"command": "hostname"})),
        ("ssh_memory_usage", json!({})),
        ("ssh_system_status", json!({})),
        ("ssh_list_processes", json!({"limit": 50})),
        ("ssh_list_directory", json!({"path": folder})),
        ("ssh_read_file", json!({"path": format!("{folder}/big")})),
    ] {
        let mut p = p;
        p["server_id"] = json!(id);
        let mut v = vec![];
        for _ in 0..100 {
            let t = Instant::now();
            run(&hub, op, p.clone()).await;
            v.push(t.elapsed());
        }
        println!("{op}: median {:.1} ms, P95 {:.1} ms", at(&mut v, 0.5), at(&mut v, 0.95));
    }
    let t = Instant::now();
    futures::future::join_all((0..16).map(|_| sh(&hub, &id, "sleep 0.2"))).await;
    println!("16 commands of 200 ms at once, 4 at a time: {:.0} ms", t.elapsed().as_secs_f64() * 1000.0);

    let one = cost(pid).0;
    let mut t = sshd.target("ssh", "x");
    let all: Vec<String> = futures::future::join_all((0..20).map(|i| {
        t["name"] = json!(format!("machine {i}"));
        add(&hub, t.clone(), json!({}))
    }))
    .await;
    futures::future::join_all(all.iter().map(|id| sh(&hub, id, "true"))).await;
    println!("memory: {one:.1} MB with 1 connection, {:.1} MB with 21", cost(pid).0);
    tokio::time::sleep(Duration::from_secs(3)).await;
    let before = cost(pid).1;
    tokio::time::sleep(Duration::from_secs(20)).await;
    println!("processor while 21 connections are idle: {:.2} % of one core", (cost(pid).1 - before) / 20.0 * 100.0);
}
