//! Secure Access with stand-ins for Tailscale, cloudflared, the system's programs and both providers (`mock-access`).
//! The hub and its root service are the real ones; the service runs without root and writes below a test folder.
#![cfg(target_os = "linux")]
mod common;
use common::*;
use reqwest::Method;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Command, Stdio},
    time::Duration,
};

const STAND_IN: &str = env!("CARGO_BIN_EXE_mock-access");

struct Lab {
    hub: TestHub,
    dir: PathBuf,
    api: String,
    _run: (Proc, Proc, tempfile::TempDir),
}
impl Lab {
    async fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        assert!(Command::new(STAND_IN).arg("setup").arg(&dir).status().unwrap().success());
        let api = format!("http://127.0.0.1:{}", free_port());
        let server = Proc(Command::new(STAND_IN).args(["api", api.rsplit(':').next().unwrap()]).spawn().unwrap());
        let env = [
            ("HKMCP_TEST_ACCESS", dir.display().to_string()),
            ("HKMCP_TEST_TAILSCALE_API", format!("{api}/ts")),
            ("HKMCP_TEST_CLOUDFLARE_API", format!("{api}/cf")),
        ];
        let hub = TestHub::with(&env).await;
        let helper =
            Command::new(HUB).arg("--data-dir").arg(&hub.dir).arg("access-helper").env("HKMCP_TEST_ACCESS", &dir).stdout(Stdio::null()).spawn().unwrap();
        let lab = Self { hub, dir, api, _run: (server, Proc(helper), tmp) };
        eventually("the root service", async || lab.get("tailscale").await["helper"] == true).await;
        lab
    }
    async fn get(&self, path: &str) -> Value {
        self.hub.admin.get(&format!("/access/{path}")).await
    }
    async fn call(&self, m: Method, path: &str, body: Value) -> (u16, Value) {
        let (s, v) = self.hub.admin.call(m, &format!("/access/{path}"), Some(body)).await;
        (s.as_u16(), v)
    }
    async fn ok(&self, m: Method, path: &str, body: Value) -> Value {
        let (s, v) = self.call(m, path, body).await;
        assert_eq!(s, 200, "{path}: {v}");
        v
    }
    async fn refused(&self, m: Method, path: &str, body: Value) -> String {
        let (s, v) = self.call(m, path, body).await;
        assert!((400..500).contains(&s) || s == 502, "{path}: {s} {v}");
        v["error"]["message"].as_str().unwrap().to_string()
    }
    async fn install(&self, program: &str, what: &str) {
        self.ok(Method::POST, "install", json!({"program": program, "what": what})).await;
        eventually("the installation", async || self.get("job").await["done"] == true).await;
        assert_eq!(self.get("job").await["error"], Value::Null);
    }
    /// What the programs were told, except questions.
    fn calls(&self) -> Vec<String> {
        let v: Value = serde_json::from_slice(&std::fs::read(self.dir.join("state.json")).unwrap()).unwrap();
        v["calls"].as_array().unwrap().iter().map(|c| c.as_str().unwrap().to_string()).collect()
    }
    fn file(&self, path: &str) -> PathBuf {
        self.dir.join("root").join(path)
    }
    async fn provider(&self) -> Value {
        client().get(format!("{}/calls", self.api)).send().await.unwrap().json().await.unwrap()
    }
    async fn network(&self) -> Value {
        self.hub.admin.get("/settings").await["settings"]["network"].clone()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn tailscale_from_nothing_to_a_public_address() {
    let lab = Lab::new().await;
    let v = lab.get("tailscale").await;
    assert_eq!((&v["program"]["installed"], &v["unsupported"]), (&json!(false), &Value::Null));
    lab.install("tailscale", "install").await;
    assert!(lab.calls().iter().any(|c| c.contains("install tailscale")));
    assert!(
        std::fs::read_to_string(lab.file("etc/apt/sources.list.d/tailscale.list"))
            .unwrap()
            .contains("signed-by=/usr/share/keyrings/tailscale-archive-keyring.gpg] https://pkgs.tailscale.com/stable/ubuntu")
    );

    // Sign in with the browser, or with a key.
    let link = "https://login.tailscale.com/a/1234567890";
    assert_eq!(lab.ok(Method::POST, "tailscale/up", json!({})).await["link"], link);
    assert_eq!(lab.get("tailscale").await["state"]["sign_in"], link);
    assert!(lab.refused(Method::POST, "tailscale/up", json!({"auth_key": "tskey-auth-bad"})).await.contains("invalid key"));
    lab.ok(Method::POST, "tailscale/up", json!({"auth_key": "tskey-auth-good"})).await;
    assert!(!lab.calls().iter().any(|c| c.contains("tskey-")), "a key was visible in a command line");
    assert_eq!(std::fs::read_dir(lab.file("run/hkmcp-hub-access")).unwrap().count(), 0, "a key was left in a file");

    let s = lab.get("tailscale").await["state"].clone();
    assert_eq!((&s["state"], &s["me"]["name"], &s["me"]["last_seen"]), (&json!("Running"), &json!("hub.tail1234.ts.net"), &Value::Null));
    let names: Vec<&str> = s["devices"].as_array().unwrap().iter().map(|d| d["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["office-router.tail1234.ts.net", "phone.tail1234.ts.net", "old-laptop.tail1234.ts.net"], "online ones come first");
    assert_eq!(
        lab.ok(Method::POST, "tailscale/ping", json!({"address": "100.100.1.2"})).await,
        json!({"ok": true, "ms": 4.0, "relayed": false, "error": null})
    );

    // Disconnecting and connecting again keeps settings that differ from the defaults.
    lab.ok(Method::PATCH, "tailscale/settings", json!({"hostname": "hub"})).await;
    lab.ok(Method::POST, "tailscale/down", json!({})).await;
    assert_eq!(lab.get("tailscale").await["state"]["state"], "Stopped");
    lab.ok(Method::POST, "tailscale/up", json!({})).await;
    assert_eq!(lab.get("tailscale").await["state"]["state"], "Running");
    assert!(lab.calls().last().unwrap().contains("--hostname=hub"));

    // Private first, then for everyone. The first time, Tailscale wants Funnel to be turned on.
    assert_eq!(lab.network().await["trusted_proxies"], json!([]));
    lab.ok(Method::POST, "tailscale/https", json!({"reach": "private"})).await;
    assert_eq!(lab.network().await["trusted_proxies"], json!(["127.0.0.1/32", "::1/128"]), "visitors must not pass as this computer");
    let h = lab.get("tailscale").await["https"].clone();
    assert_eq!((&h[0]["url"], &h[0]["hub"], &h[0]["public"]), (&json!("https://hub.tail1234.ts.net"), &json!(true), &json!(false)));
    assert!(
        lab.ok(Method::POST, "tailscale/https", json!({"reach": "public"})).await["link"].as_str().unwrap().starts_with("https://login.tailscale.com/f/funnel")
    );
    lab.ok(Method::POST, "tailscale/https", json!({"reach": "public"})).await;
    assert_eq!(lab.get("tailscale").await["https"][0]["public"], true);
    assert!(lab.calls().last().unwrap().ends_with(&format!("funnel --bg --yes --https=443 --set-path=/ http://127.0.0.1:{}", lab.hub.port)));

    // Only the hub's own addresses can become its public one. Turning it off forgets it.
    assert!(lab.refused(Method::PUT, "public-url", json!({"url": "https://evil.example"})).await.contains("not an address of this hub"));
    assert!(lab.refused(Method::POST, "check", json!({"url": "https://evil.example"})).await.contains("not an address of this hub"));
    lab.ok(Method::PUT, "public-url", json!({"url": "https://hub.tail1234.ts.net"})).await;
    assert_eq!(lab.network().await["public_url"], "https://hub.tail1234.ts.net");
    assert_eq!(lab.ok(Method::POST, "tailscale/https", json!({"reach": "off"})).await["public_url_cleared"], true);
    assert_eq!((&lab.network().await["public_url"], &lab.get("tailscale").await["https"]), (&json!(""), &json!([])));

    lab.install("tailscale", "uninstall").await;
    assert_eq!(lab.get("tailscale").await["program"]["installed"], false);
    assert!(!lab.file("etc/apt/sources.list.d/tailscale.list").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn risky_changes_go_back() {
    let lab = Lab::new().await;
    lab.install("tailscale", "install").await;
    lab.ok(Method::POST, "tailscale/up", json!({"auth_key": "tskey-auth-good"})).await;
    let set = async |p: Value| lab.ok(Method::PATCH, "tailscale/settings", p).await["undo"].clone();
    let now = async |k: &str| lab.get("tailscale").await["state"]["settings"][k].clone();

    assert_eq!(set(json!({"ssh": true, "share_routes": ["192.168.1.0/24"], "offer_exit_node": true})).await, Value::Null);
    assert_eq!((now("share_routes").await, now("offer_exit_node").await), (json!(["192.168.1.0/24"]), json!(true)));
    assert!(std::fs::read_to_string(lab.file("etc/sysctl.d/99-hkmcp-hub-tailscale.conf")).unwrap().contains("net.ipv4.ip_forward = 1"));
    set(json!({"share_routes": [], "offer_exit_node": false})).await;
    assert!(!lab.file("etc/sysctl.d/99-hkmcp-hub-tailscale.conf").exists());

    // Kept, undone by hand, and undone when the hub stops before anybody answered.
    let u = set(json!({"shields_up": true})).await;
    assert!(lab.refused(Method::PATCH, "tailscale/settings", json!({"ssh": false})).await.contains("Keep or undo"));
    lab.ok(Method::POST, "undo", json!({"id": u["id"], "keep": true})).await;
    assert_eq!(now("shields_up").await, true);
    set(json!({"shields_up": false})).await;
    let u = set(json!({"exit_node": "100.100.1.3"})).await;
    assert_eq!(now("exit_node").await, "100.100.1.3");
    lab.ok(Method::POST, "undo", json!({"id": u["id"], "keep": false})).await;
    assert_eq!(now("exit_node").await, "");
    lab.refused(Method::POST, "undo", json!({"id": u["id"], "keep": true})).await;
    set(json!({"shields_up": true})).await;
    Command::new("kill").arg(lab.hub.proc.as_ref().unwrap().0.id().to_string()).status().unwrap();
    eventually("the undo at the end", async || lab.calls().iter().rfind(|c| c.contains("--shields-up")).unwrap().contains("--shields-up=false")).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_tailscale_account() {
    let lab = Lab::new().await;
    lab.install("tailscale", "install").await;
    assert!(lab.refused(Method::PUT, "tailscale/key", json!({"kind": "token", "token": "abc"})).await.contains("not a Tailscale key"));
    assert!(lab.refused(Method::PUT, "tailscale/key", json!({"kind": "token", "token": "tskey-api-wrong"})).await.contains("does not accept the key"));
    lab.ok(Method::PUT, "tailscale/key", json!({"kind": "token", "token": "tskey-api-good"})).await;
    lab.ok(Method::PUT, "tailscale/key", json!({"kind": "client", "id": "c1", "secret": "tskey-client-good"})).await;
    assert_eq!(lab.get("tailscale").await["key"], "client");
    let db = [std::fs::read(lab.hub.dir.join("hub.db")).unwrap(), std::fs::read(lab.hub.dir.join("hub.db-wal")).unwrap_or_default()].concat();
    assert!(!db.windows(12).any(|w| w == b"tskey-client"), "the key is readable in the database");

    let device = async |id: &str| lab.get("tailscale/devices").await.as_array().unwrap().iter().find(|d| d["id"] == id).cloned();
    assert_eq!(device("n9").await.unwrap()["authorized"], false);
    for change in [
        json!({"action": "approve"}),
        json!({"action": "rename", "name": "tv"}),
        json!({"action": "tags", "tags": ["tv"]}),
        json!({"action": "key_expiry", "enabled": false}),
        json!({"action": "routes", "routes": ["10.20.0.0/24"]}),
    ] {
        lab.ok(Method::POST, "tailscale/devices/n9", change).await;
    }
    let d = device("n9").await.unwrap();
    assert_eq!(
        (&d["authorized"], &d["name"], &d["tags"], &d["key_never_expires"], &d["routes"]),
        (&json!(true), &json!("tv.tail1234.ts.net"), &json!(["tag:tv"]), &json!(true), &json!(["10.20.0.0/24"]))
    );
    lab.ok(Method::POST, "tailscale/devices/n9", json!({"action": "remove"})).await;
    assert!(device("n9").await.is_none());
    lab.refused(Method::POST, "tailscale/devices/n1%2Fexpire", json!({"action": "approve"})).await;

    let n = lab.get("tailscale/network").await;
    assert_eq!((n["users"]["data"].as_array().unwrap().len(), &n["keys"]["data"], &n["dns"]["data"]["names"]), (2, &json!([]), &json!(true)));
    lab.ok(Method::POST, "tailscale/users/u2", json!({"action": "approve"})).await;
    lab.ok(Method::POST, "tailscale/users/u2", json!({"action": "role", "role": "admin"})).await;
    lab.refused(Method::POST, "tailscale/users/u2", json!({"action": "role", "role": "owner"})).await;
    let k = lab.ok(Method::POST, "tailscale/auth-keys", json!({"description": "for the TV", "days": 7, "reusable": true, "tags": ["tag:tv"]})).await;
    assert!(k["key"].as_str().unwrap().starts_with("tskey-auth-"));
    let n = lab.get("tailscale/network").await;
    assert_eq!((&n["users"]["data"][1]["role"], &n["keys"]["data"][0]["reusable"]), (&json!("admin"), &json!(true)));
    lab.ok(Method::PUT, "tailscale/dns", json!({"names": false, "nameservers": ["9.9.9.9"], "search": ["home.lan"], "split": {"home.lan": ["192.168.1.1"]}}))
        .await;
    assert_eq!(
        lab.get("tailscale/network").await["dns"]["data"],
        json!({"names": false, "nameservers": ["9.9.9.9"], "search": ["home.lan"], "split": {"home.lan": ["192.168.1.1"]}})
    );

    // Rules: a mistake is not saved, and neither is an old version.
    let r = n["rules"]["data"].clone();
    let rules = |text: &str, save: bool| json!({"text": text, "etag": r["etag"], "save": save});
    assert!(lab.refused(Method::PUT, "tailscale/rules", rules("nobody@", true)).await.contains("want: Accept, got: Drop"));
    lab.ok(Method::PUT, "tailscale/rules", rules("{}", false)).await;
    assert_eq!(lab.get("tailscale/network").await["rules"]["data"], r);
    lab.ok(Method::PUT, "tailscale/rules", rules("{} // new", true)).await;
    assert!(lab.refused(Method::PUT, "tailscale/rules", rules("{} // late", true)).await.contains("Load them again"));

    let log = std::fs::read_to_string(lab.hub.dir.join("test-output.txt")).unwrap() + &lab.hub.admin.get("/audit?limit=100").await.to_string();
    assert!(!log.contains("tskey-"), "a key is in a log");
    let (_, viewer) = lab.hub.user("eve", "operator").await;
    assert_eq!(viewer.call(Method::GET, "/access/tailscale", None).await.0, 403);
}

#[tokio::test(flavor = "multi_thread")]
async fn cloudflare_from_nothing_to_a_public_address() {
    let lab = Lab::new().await;
    lab.install("cloudflared", "install").await;
    assert!(lab.refused(Method::PUT, "cloudflare/key", json!({"key": "cf-wrong-key-0123456789"})).await.contains("does not accept the key"));
    assert!(lab.refused(Method::PUT, "cloudflare/key", json!({"key": "cf-dns-only-0123456789"})).await.contains("Cloudflare Tunnel: Edit"));
    lab.ok(Method::PUT, "cloudflare/key", json!({"key": "cf-good-key-0123456789"})).await;

    // A name that is in use stays, and nothing is left at Cloudflare.
    let (_, v) = lab.call(Method::POST, "cloudflare/setup", json!({"name": "Hub", "hostname": "taken.example.com"})).await;
    assert_eq!(v["error"]["code"], "name_in_use");
    assert_eq!(lab.provider().await["tunnels"], json!({}));
    assert!(lab.refused(Method::POST, "cloudflare/setup", json!({"name": "Hub", "hostname": "hub.elsewhere.net"})).await.contains("no domain"));

    assert_eq!(lab.ok(Method::POST, "cloudflare/setup", json!({"name": "Hub", "hostname": "Hub.Example.com"})).await["url"], "https://hub.example.com");
    let p = lab.provider().await;
    let (id, t) = p["tunnels"].as_object().unwrap().iter().next().unwrap();
    let own = format!("http://127.0.0.1:{}", lab.hub.port);
    assert_eq!(t["config"]["ingress"], json!([{"hostname": "hub.example.com", "service": own}, {"service": "http_status:404"}]));
    let record = |p: &Value, name: &str| p["records"].as_array().unwrap().iter().find(|r| r["name"] == name).cloned();
    assert_eq!(record(&p, "hub.example.com").unwrap()["content"], format!("{id}.cfargotunnel.com"));
    // The token is in a file of root only, and systemd hands it to the tunnel.
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(std::fs::metadata(lab.file("etc/hkmcp-hub-tunnel.token")).unwrap().permissions().mode() & 0o777, 0o600);
    let unit = std::fs::read_to_string(lab.file("etc/systemd/system/hkmcp-hub-tunnel.service")).unwrap();
    assert!(unit.contains("EnvironmentFile=/etc/hkmcp-hub-tunnel.token") && !unit.contains("TUNNEL_TOKEN") && unit.contains("DynamicUser=yes"));
    let v = lab.get("cloudflare").await;
    assert_eq!((&v["program"]["service"]["state"], &v["tunnel"]["managed"]), (&json!("active"), &json!(true)));
    lab.ok(Method::PUT, "public-url", json!({"url": "https://hub.example.com"})).await;

    // More addresses. Rules that somebody made at Cloudflare stay.
    let nas = json!({"to": "service", "hostname": "nas.example.com", "service": "https://192.168.1.10:5001", "any_certificate": true});
    lab.ok(Method::POST, "cloudflare/addresses", nas).await;
    let taken = json!({"to": "service", "hostname": "taken.example.com", "service": "http://192.168.1.11"});
    assert_eq!(lab.call(Method::POST, "cloudflare/addresses", taken.clone()).await.1["error"]["code"], "name_in_use");
    let mut yes = taken;
    yes["replace"] = json!(true);
    lab.ok(Method::POST, "cloudflare/addresses", yes).await;
    lab.refused(Method::POST, "cloudflare/addresses", json!({"to": "service", "hostname": "x.example.com", "service": "file:///etc/passwd"})).await;
    let a = lab.get("cloudflare/addresses").await;
    let list: Vec<_> =
        a["items"].as_array().unwrap().iter().map(|i| (i["hostname"].as_str().unwrap(), i["hub"] == true, i["any_certificate"] == true)).collect();
    assert_eq!(list, [("hub.example.com", true, false), ("nas.example.com", false, true), ("taken.example.com", false, false)]);
    let (st, _) = lab.hub.admin.call(Method::DELETE, "/access/cloudflare/addresses/nas.example.com", None).await;
    assert_eq!(st, 200);
    assert!(record(&lab.provider().await, "nas.example.com").is_none());

    let token = std::fs::read(lab.file("etc/hkmcp-hub-tunnel.token")).unwrap();
    lab.ok(Method::POST, "cloudflare/secret", json!({})).await;
    assert_ne!(std::fs::read(lab.file("etc/hkmcp-hub-tunnel.token")).unwrap(), token);

    assert!(lab.refused(Method::POST, "install", json!({"program": "cloudflared", "what": "uninstall"})).await.contains("Remove the tunnel first"));
    lab.ok(Method::POST, "cloudflare/remove", json!({"everywhere": true})).await;
    let p = lab.provider().await;
    assert_eq!((&p["tunnels"], &p["records"]), (&json!({}), &json!([])));
    assert_eq!(lab.network().await["public_url"], "");
    assert!(!lab.file("etc/hkmcp-hub-tunnel.token").exists() && !lab.file("etc/systemd/system/hkmcp-hub-tunnel.service").exists());

    // A tunnel that exists, from the command that Cloudflare shows.
    lab.refused(Method::POST, "cloudflare/token", json!({"token": "cloudflared service install nonsense"})).await;
    let token = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, r#"{"a":"a1","t":"t9","s":"c2VjcmV0"}"#);
    lab.ok(Method::POST, "cloudflare/token", json!({"token": format!("sudo cloudflared service install {token}")})).await;
    let v = lab.get("cloudflare").await;
    assert_eq!((&v["tunnel"]["id"], &v["tunnel"]["managed"]), (&json!("t9"), &json!(false)));
    lab.ok(Method::POST, "cloudflare/remove", json!({"everywhere": false})).await;
    lab.install("cloudflared", "uninstall").await;
}

/// The root service must not serve anybody but the hub. MCP servers run as the hub's user, so they reach its socket.
#[tokio::test(flavor = "multi_thread")]
async fn only_the_hub_can_ask_the_root_service() {
    let lab = Lab::new().await;
    let ask = |line: String| {
        let mut s = std::os::unix::net::UnixStream::connect(lab.dir.join("access.sock")).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        s.write_all(line.as_bytes()).unwrap();
        let mut r = String::new();
        BufReader::new(s).read_line(&mut r).unwrap();
        r
    };
    let op = json!({"op": "install", "program": "tailscale"});
    for key in ["", &"a".repeat(43)] {
        assert!(ask(format!("{}\n", json!({"key": key, "request": op}))).contains("does not come from the hub"));
    }
    let key = std::fs::read_to_string(lab.hub.dir.join("access.key")).unwrap();
    for op in [json!({"op": "run", "command": "id"}), json!({"op": "service", "unit": "ssh", "action": "stop"}), json!({"op": "install", "program": "nmap"})] {
        assert!(ask(format!("{}\n", json!({"key": key, "request": op}))).contains("not valid"), "{op}");
    }
    for op in [
        json!({"op": "serve", "public": true, "port": 443, "mounts": [{"path": "/", "target": "/etc"}]}),
        json!({"op": "serve", "public": true, "port": 22, "mounts": [{"path": "/", "target": "http://127.0.0.1:1"}]}),
        json!({"op": "tunnel", "token": "x\nExecStart=/bin/sh"}),
        json!({"op": "switch", "account": "--help"}),
    ] {
        assert!(ask(format!("{}\n", json!({"key": key, "request": op}))).contains("is not valid"), "{op}");
    }
    assert!(ask(format!("{}\n", json!({"key": key, "request": {"op": "log", "unit": "tailscale", "lines": 5}}))).contains("a line of the log"));
    assert!(!lab.calls().iter().any(|c| c.contains("install")));
    // tests/security.rs shows that an MCP server cannot read the key.
}
