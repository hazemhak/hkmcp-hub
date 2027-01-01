//! The ESXi service against vcsim, VMware's own simulator of the vSphere API (github.com/vmware/govmomi, program
//! `vcsim`). Set HKMCP_TEST_VCSIM to its path; without it these tests have nothing to do.
mod common;
#[path = "common/dsm.rs"]
mod dsm;
use common::*;
use reqwest::Method;
use serde_json::{Value, json};
use std::process::{Command, Stdio};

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
/// vcsim has no export of machines. This stands in front of it, answers that one request as the guide describes it, and
/// passes everything else on.
async fn with_export(mut esx: Esx, disks: usize) -> Esx {
    use axum::{body::Body, extract::Request, response::IntoResponse};
    let (port, behind) = (free_port(), esx.port);
    hkmcp_hub::net::tls::install_crypto();
    let k = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
    let tls = axum_server::tls_rustls::RustlsConfig::from_der(vec![k.cert.der().to_vec()], k.signing_key.serialize_der()).await.unwrap();
    let http = reqwest::Client::builder().no_proxy().tls_danger_accept_invalid_certs(true).build().unwrap();
    let app = axum::Router::new().fallback(move |r: Request| {
        let http = http.clone();
        async move {
            let soap = |body: String| ([("content-type", "text/xml")], format!(r#"<?xml version="1.0"?><soapenv:Envelope xmlns:soapenv="http://schemas.xmlsoap.org/soap/envelope/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:xsd="http://www.w3.org/2001/XMLSchema"><soapenv:Body>{body}</soapenv:Body></soapenv:Envelope>"#)).into_response();
            let (head, body) = r.into_parts();
            if let Some(n) = head.uri.path().strip_prefix("/fake/disk") {
                return exported(n.parse().unwrap()).into_response();
            }
            let body = axum::body::to_bytes(body, usize::MAX).await.unwrap_or_default();
            if head.uri.path() == "/sdk" {
                let t = String::from_utf8_lossy(&body);
                if t.contains("<ExportVm") {
                    return soap(r#"<ExportVmResponse xmlns="urn:vim25"><returnval type="HttpNfcLease">fake</returnval></ExportVmResponse>"#.into());
                }
                if t.contains(">fake<") && t.contains("<RetrieveProperties") {
                    let urls: String = (0..disks).map(|i| format!("<deviceUrl><key>/vm/disk{i}</key><importKey></importKey><url>https://*/fake/disk{i}</url><disk>true</disk><targetId>disk-{i}.vmdk</targetId></deviceUrl>")).collect();
                    return soap(format!(r#"<RetrievePropertiesExResponse xmlns="urn:vim25"><returnval><objects><obj type="HttpNfcLease">fake</obj><propSet><name>state</name><val xsi:type="HttpNfcLeaseState">ready</val></propSet><propSet><name>info</name><val xsi:type="HttpNfcLeaseInfo"><lease type="HttpNfcLease">fake</lease><entity type="VirtualMachine">vm-1</entity>{urls}<leaseTimeout>300</leaseTimeout></val></propSet></objects></returnval></RetrievePropertiesExResponse>"#));
                }
                if t.contains(">fake<") {
                    return soap("<OkResponse/>".into());
                }
            }
            let mut q = http.request(head.method, format!("https://127.0.0.1:{behind}{}", head.uri)).body(body);
            for k in ["cookie", "content-type", "soapaction"] {
                if let Some(v) = head.headers.get(k) {
                    q = q.header(k, v);
                }
            }
            let a = q.send().await.unwrap();
            let mut out = axum::http::Response::builder().status(a.status());
            for k in ["set-cookie", "content-type"] {
                for v in a.headers().get_all(k) {
                    out = out.header(k, v);
                }
            }
            out.body(Body::from(a.bytes().await.unwrap())).unwrap()
        }
    });
    tokio::spawn(
        async move { axum_server::bind_rustls(std::net::SocketAddr::from(([127, 0, 0, 1], port)), tls).serve(app.into_make_service()).await.unwrap() },
    );
    eventually("the stand-in", async || tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_ok()).await;
    esx.port = port;
    esx
}
/// The first disk needs two pieces.
fn exported(i: usize) -> Vec<u8> {
    vec![i as u8 + 1; if i == 0 { 70 << 20 } else { 1000 }]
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
    let l = Lab::on(with_export(esx, 2).await).await;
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
    assert!(whole == exported(0) && d.file(&format!("{folder}/disk1.vmdk.0000")).unwrap() == exported(1));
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
