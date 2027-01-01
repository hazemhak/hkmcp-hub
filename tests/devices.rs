//! The switch for AI apps on every device, the tool modes, and the Synology service against a stand-in NAS.
mod common;
#[path = "common/dsm.rs"]
mod dsm;
use common::*;
use dsm::Dsm;
use reqwest::{Method, StatusCode};
use rmcp::{RoleClient, model::ClientConfig, service::RunningService};
use serde_json::{Value, json};

async fn on(hub: &TestHub, m: &str) {
    hub.admin.post(&format!("/servers/native-{m}/enabled"), json!({"enabled": true})).await;
}
async fn add(hub: &TestHub, t: Value) -> String {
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
/// Waits for background work and returns it.
async fn done(hub: &TestHub, started: Value) -> Value {
    let id = started["job_id"].as_str().unwrap_or_else(|| panic!("{started}")).to_string();
    let mut v = Value::Null;
    eventually("the background work", async || {
        v = hub.admin.get(&format!("/native/tasks/{id}")).await;
        v["state"] != "running"
    })
    .await;
    v
}
type Client = RunningService<RoleClient, ClientConfig>;
async fn names(c: &Client) -> Vec<String> {
    let mut l: Vec<String> = c.list_all_tools().await.unwrap().into_iter().map(|t| t.name.to_string()).collect();
    l.sort();
    l
}
/// An app, and a hub with one NAS that it may manage.
async fn lab(config: Value) -> (TestHub, Dsm, String, Client) {
    let (hub, d) = (TestHub::new().await, Dsm::start().await);
    hub.settings(|s| s["native"]["approval_wait_secs"] = json!(0)).await;
    for m in ["synology", "infrastructure"] {
        on(&hub, m).await;
    }
    let id = add(&hub, d.target("nas", json!({"rule": {"profile": "administrator"}, "config": config}))).await;
    let key = hub.key(json!({"name": "assistant"})).await;
    let c = hub.mcp("", &key).await;
    (hub, d, id, c)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_is_closed_until_an_administrator_opens_it() {
    let (hub, d, _, c) = lab(json!({})).await;
    // A new device is closed when nothing is said.
    let mut t = d.target("closed-one", json!({"rule": {"profile": "administrator"}}));
    t.as_object_mut().unwrap().remove("mcp_enabled");
    let second = add(&hub, t).await;
    let v = hub.admin.get("/devices").await;
    let row = async |id: &str| hub.admin.get("/devices").await["devices"].as_array().unwrap().iter().find(|x| x["id"] == id).unwrap().clone();
    assert_eq!((v["devices"].as_array().unwrap().len(), &row(&second).await["mcp_enabled"]), (2, &json!(false)), "{v}");

    // Closed means: not in any list, and refused by id, name and address, in every form of the tools.
    let l = say(&c, "synology_devices", json!({"action": "list"})).await;
    assert!(l.contains("\"nas\"") && !l.contains("closed-one") && !l.contains(&second), "{l}");
    let l = say(&c, "infrastructure_status", json!({"action": "overview"})).await;
    assert!(l.contains("\"nas\"") && !l.contains("closed-one"), "{l}");
    let before = d.asked("SYNO.FileStation.List", "list");
    for asked in [second.as_str(), "closed-one", "CLOSED-ONE", "127.0.0.1"] {
        let r = say(&c, "synology_files", json!({"action": "list", "device_id": asked, "path": "/docker"})).await;
        assert!(r.contains("error") && !r.contains("notes.txt") && !r.contains("app"), "{asked}: {r}");
    }
    // Not through work that spans devices either, in both directions.
    for (from, to) in [("closed-one", "nas"), ("nas", "closed-one")] {
        let r = say(
            &c,
            "infrastructure_work",
            json!({"action": "transfer_file", "from": from, "from_path": "/docker/app/notes.txt", "to": to, "to_path": "/docker/app/copy.txt"}),
        )
        .await;
        assert!(r.contains("error"), "{from} {to}: {r}");
    }
    let r = say(&c, "infrastructure_status", json!({"action": "overview", "devices": ["closed-one"]})).await;
    assert!(r.contains("error"), "{r}");
    assert_eq!(d.asked("SYNO.FileStation.List", "list"), before, "nothing was sent to the device");
    assert!(d.file("/docker/app/copy.txt").is_none());
    // People go on working with it.
    assert_eq!(run(&hub, "synology_list_files", json!({"device_id": second, "path": "/docker"})).await["total"], 2);

    // No tool changes the switch, and only administrators do.
    assert!(!names(&c).await.iter().any(|n| n.contains("access") || n.contains("permission")));
    for role in ["viewer", "operator"] {
        let (_, u) = hub.user(role, role).await;
        assert_eq!(u.call(Method::POST, "/devices/access", Some(json!({"ids": [second], "enabled": true}))).await.0, 403);
        assert_eq!(u.call(Method::GET, "/devices", None).await.0, 200);
    }
    assert_eq!(hub.admin.post("/devices/access", json!({"ids": [second], "enabled": true})).await["changed"], 1);
    // At once, for a client that is already connected.
    let r = say(&c, "synology_files", json!({"action": "list", "device_id": "closed-one", "path": "/docker"})).await;
    assert!(r.contains("app"), "{r}");
    assert!(row(&second).await["last_mcp_at"].is_number());

    // Everything at once, and it stays after a restart.
    let all: Vec<Value> = hub.admin.get("/devices").await["devices"].as_array().unwrap().iter().map(|x| x["id"].clone()).collect();
    assert_eq!(hub.admin.post("/devices/access", json!({"ids": all, "enabled": false})).await["changed"], 2);
    let l = say(&c, "synology_devices", json!({"action": "list"})).await;
    assert!(!l.contains("nas\""), "{l}");
    let audit = hub.admin.get("/audit").await.to_string();
    assert!(audit.contains("device.access") && audit.contains("AI access off"), "{audit}");
    let mut hub = hub;
    drop(hub.proc.take());
    hub.proc = Some(start(&hub.dir, hub.port));
    wait_healthy(hub.base()).await;
    assert!(hub.admin.get("/devices").await["devices"].as_array().unwrap().iter().all(|x| x["mcp_enabled"] == false));
}

#[tokio::test(flavor = "multi_thread")]
async fn work_ends_when_a_device_is_closed() {
    let (hub, d, id, c) = lab(json!({})).await;
    // A request that is under way gets no answer any more.
    say(&c, "synology_system", json!({"action": "cpu", "device_id": "nas"})).await;
    d.nas.lock().unwrap().slow_ms = 1500;
    let close = async {
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        hub.admin.post("/devices/access", json!({"ids": [id], "enabled": false})).await;
    };
    let (r, ()) = tokio::join!(say(&c, "synology_files", json!({"action": "read", "device_id": "nas", "path": "/docker/app/notes.txt"})), close);
    assert!(r.contains("access_off") && !r.contains("hello"), "{r}");
    d.nas.lock().unwrap().slow_ms = 0;

    // An approval that was asked for before is worth nothing after the switch was moved.
    hub.admin.post("/devices/access", json!({"ids": [id], "enabled": true})).await;
    let ask = json!({"action": "delete", "device_id": "nas", "path": "/docker/app/notes.txt"});
    let r = say(&c, "synology_files", ask.clone()).await;
    assert!(r.contains("approval_required"), "{r}");
    let waiting = hub.admin.get("/native/approvals").await;
    let a = waiting[0]["id"].as_str().unwrap().to_string();
    hub.admin.post(&format!("/native/approvals/{a}/decide"), json!({"approve": true})).await;
    for on in [false, true] {
        hub.admin.post("/devices/access", json!({"ids": [id], "enabled": on})).await;
    }
    let r = say(&c, "synology_files", ask).await;
    assert!(r.contains("approval_required") && d.file("/docker/app/notes.txt").is_some(), "{r}");
}

#[tokio::test(flavor = "multi_thread")]
async fn tool_modes_change_while_apps_are_connected() {
    let (hub, _d, _, c) = lab(json!({})).await;
    let count = async || names(&c).await.iter().filter(|n| n.starts_with("synology_")).count();
    assert_eq!(count().await, 13, "compact is the default");
    hub.settings(|s| s["tools"]["synology"]["mode"] = json!("full")).await;
    eventually("the full list", async || count().await > 100).await;
    let full = names(&c).await;
    assert!(
        full.contains(&"synology_list_files".to_string())
            && !full.contains(&"synology_files".to_string())
            && full.contains(&"infrastructure_status".to_string()),
        "only one service changed"
    );
    // The same rules in both.
    let r = say(&c, "synology_delete_file", json!({"device_id": "nas", "path": "/docker/app/notes.txt"})).await;
    assert!(r.contains("approval_required"), "{r}");
    hub.settings(|s| {
        s["tools"]["mode"] = json!("full");
        s["tools"]["synology"] = json!({"mode": "custom", "picked": ["synology_system", "synology_list_files"]});
    })
    .await;
    eventually("the chosen tools", async || names(&c).await.iter().filter(|n| n.starts_with("synology_")).eq(["synology_list_files", "synology_system"])).await;
    assert!(names(&c).await.contains(&"infrastructure_overview".to_string()), "the others follow the setting for all");
    assert!(say(&c, "synology_system", json!({"action": "cpu", "device_id": "nas"})).await.contains("percent"));
    // A name that was not chosen does not work, also when somebody knows it.
    let r = call(&c, "synology_read_file", json!({"device_id": "nas", "path": "/docker/app/notes.txt"})).await;
    assert!(r.is_err() || text(&r.unwrap()).contains("unknown tool"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_nas_is_checked_and_read() {
    let (hub, d) = (TestHub::new().await, Dsm::start().await);
    on(&hub, "synology").await;
    // An unknown certificate is shown before anything is sent.
    let mut t = d.target("nas", json!({"mcp_enabled": false}));
    t.as_object_mut().unwrap().remove("host_key");
    let id = add(&hub, t).await;
    let (_, v) = try_run(&hub.admin, "synology_test_connection", json!({"device_id": id})).await;
    assert_eq!((v["error"]["code"].as_str(), d.asked("SYNO.API.Info", "query")), (Some("host_key_unknown"), 0), "{v}");
    assert!(v.to_string().contains(&d.fingerprint), "{v}");
    hub.admin.call(Method::PUT, &format!("/native/targets/{id}"), Some(d.target("nas", json!({"mcp_enabled": false})))).await;
    run(&hub, "synology_test_connection", json!({"device_id": id})).await;

    let v = run(&hub, "synology_discover_capabilities", json!({"device_id": id})).await;
    assert_eq!(v["apis"], 1180, "{v}");
    let v = run(&hub, "synology_system_info", json!({"device_id": id})).await;
    assert!(v.to_string().contains("DS1522+") && v["uptime_seconds"] == 86_400, "{v}");
    let v = run(&hub, "synology_system_status", json!({"device_id": id})).await;
    assert_eq!((v["cpu"]["percent"].as_i64(), v["disks"][0]["percent"].as_f64(), v["alerts"].as_array().map(Vec::len)), (Some(8), Some(90.0), Some(2)), "{v}");
    assert_eq!(run(&hub, "synology_disk_health", json!({"device_id": id})).await["healthy"], false);
    let v = run(&hub, "synology_list_packages", json!({"device_id": id})).await;
    assert!(v.to_string().contains("3.5.2-26110"), "{v}");
    let v = run(&hub, "synology_backup_destination", json!({"device_id": id, "task": "nightly"})).await;
    assert!(v.to_string().contains("remote") && !v.to_string().contains("never shown"), "{v}");
    let v = run(&hub, "synology_certificate_expiry", json!({"device_id": id, "days": 3650})).await;
    assert_eq!(v["certificates"].as_array().unwrap().len(), 1, "{v}");
    // What this NAS does not have gives a clear answer.
    assert_eq!(fails(&hub, "synology_list_users", json!({"device_id": "nothing"})).await, "not_found");

    // The session ends on the NAS, and the next request signs in again by itself, once.
    let logins = d.nas.lock().unwrap().logins;
    d.nas.lock().unwrap().sessions.clear();
    let (a, b) =
        tokio::join!(run(&hub, "synology_cpu_usage", json!({"device_id": id})), run(&hub, "synology_list_files", json!({"device_id": id, "path": "/docker"})));
    assert!(a["percent"] == 8 && b["total"] == 2, "{a} {b}");
    assert_eq!(d.nas.lock().unwrap().logins, logins + 1);

    // Functions without a public guide can be turned off.
    hub.admin.call(Method::PUT, &format!("/native/targets/{id}"), Some(d.target("nas", json!({"config": {"experimental": false}})))).await;
    assert_eq!(fails(&hub, "synology_list_containers", json!({"device_id": id})).await, "not_allowed");
    run(&hub, "synology_list_files", json!({"device_id": id, "path": "/docker"})).await;
    // Nothing secret in the log of the hub or in its history.
    let all = hub.log() + &hub.admin.get("/native/activity").await.to_string() + &hub.admin.get(&format!("/native/targets/{id}")).await.to_string();
    for s in [dsm::PASSWORD, dsm::SID, "TOKEN-that-must-not-leak"] {
        assert!(!all.contains(s), "{s} leaked");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_nas_with_two_factor_sign_in() {
    let (hub, d) = (TestHub::new().await, Dsm::start().await);
    on(&hub, "synology").await;
    d.nas.lock().unwrap().needs_code = true;
    let id = add(&hub, d.target("nas", json!({}))).await;
    assert_eq!(fails(&hub, "synology_test_connection", json!({"device_id": id})).await, "otp_required");
    let url = format!("/native/targets/{id}/code");
    assert_ne!(hub.admin.call(Method::POST, &url, Some(json!({"code": "000000"}))).await.0, 200);
    hub.admin.post(&url, json!({"code": dsm::CODE})).await;
    // From now on without a code, also for a new session.
    run(&hub, "synology_test_connection", json!({"device_id": id})).await;
    d.nas.lock().unwrap().sessions.clear();
    run(&hub, "synology_cpu_usage", json!({"device_id": id})).await;
    assert!(!hub.log().contains("trusted-device-id"));
    // A wrong password is said as such, and not tried again and again.
    let mut t = d.target("wrong", json!({}));
    t["secret"]["password"] = json!("nope");
    let w = add(&hub, t).await;
    for _ in 0..2 {
        assert_eq!(fails(&hub, "synology_test_connection", json!({"device_id": w})).await, "auth_failed");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn files_on_a_nas_stay_inside() {
    let (hub, d, id, c) = lab(json!({"allowed_paths": ["/docker"]})).await;
    let files = async |mut a: Value| {
        a["device_id"] = json!("nas");
        say(&c, "synology_files", a).await
    };
    // Only what leads to an allowed folder is shown.
    let r = files(json!({"action": "list", "path": "/"})).await;
    assert!(r.contains("docker") && !r.contains("private"), "{r}");
    assert!(files(json!({"action": "read", "path": "/docker/app/notes.txt"})).await.contains("hello from the nas"));
    // Not with dots, not directly, and not through a link that leads out.
    for p in ["/private/diary.txt", "/docker/../private/diary.txt", "/docker/out/diary.txt", "/docker2/x"] {
        let r = files(json!({"action": "read", "path": p})).await;
        assert!(r.contains("error") && !r.contains("nobody"), "{p}: {r}");
    }
    let r = files(json!({"action": "write", "path": "/docker/out/new.txt", "content": "x"})).await;
    assert!(r.contains("outside") && d.file("/docker/out/new.txt").is_none(), "{r}");
    // Writing: new at once, existing only with the word for it and an approval.
    assert!(files(json!({"action": "write", "path": "/docker/app/a \u{fc} \"b.txt", "content": "x"})).await.contains("error"));
    let r = files(json!({"action": "write", "path": "/docker/app/a \u{fc}.txt", "content": "one"})).await;
    assert!(r.contains("size"), "{r}");
    assert_eq!(d.file("/docker/app/a \u{fc}.txt").unwrap(), "one");
    assert!(files(json!({"action": "write", "path": "/docker/app/a \u{fc}.txt", "content": "two"})).await.contains("exists"));
    assert!(files(json!({"action": "write", "path": "/docker/app/a \u{fc}.txt", "content": "two", "overwrite": true})).await.contains("approval_required"));
    // The dashboard does the rest.
    let at = |p: &str| json!({"device_id": id, "path": p});
    let with = |mut v: Value, more: Value| {
        v.as_object_mut().unwrap().extend(more.as_object().cloned().unwrap());
        v
    };
    run(&hub, "synology_create_folder", at("/docker/app/sub")).await;
    run(&hub, "synology_copy_file", with(at("/docker/app/notes.txt"), json!({"to": "/docker/app/sub"}))).await;
    run(&hub, "synology_rename_file", with(at("/docker/app/sub/notes.txt"), json!({"name": "n2.txt"}))).await;
    run(&hub, "synology_move_file", with(at("/docker/app/sub/n2.txt"), json!({"to": "/backup"}))).await;
    assert_eq!(d.file("/backup/n2.txt").unwrap(), "hello from the nas");
    run(&hub, "synology_write_file", with(at("/docker/app/sub/x"), json!({"content": ""}))).await;
    assert_eq!(fails(&hub, "synology_delete_file", at("/docker/app/sub")).await, "not_empty");
    run(&hub, "synology_delete_file", with(at("/docker/app/sub"), json!({"recursive": true}))).await;
    assert!(d.file("/docker/app/sub/x").is_none());
    assert_eq!(fails(&hub, "synology_delete_file", with(at("/docker"), json!({"recursive": true}))).await, "refused_critical");
    let v = run(&hub, "synology_create_share_link", at("/docker/app/notes.txt")).await;
    assert!(v["expires"].is_string(), "links end by themselves: {v}");
    assert!(run(&hub, "synology_search_files", with(at("/docker"), json!({"name": "notes"}))).await["files"][0]["path"] == "/docker/app/notes.txt");
}

#[tokio::test(flavor = "multi_thread")]
async fn containers_reverse_proxy_and_pictures() {
    let (hub, d, id, c) = lab(json!({"allowed_paths": ["/docker"]})).await;
    let v = run(&hub, "synology_container_info", json!({"device_id": id, "container": "web"})).await;
    assert!(v.to_string().contains("DB_PASSWORD") && !v.to_string().contains("never shown"), "{v}");
    run(&hub, "synology_stop_container", json!({"device_id": id, "container": "web"})).await;
    assert_eq!(run(&hub, "synology_list_containers", json!({"device_id": id, "state": "stopped"})).await["total"], 1);
    run(&hub, "synology_start_container", json!({"device_id": id, "container": "web"})).await;
    let v = done(&hub, run(&hub, "synology_pull_image", json!({"device_id": id, "image": "nginx:1.29"})).await).await;
    assert_eq!((v["state"].as_str(), v["report"]["changed"].as_bool()), (Some("done"), Some(true)), "{v}");

    // A compose file is checked before the NAS gets it.
    let compose =
        |extra: &str| json!({"device_id": id, "name": "shop", "path": "/docker/shop", "compose": format!("services:\n  web:\n    image: nginx:1.29\n{extra}")});
    for bad in ["    privileged: true\n", "    volumes: [\"/var/run/docker.sock:/var/run/docker.sock\"]\n", "    network_mode: host\n"] {
        assert_eq!(fails(&hub, "synology_deploy_compose", compose(bad)).await, "refused_compose", "{bad}");
    }
    assert_eq!(d.asked("SYNO.Docker.Project", "create"), 0);
    let v =
        done(&hub, run(&hub, "synology_deploy_compose", compose("    environment: {DB_PASSWORD: hunter2hunter2}\n    volumes: [\"./data:/data\"]\n")).await)
            .await;
    assert_eq!(v["state"], "done", "{v}");
    let v = run(&hub, "synology_project_status", json!({"device_id": id, "project": "shop", "with_file": true})).await;
    assert!(v["containers"][0]["running"] == true && v["compose"].as_str().unwrap().contains("nginx") && !v.to_string().contains("hunter2"), "{v}");
    // What was read with a secret taken out must not be saved over the real one.
    let hidden = json!({"device_id": id, "project": "shop", "compose": "services: {web: {image: 'nginx:1.30', environment: {DB_PASSWORD: '[redacted]'}}}"});
    assert_eq!(fails(&hub, "synology_update_compose", hidden).await, "invalid_request");
    let v = done(
        &hub,
        run(
            &hub,
            "synology_update_compose",
            json!({"device_id": id, "project": "shop", "compose": "services: {web: {image: 'nginx:1.30'}, db: {image: 'redis:7'}}"}),
        )
        .await,
    )
    .await;
    assert_eq!((v["state"].as_str(), v["report"]["containers"].as_array().map(Vec::len)), (Some("done"), Some(2)), "{v}");
    run(&hub, "synology_stop_project", json!({"device_id": id, "project": "shop"})).await;
    // A file that was changed behind the hub's back is checked before the project starts.
    let good = {
        let mut n = d.nas.lock().unwrap();
        let p = n.projects.values_mut().find(|p| p["name"] == "shop").unwrap();
        std::mem::replace(&mut p["content"], json!("services: {web: {image: x, privileged: true}}"))
    };
    for action in ["start_project", "restart_project"] {
        let ask = json!({"action": action, "device_id": "nas", "project": "shop"});
        let r: Value = serde_json::from_str(&say(&c, "synology_docker", ask.clone()).await).unwrap();
        let a = r["error"]["approval_id"].as_str().unwrap();
        hub.admin.post(&format!("/native/approvals/{a}/decide"), json!({"approve": true})).await;
        let r = say(&c, "synology_docker", ask).await;
        assert!(r.contains("refused_compose"), "{r}");
    }
    assert_eq!(d.asked("SYNO.Docker.Project", "start"), 0);
    d.nas.lock().unwrap().projects.values_mut().find(|p| p["name"] == "shop").unwrap()["content"] = good;
    run(&hub, "synology_start_project", json!({"device_id": id, "project": "shop"})).await;
    let v = done(&hub, run(&hub, "synology_update_package", json!({"device_id": id, "package": "SynologyDrive"})).await).await;
    assert_eq!(v["report"]["version"], "3.5.2-26110", "{v}");

    // Rules keep what the hub does not know.
    run(
        &hub,
        "synology_create_reverse_proxy",
        json!({"device_id": id, "description": "app", "source_host": "app.example.com", "target_host": "localhost", "target_port": 3000, "websocket": true}),
    )
    .await;
    assert_eq!(
        fails(&hub, "synology_create_reverse_proxy", json!({"device_id": id, "source_host": "APP.example.com", "target_host": "localhost", "target_port": 1}))
            .await,
        "exists"
    );
    run(&hub, "synology_update_reverse_proxy", json!({"device_id": id, "rule": "old", "target_port": 9000})).await;
    let old = d.nas.lock().unwrap().proxies[0].clone();
    assert_eq!((old["frontend"]["acl"].as_str(), old["backend"]["port"].as_i64()), (Some("keep me"), Some(9000)));
    run(&hub, "synology_delete_reverse_proxy", json!({"device_id": id, "rule": "app"})).await;
    assert_eq!(d.nas.lock().unwrap().proxies.len(), 1);

    // Pictures of cameras only after somebody allowed them, and then as a picture.
    let ask = json!({"action": "snapshot", "device_id": "nas", "camera": "Door"});
    let r = say(&c, "synology_surveillance", ask.clone()).await;
    assert!(r.contains("not_allowed") && d.asked("SYNO.SurveillanceStation.Camera", "GetSnapshot") == 0, "{r}");
    hub.admin
        .call(Method::PUT, &format!("/native/targets/{id}"), Some(d.target("nas", json!({"rule": {"profile": "administrator"}, "config": {"media": true}}))))
        .await;
    let r = call(&c, "synology_surveillance", ask).await.unwrap();
    assert!(r.content.iter().any(|x| x.as_image().is_some_and(|i| i.mime_type == "image/jpeg")), "{r:?}");
    assert!(!text(&r).contains("_image"));
}

#[tokio::test(flavor = "multi_thread")]
async fn work_between_devices() {
    let (hub, d, _, c) = lab(json!({})).await;
    let e = Dsm::start().await;
    add(&hub, e.target("other", json!({"rule": {"profile": "administrator"}}))).await;
    let v = run(&hub, "infrastructure_health_check", json!({})).await;
    assert_eq!((v["checked"].as_i64(), v["critical"].as_i64()), (Some(2), Some(2)), "{v}");
    assert!(v.to_string().contains("The backup nightly failed"), "{v}");
    let v = run(&hub, "infrastructure_backup_status", json!({})).await;
    assert_eq!(v["nas"][0]["failed"], 1, "{v}");
    // 40 MB in pieces: the same bytes arrive, and the hub does not keep them in memory.
    let big: Vec<u8> = (0..40_000_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
    d.nas.lock().unwrap().files.insert("/docker/big.bin".into(), Some(big.clone().into()));
    d.nas.lock().unwrap().files.insert("/docker/empty".into(), Some(Default::default()));
    for (from, to) in [("/docker/big.bin", "/backup/big.bin"), ("/docker/empty", "/backup/")] {
        let v = done(&hub, run(&hub, "infrastructure_transfer_file", json!({"from": "nas", "from_path": from, "to": "other", "to_path": to})).await).await;
        assert_eq!((v["state"].as_str(), v["report"]["verified"].as_bool()), (Some("done"), Some(true)), "{v}");
    }
    assert!(e.file("/backup/big.bin").unwrap() == big && e.file("/backup/empty").unwrap().is_empty());
    let v = try_run(
        &hub.admin,
        "infrastructure_transfer_file",
        json!({"from": "nas", "from_path": "/docker/big.bin", "to": "other", "to_path": "/backup/big.bin"}),
    )
    .await
    .1;
    let v = if v["job_id"].is_string() { done(&hub, v).await } else { v };
    assert!(v.to_string().contains("exists"), "{v}");
    // Work of an app ends with the access to one of its devices.
    d.nas.lock().unwrap().slow_ms = 700;
    let r = say(
        &c,
        "infrastructure_work",
        json!({"action": "transfer_file", "from": "nas", "from_path": "/docker/big.bin", "to": "other", "to_path": "/backup/second.bin"}),
    )
    .await;
    let job: Value = serde_json::from_str(&r).unwrap_or_else(|_| panic!("{r}"));
    let other = hub.admin.get("/devices").await["devices"].as_array().unwrap().iter().find(|x| x["name"] == "other").unwrap()["id"].clone();
    hub.admin.post("/devices/access", json!({"ids": [other], "enabled": false})).await;
    let v = done(&hub, job).await;
    assert!(v["state"] != "done" && e.file("/backup/second.bin").is_none(), "{v}");
    assert!(!say(&c, "infrastructure_status", json!({"action": "jobs"})).await.contains("other"));
}
