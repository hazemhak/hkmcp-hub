//! The ESXi service against vcsim, VMware's own simulator of the vSphere API (github.com/vmware/govmomi, program
//! `vcsim`). Set HKMCP_TEST_VCSIM to its path; without it these tests have nothing to do.
mod common;
#[path = "common/dsm.rs"]
mod dsm;
#[path = "common/esx.rs"]
mod front;
use common::*;
use futures::{SinkExt, StreamExt};
use reqwest::Method;
use serde_json::{Value, json};
use std::process::{Command, Stdio};
use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};

struct Esx {
    _proc: Proc,
    port: u16,
}
fn vcsim() -> Option<Esx> {
    let Ok(path) = std::env::var("HKMCP_TEST_VCSIM") else {
        eprintln!("HKMCP_TEST_VCSIM is not set, so there is no simulated host");
        return None;
    };
    let port = free_port();
    let p = Proc(
        Command::new(path)
            .args(["-esx", "-username", "root", "-password", "host secret pass", "-l", &format!("127.0.0.1:{port}")])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    for _ in 0..200 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return Some(Esx { _proc: p, port });
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    panic!("vcsim did not start");
}
/// Stands in front of the simulator and adds what it does not have.
async fn with_extras(mut esx: Esx, disks: usize, screen: front::Screen) -> Esx {
    let port = free_port();
    front::start(port, esx.port, disks, screen).await;
    esx.port = port;
    esx
}

struct Lab {
    hub: TestHub,
    _esx: Esx,
    id: String,
}
impl Lab {
    async fn new() -> Option<Self> {
        Some(Self::on(vcsim()?).await)
    }
    async fn on(esx: Esx) -> Self {
        let hub = TestHub::new().await;
        hub.settings(|s| s["native"]["approval_wait_secs"] = json!(0)).await;
        hub.admin.post("/servers/native-esxi/enabled", json!({"enabled": true})).await;
        let t = json!({"manager": "esxi", "name": "esx", "host": "127.0.0.1", "port": esx.port, "username": "root", "auth": "password", "secret": {"password": "host secret pass"}, "mcp_enabled": true, "rule": {"profile": "administrator"}});
        let id = hub.admin.post("/native/targets", t.clone()).await["id"].as_str().unwrap().to_string();
        let lab = Self { hub, _esx: esx, id };
        let (_, v) = lab.ask("esxi_test_connection", json!({})).await;
        assert_eq!(v["error"]["code"], "host_key_unknown", "{v}");
        let mut t = t;
        t["host_key"] = v["error"]["fingerprint"].as_str().or(v["error"]["key"].as_str()).unwrap_or_else(|| panic!("{v}")).into();
        let (s, v) = lab.hub.admin.call(Method::PUT, &format!("/native/targets/{}", lab.id), Some(t)).await;
        assert_eq!(s, 200, "{v}");
        lab
    }
    async fn ask(&self, op: &str, mut params: Value) -> (reqwest::StatusCode, Value) {
        params["device_id"] = json!(self.id);
        self.hub.admin.call(Method::POST, "/native/run", Some(json!({"op": op, "params": params, "confirm": true}))).await
    }
    async fn fails(&self, op: &str, params: Value) -> String {
        let (s, v) = self.ask(op, params).await;
        assert_ne!(s, 200, "{op} should fail: {v}");
        v["error"]["code"].as_str().unwrap_or_default().into()
    }
    /// Waits until background work is in this state, or ended.
    async fn until(&self, started: &Value, want: &str) -> Value {
        let id = started["job_id"].as_str().unwrap_or_else(|| panic!("{started}")).to_string();
        let t = std::time::Instant::now();
        loop {
            let v = self.hub.admin.get(&format!("/native/tasks/{id}")).await;
            if v["state"] != "running" || v["step"].as_str().is_some_and(|s| s == want) {
                return v;
            }
            assert!(t.elapsed().as_secs() < 120, "{v}");
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }
    async fn run(&self, op: &str, params: Value) -> Value {
        let (s, v) = self.ask(op, params).await;
        assert_eq!(s, 200, "{op}: {v}");
        v
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_is_read_and_managed() {
    let Some(l) = Lab::new().await else { return };
    let v = l.run("esxi_host_info", json!({})).await;
    assert!(v["os"].as_str().unwrap().contains("ESXi") && v["rights"]["VirtualMachine.Interact.PowerOn"] == true, "{v}");
    assert_eq!(l.run("esxi_host_status", json!({})).await["healthy"], true);
    let v = l.run("esxi_resource_usage", json!({})).await;
    assert!(v["memory"]["percent"].as_f64().unwrap() > 1.0 && v["disks"][0]["mount"] == "LocalDS_0" && v["machines"]["total"] == 2, "{v}");
    assert_eq!(l.run("esxi_hardware_info", json!({})).await["network_cards"].as_array().unwrap().len(), 2);
    assert_eq!(l.run("esxi_list_vms", json!({"state": "on"})).await["total"], 2);
    assert!(l.run("esxi_vm_stats", json!({"vm": "ha-host_VM0"})).await["cpu_percent"]["now"].is_number());
    assert!(l.run("esxi_list_networks", json!({})).await.to_string().contains("VM Network"));

    l.run("esxi_create_vm", json!({"name": "made", "guest": "ubuntu64Guest", "cpus": 2, "memory_mb": 1024, "disk_gb": 2})).await;
    assert_eq!(l.fails("esxi_create_vm", json!({"name": "made", "guest": "ubuntu64Guest"})).await, "exists");
    l.run("esxi_set_cpu", json!({"vm": "made", "cpus": 4})).await;
    l.run("esxi_set_ram", json!({"vm": "made", "memory_mb": 2048})).await;
    let v = l.run("esxi_add_disk", json!({"vm": "made", "disk_gb": 1})).await;
    let disk = v["disks"][1]["label"].clone();
    l.run("esxi_resize_disk", json!({"vm": "made", "disk": disk, "disk_gb": 3})).await;
    assert_ne!(l.fails("esxi_resize_disk", json!({"vm": "made", "disk": disk, "disk_gb": 1})).await, "");
    let v = l.run("esxi_vm_info", json!({"vm": "made"})).await;
    assert_eq!((v["cpus"].as_i64(), v["memory_mb"].as_i64(), v["disks"][1]["size_gb"].as_f64()), (Some(4), Some(2048), Some(3.0)), "{v}");

    for (op, more, state) in
        [("start", json!({}), "on"), ("restart", json!({"force": true}), "on"), ("suspend", json!({}), "suspended"), ("resume", json!({}), "on")]
    {
        let mut a = more;
        a["vm"] = json!("made");
        assert_eq!(l.run(&format!("esxi_{op}_vm"), a).await["state"], state);
    }
    assert_ne!(l.fails("esxi_delete_vm", json!({"vm": "made"})).await, "", "a running machine is not deleted");
    l.run("esxi_create_snapshot", json!({"vm": "made", "name": "before"})).await;
    assert_eq!(l.run("esxi_list_snapshots", json!({})).await["machines"].as_array().unwrap().len(), 1);
    l.run("esxi_restore_snapshot", json!({"vm": "made", "snapshot": "before"})).await;
    l.run("esxi_delete_snapshot", json!({"vm": "made", "snapshot": "before"})).await;
    l.run("esxi_stop_vm", json!({"vm": "made", "force": true})).await;

    // Files and images on the datastore.
    l.run("esxi_upload_file", json!({"path": "[LocalDS_0] x/a.iso", "content_base64": "aGVsbG8="})).await;
    assert_eq!(l.fails("esxi_upload_file", json!({"path": "[LocalDS_0] x/a.iso", "content_base64": "aGVsbG8="})).await, "exists");
    assert_eq!(l.run("esxi_download_file", json!({"path": "[LocalDS_0] x/a.iso"})).await["content_base64"], "aGVsbG8=");
    assert_ne!(l.fails("esxi_download_file", json!({"path": "[LocalDS_0] ../../etc/passwd"})).await, "");
    assert_eq!(l.run("esxi_datastore_files", json!({"path": "[LocalDS_0] x"})).await["total"], 1);
    assert_eq!(l.run("esxi_list_isos", json!({})).await["total"], 1);
    l.run("esxi_mount_iso", json!({"vm": "made", "path": "[LocalDS_0] x/a.iso"})).await;
    assert_eq!(l.run("esxi_vm_info", json!({"vm": "made"})).await["cd_drives"][0]["image"], "[LocalDS_0] x/a.iso");
    l.run("esxi_unmount_iso", json!({"vm": "made"})).await;

    let v = l.until(&l.run("esxi_clone_vm", json!({"vm": "made", "new_name": "copy"})).await, "the end").await;
    assert_eq!(v["state"], "done", "{v}");
    assert_eq!(l.run("esxi_vm_info", json!({"vm": "copy"})).await["disks"].as_array().unwrap().len(), 2);
    let v = l.run("esxi_unregister_vm", json!({"vm": "copy"})).await;
    l.run("esxi_register_vm", json!({"path": v["files_stay_at"]})).await;
    for vm in ["copy", "made"] {
        l.run("esxi_delete_vm", json!({"vm": vm})).await;
    }
    assert_eq!(l.run("esxi_list_vms", json!({})).await["total"], 2);
    assert_eq!(l.fails("esxi_host_maintenance", json!({"enter": true})).await, "wrong_state");
    assert_eq!(l.fails("esxi_vm_info", json!({"vm": "made"})).await, "not_found");
    assert!(!l.hub.log().contains("host secret pass"));
}

/// Installs from a real Ubuntu image: set HKMCP_TEST_UBUNTU_ISO to ubuntu-24.04.x-live-server-amd64.iso. The simulator
/// has no processor, so the test turns the machine off where the installer would.
#[tokio::test(flavor = "multi_thread")]
async fn a_deployment_goes_on_after_a_restart() {
    let (Some(mut l), Ok(iso)) = (Lab::new().await, std::env::var("HKMCP_TEST_UBUNTU_ISO")) else { return };
    let f = tokio::fs::File::open(&iso).await.unwrap();
    let size = f.metadata().await.unwrap().len();
    let u = &l.hub.admin;
    let r = u
        .http
        .post(format!("{}/api/v1/native/images?name=ubuntu-24.04.iso", u.base))
        .header("x-csrf-token", &u.csrf)
        .header("content-length", size)
        .body(reqwest::Body::wrap_stream(tokio_util::io::ReaderStream::with_capacity(f, 1 << 20)))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200, "{}", r.text().await.unwrap());
    let lib = l.hub.admin.get("/native/images").await;
    let id = lib["images"][0]["id"].clone();
    let started = l.run("esxi_provision_vm", json!({"image": id, "name": "web-01", "cpus": 2, "memory_mb": 2048, "disk_gb": 20, "packages": ["docker"], "username": "anna", "ip": "192.0.2.10/24", "gateway": "192.0.2.1", "dns": ["192.0.2.1"]})).await;
    let v = l.until(&started, "Installing the system").await;
    assert_eq!(v["state"], "running", "{v}");
    l.run("esxi_vm_info", json!({"vm": "web-01"})).await;
    drop(l.hub.proc.take());
    l.hub.proc = Some(start(&l.hub.dir, l.hub.port));
    wait_healthy(l.hub.base()).await;
    let v = l.until(&started, "Installing the system").await;
    assert_eq!(v["state"], "running", "{v}");
    l.run("esxi_stop_vm", json!({"vm": "web-01", "force": true})).await;
    let v = l.until(&started, "the end").await;
    assert_eq!(v["state"], "done", "{v}");
    assert!(!v.to_string().contains("$6$") && v["report"]["password_stored_as"].is_string());
    // The disc with the hash of the password is gone, the image without secrets stays for the next machine.
    let v = l.run("esxi_datastore_files", json!({"path": "[LocalDS_0] hkmcp-hub"})).await;
    assert_eq!(v["entries"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap()).collect::<Vec<_>>(), ["images"], "{v}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_machine_is_backed_up_to_a_nas() {
    let Some(esx) = vcsim() else { return };
    let l = Lab::on(with_extras(esx, 2, Default::default()).await).await;
    let d = dsm::Dsm::start().await;
    l.hub.admin.post("/servers/native-synology/enabled", json!({"enabled": true})).await;
    l.hub.admin.post("/native/targets", d.target("nas", json!({}))).await;
    l.run("esxi_create_vm", json!({"name": "made", "guest": "ubuntu64Guest", "disk_gb": 1})).await;
    l.run("esxi_add_disk", json!({"vm": "made", "disk_gb": 2})).await;
    // A running machine without VMware Tools cannot be brought to rest.
    assert_eq!(l.fails("esxi_backup_vm", json!({"vm": "ha-host_VM0", "nas": "nas", "folder": "/backup"})).await, "no_tools");
    let v = l.until(&l.run("esxi_backup_vm", json!({"vm": "made", "nas": "nas", "folder": "/backup"})).await, "the end").await;
    assert_eq!(v["state"], "done", "{v}");
    let folder = v["report"]["folder"].as_str().unwrap().to_string();
    let whole = [d.file(&format!("{folder}/disk0.vmdk.0000")).unwrap(), d.file(&format!("{folder}/disk0.vmdk.0001")).unwrap()].concat();
    assert!(whole == front::exported(0) && d.file(&format!("{folder}/disk1.vmdk.0000")).unwrap() == front::exported(1));
    let v = l.run("esxi_list_backups", json!({"nas": "nas", "folder": "/backup"})).await;
    assert_eq!((v["backups"][0]["machine"].as_str(), v["backups"][0]["disks"].as_i64()), (Some("made"), Some(2)), "{v}");

    let back = json!({"nas": "nas", "folder": folder, "new_name": "back"});
    let v = l.until(&l.run("esxi_restore_vm", back.clone()).await, "the end").await;
    assert_eq!(v["state"], "done", "{v}");
    let v = l.run("esxi_vm_info", json!({"vm": "back"})).await;
    assert_eq!((v["state"].as_str(), v["disks"][1]["size_gb"].as_f64()), (Some("off"), Some(2.0)), "{v}");
    // A damaged piece is noticed, and the half machine goes away.
    d.nas.lock().unwrap().files.insert(format!("{folder}/disk1.vmdk.0000"), Some(vec![9; 1000].into()));
    let mut again = back;
    again["new_name"] = json!("again");
    let v = l.until(&l.run("esxi_restore_vm", again).await, "the end").await;
    assert_eq!(v["state"], "failed", "{v}");
    assert_eq!(l.fails("esxi_vm_info", json!({"vm": "again"})).await, "not_found");
}

type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;
/// A session with its cookie, which a WebSocket needs.
async fn session(hub: &TestHub, name: &str) -> (User, String) {
    let (http, base) = (client(), hub.base().to_string());
    let r = http.post(format!("{base}/api/v1/auth/login")).json(&json!({"username": name, "password": PASSWORD})).send().await.unwrap();
    let cookie = r.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();
    let csrf = r.json::<Value>().await.unwrap()["csrf"].as_str().unwrap().to_string();
    (User { http, base, csrf }, cookie)
}
async fn watch((u, cookie): &(User, String), id: &str, csrf: &str) -> Socket {
    let mut r = format!("{}/api/v1/native/screens/{id}/socket", u.base.replace("http", "ws")).into_client_request().unwrap();
    r.headers_mut().insert("cookie", cookie.parse().unwrap());
    let mut s = tokio_tungstenite::connect_async(r).await.unwrap().0;
    s.send(Message::text(json!({"csrf": csrf}).to_string())).await.unwrap();
    s
}
/// The next message with something in it, or nothing once the connection has ended.
async fn hear(s: &mut Socket) -> Option<Message> {
    let next = async {
        loop {
            match s.next().await {
                Some(Ok(Message::Ping(_))) => {}
                Some(Ok(m @ (Message::Text(_) | Message::Binary(_)))) => return Some(m),
                _ => return None,
            }
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(10), next).await.expect("the screen says nothing")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_screen_is_opened_only_when_allowed() {
    let Some(esx) = vcsim() else { return };
    let screen = front::Screen::default();
    let l = Lab::on(with_extras(esx, 0, screen.clone()).await).await;
    let me = session(&l.hub, "admin").await;
    let admin = &me.0;
    let path = format!("/native/targets/{}/machines/ha-host_VM0/screen", l.id);
    let open = async |u: &User| u.call(Method::POST, &path, Some(json!(null))).await;
    let code = |v: &Value| v["error"]["code"].as_str().unwrap_or_default().to_string();

    // Off until an administrator allows it, and not through the ordinary form.
    let (_, v) = open(admin).await;
    assert_eq!(code(&v), "screens_off", "{v}");
    let t = admin.get(&format!("/native/targets/{}", l.id)).await;
    assert_eq!(t["config"]["screens"], false);
    let sneaky = json!({"manager": "esxi", "name": "two", "host": "127.0.0.1", "port": 9, "username": "root", "auth": "password", "secret": {"password": "x"}, "config": {"screens": true}});
    assert_eq!(admin.post("/native/targets", sneaky).await["config"]["screens"], false);
    admin.post(&format!("/native/targets/{}/screens", l.id), json!({"on": true})).await;
    let (_, operator) = l.hub.user("olga", "operator").await;
    assert_eq!(open(&operator).await.0, 403);
    assert_eq!(operator.call(Method::POST, &format!("/native/targets/{}/screens", l.id), Some(json!({"on": true}))).await.0, 403);

    // A machine that is off has none, and one that is not there neither.
    l.run("esxi_create_vm", json!({"name": "made", "guest": "ubuntu64Guest", "disk_gb": 1})).await;
    for (vm, want) in [("made", "wrong_state"), ("nothing", "not_found")] {
        let (_, v) = admin.call(Method::POST, &format!("/native/targets/{}/machines/{vm}/screen", l.id), Some(json!(null))).await;
        assert_eq!(code(&v), want, "{v}");
    }

    let (s, v) = open(admin).await;
    assert_eq!((s.as_u16(), v["name"].as_str()), (200, Some("ha-host_VM0")), "{v}");
    assert!(!v.to_string().contains(front::TICKET));
    let id = v["id"].as_str().unwrap().to_string();
    // Another page does not know the token, and another person's session does not get it.
    assert!(hear(&mut watch(&me, &id, "wrong").await).await.is_none());
    l.hub.user("anna", "admin").await;
    let other = session(&l.hub, "anna").await;
    assert!(hear(&mut watch(&other, &id, &other.0.csrf).await).await.is_none());
    let mut w = watch(&me, &id, &me.0.csrf).await;
    assert_eq!(hear(&mut w).await, Some(Message::text(r#"{"ready":true}"#)));
    assert_eq!(hear(&mut w).await, Some(Message::binary(b"RFB 003.008\n".to_vec())));
    for (send, want) in [(&b"RFB 003.008\n"[..], &[1u8, 1][..]), (&[1], &[0; 4])] {
        w.send(Message::binary(send.to_vec())).await.unwrap();
        assert_eq!(hear(&mut w).await, Some(Message::binary(want.to_vec())));
    }
    w.send(Message::binary(vec![1])).await.unwrap();
    assert!(matches!(hear(&mut w).await, Some(Message::Binary(b)) if b[..4] == [1, 64, 0, 200]));
    w.send(Message::binary(vec![4, 1, 0, 0, 0, 0, 0, 0x61])).await.unwrap();
    eventually("the key", async || screen.said.lock().unwrap().contains(&"key 1 61".to_string())).await;
    // Once is enough: the number does not open it again.
    assert!(hear(&mut watch(&me, &id, &me.0.csrf).await).await.is_none());

    // Turning it off ends what is open.
    admin.post(&format!("/native/targets/{}/screens", l.id), json!({"on": false})).await;
    assert!(hear(&mut w).await.is_none());
    eventually("the end at the host", async || screen.said.lock().unwrap().contains(&"closed".to_string())).await;

    // One that nobody fetches is closed again.
    admin.post(&format!("/native/targets/{}/screens", l.id), json!({"on": true})).await;
    screen.said.lock().unwrap().clear();
    open(admin).await;
    eventually("the end of the forgotten one", async || screen.said.lock().unwrap().contains(&"closed".to_string())).await;

    // Who opened what is written down, and the ticket is not.
    let log = admin.get(&format!("/native/activity?manager=esxi&target={}", l.id)).await.to_string();
    assert!(log.contains(r#""op":"screen""#) && log.contains("ha-host_VM0") && !log.contains(front::TICKET), "{log}");
    let audit = admin.get("/audit").await.to_string();
    assert!(audit.contains("native.screen.open") && audit.contains("native.target.screens") && !audit.contains(front::TICKET), "{audit}");
}
