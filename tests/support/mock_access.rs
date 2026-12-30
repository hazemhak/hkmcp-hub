//! Stand-ins for Secure Access in the tests.
//!
//! `mock-access setup DIR` fills DIR/bin with the programs the hub calls. They are this program under other names, and keep
//! what they are told in DIR/state.json. `mock-access api PORT` answers like the APIs of Tailscale (/ts) and Cloudflare (/cf).
//! What `tailscale` prints here was copied from the real program, version 1.106.6.
use axum::{
    Json, Router,
    body::Bytes,
    extract::State,
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

const LINK: &str = "https://login.tailscale.com/a/1234567890";
const NAME: &str = "hub.tail1234.ts.net";

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let name = Path::new(&args[0]).file_name().unwrap().to_string_lossy().into_owned();
    let a: Vec<&str> = args[1..].iter().map(String::as_str).collect();
    if name == "mock-access" {
        match a[..] {
            ["setup", dir] => setup(Path::new(dir)),
            ["api", port] => tokio::runtime::Runtime::new().unwrap().block_on(api(port.parse().unwrap())),
            _ => panic!("setup DIR, or api PORT"),
        }
        return;
    }
    let dir = PathBuf::from(std::env::var_os("HKMCP_TEST_ACCESS").unwrap());
    let mut s: Value = serde_json::from_slice(&std::fs::read(dir.join("state.json")).unwrap()).unwrap();
    s["calls"].as_array_mut().unwrap().push(json!(format!("{name} {}", a.join(" "))));
    let r = program(&name, &a, &mut s, &dir);
    let reads = ["status", "debug", "show", "policy", "-W"].iter().any(|r| a.contains(r));
    if !reads {
        // The hub reads at any time, so it never sees half a file.
        let tmp = dir.join(format!("state.{}", std::process::id()));
        std::fs::write(&tmp, serde_json::to_vec_pretty(&s).unwrap()).unwrap();
        std::fs::rename(tmp, dir.join("state.json")).unwrap();
    }
    match r {
        Ok(t) => println!("{t}"),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}

fn link(dir: &Path, name: &str) {
    #[cfg(unix)]
    let _ = std::os::unix::fs::symlink(std::env::current_exe().unwrap(), dir.join("bin").join(name));
    #[cfg(not(unix))]
    unimplemented!("{} {name}: Linux only", dir.display());
}
fn setup(dir: &Path) {
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    for n in ["apt-get", "apt-cache", "dpkg-query", "systemctl", "journalctl", "sysctl"] {
        link(dir, n);
    }
    let prefs = json!({"RouteAll": false, "ExitNodeID": "", "ExitNodeIP": "", "ExitNodeAllowLANAccess": false, "CorpDNS": true, "RunSSH": false, "ShieldsUp": false, "Hostname": "", "AdvertiseRoutes": null, "AutoUpdate": {"Check": true, "Apply": false}});
    let s = json!({"state": "NeedsLogin", "prefs": prefs, "serve": {}, "units": {}, "funnel": false, "calls": []});
    std::fs::write(dir.join("state.json"), s.to_string()).unwrap();
}

fn program(name: &str, a: &[&str], s: &mut Value, dir: &Path) -> Result<String, String> {
    let package = a.last().copied().unwrap_or("");
    let has = |p: &str| dir.join("bin").join(p).exists();
    match name {
        "apt-get" if a.contains(&"install") => {
            link(dir, package);
            s[format!("{package}-version")] = json!("2.0.0");
            Ok(format!("Setting up {package} (2.0.0) ..."))
        }
        "apt-get" if a.contains(&"remove") || a.contains(&"purge") => {
            let _ = std::fs::remove_file(dir.join("bin").join(package));
            Ok(format!("Removing {package} (2.0.0) ..."))
        }
        "apt-get" => Ok("Reading package lists...".into()),
        "dpkg-query" => {
            if has(package) {
                Ok(s[format!("{package}-version")].as_str().unwrap_or("1.0.0").into())
            } else {
                Err("no packages found".into())
            }
        }
        "apt-cache" => Ok(format!("{package}:\n  Installed: x\n  Candidate: 2.0.0")),
        "systemctl" => {
            let unit = &mut s["units"][package];
            match a[0] {
                "show" => {
                    let there = dir.join("root/etc/systemd/system").join(package).exists() || (package == "tailscaled.service" && has("tailscale"));
                    let state = if unit["on"] == true { "active" } else { "inactive" };
                    let start = if unit["enabled"] == true { "enabled" } else { "disabled" };
                    return Ok(format!("LoadState={}\nActiveState={state}\nSubState=x\nUnitFileState={start}", if there { "loaded" } else { "not-found" }));
                }
                "enable" => unit["enabled"] = json!(true),
                "disable" => unit["enabled"] = json!(false),
                _ => {}
            }
            if ["start", "restart"].contains(&a[0]) || a.contains(&"--now") && a[0] == "enable" {
                unit["on"] = json!(true);
            }
            if a[0] == "stop" || a.contains(&"--now") && a[0] == "disable" {
                unit["on"] = json!(false);
            }
            Ok(String::new())
        }
        "journalctl" => Ok("2026-01-01T00:00:00+00:00 test tailscaled[1]: a line of the log".into()),
        "sysctl" => Ok(String::new()),
        "tailscale" => tailscale(a, s),
        _ => Err("not a stand-in".into()),
    }
}

fn tailscale(a: &[&str], s: &mut Value) -> Result<String, String> {
    let value = |name: &str| a.iter().find_map(|x| x.strip_prefix(name)?.strip_prefix('='));
    match a[0] {
        "status" => Ok(status(s).to_string()),
        "debug" => Ok(s["prefs"].to_string()),
        "up" => {
            // The real one refuses in the same words when settings differ from its defaults.
            if s["prefs"]["Hostname"] != "" && value("--hostname").is_none() {
                return Err(format!("Error: changing settings via 'tailscale up' requires mentioning all\nnon-default flags. To proceed, either re-run your command with --reset or\nuse the command below to explicitly mention the current value of\nall non-default settings:\n\n\ttailscale up {} --hostname={}", a[1..].join(" "), s["prefs"]["Hostname"].as_str().unwrap()));
            }
            if let Some(f) = value("--auth-key") {
                let key = std::fs::read_to_string(f.strip_prefix("file:").ok_or("the key must come from a file")?).map_err(|e| e.to_string())?;
                if key != "tskey-auth-good" {
                    return Err("backend error: invalid key: unable to validate API key".into());
                }
            } else if s["state"] == "NeedsLogin" {
                s["url"] = json!(LINK);
                return Ok(format!("\nTo authenticate, visit:\n\n\t{LINK}\n"));
            }
            s["state"] = json!("Running");
            Ok(String::new())
        }
        "down" => {
            s["state"] = json!("Stopped");
            Ok(String::new())
        }
        "logout" => {
            s["state"] = json!("NeedsLogin");
            Ok(String::new())
        }
        "switch" if a.contains(&"--list") => Ok(json!([{"id": "ab12", "nickname": "me", "tailnet": "example.com", "account": "me@example.com", "selected": true}, {"id": "cd34", "nickname": "work", "tailnet": "work.example", "account": "me@work.example", "selected": false}]).to_string()),
        "switch" => Ok("Success.".into()),
        "set" => {
            let flag = |n: &str| value(n).map(|v| json!(v == "true"));
            for (n, k) in [("--accept-routes", "RouteAll"), ("--accept-dns", "CorpDNS"), ("--exit-node-allow-lan-access", "ExitNodeAllowLANAccess"), ("--shields-up", "ShieldsUp"), ("--ssh", "RunSSH")] {
                if let Some(v) = flag(n) {
                    s["prefs"][k] = v;
                }
            }
            if let Some(v) = flag("--auto-update") {
                s["prefs"]["AutoUpdate"]["Apply"] = v;
            }
            for (n, k) in [("--hostname", "Hostname"), ("--exit-node", "ExitNodeIP")] {
                if let Some(v) = value(n) {
                    s["prefs"][k] = json!(v);
                }
            }
            let mut routes: Vec<String> = s["prefs"]["AdvertiseRoutes"].as_array().into_iter().flatten().map(|r| r.as_str().unwrap().into()).collect();
            if let Some(v) = value("--advertise-routes") {
                routes.retain(|r| r.ends_with("/0"));
                routes.extend(v.split(',').filter(|r| !r.is_empty()).map(String::from));
            }
            if let Some(v) = value("--advertise-exit-node") {
                routes.retain(|r| !r.ends_with("/0"));
                if v == "true" {
                    routes.extend(["0.0.0.0/0".into(), "::/0".into()]);
                }
            }
            s["prefs"]["AdvertiseRoutes"] = json!(routes);
            Ok(String::new())
        }
        "ping" => Ok("pong from phone (100.100.1.2) via DERP(fra) in 31ms\npong from phone (100.100.1.2) via 192.168.1.7:41641 in 4ms".into()),
        "netcheck" => Ok(json!({"UDP": true, "IPv4": true, "IPv6": false, "MappingVariesByDestIP": false, "UPnP": true, "GlobalV4": "203.0.113.7:41641", "RegionLatency": {"1": 21_500_000, "2": 40_000_000}}).to_string()),
        "serve" if a[1] == "status" => Ok(s["serve"].to_string()),
        "serve" | "funnel" => {
            let port = value("--https").ok_or("no port")?;
            let path = value("--set-path").ok_or("no path")?;
            let at = format!("{NAME}:{port}");
            if a.last() == Some(&"off") {
                let handlers = s["serve"]["Web"][&at]["Handlers"].as_object_mut().ok_or("error: handler does not exist")?;
                handlers.remove(path).ok_or("error: handler does not exist")?;
                if handlers.is_empty() {
                    for (k, key) in [("Web", at.as_str()), ("TCP", port), ("AllowFunnel", at.as_str())] {
                        if let Some(o) = s["serve"][k].as_object_mut() {
                            o.remove(key);
                        }
                    }
                }
                return Ok(String::new());
            }
            // The first time, Tailscale wants Funnel to be turned on for the network.
            if a[0] == "funnel" && s["funnel"] != true {
                s["funnel"] = json!(true);
                return Ok("\nFunnel is not enabled on your tailnet.\nTo enable, visit:\n\n         https://login.tailscale.com/f/funnel?node=n1\n".into());
            }
            s["serve"]["TCP"][port] = json!({"HTTPS": true});
            s["serve"]["Web"][&at]["Handlers"][path] = json!({"Proxy": a.last().unwrap()});
            s["serve"]["AllowFunnel"][&at] = json!(a[0] == "funnel");
            Ok("Available on the internet:".into())
        }
        _ => Err(format!("unknown command {}", a[0])),
    }
}

fn status(s: &Value) -> Value {
    let on = s["state"] == "Running";
    let device = |id: &str, name: &str, os: &str, n: u8, online: bool, extra: Value| {
        let mut d = json!({"ID": id, "HostName": name, "DNSName": format!("{name}.tail1234.ts.net."), "OS": os, "UserID": 7, "TailscaleIPs": [format!("100.100.1.{n}"), format!("fd7a:115c:a1e0::{n}")],
            "CurAddr": "", "Relay": "fra", "RxBytes": 0, "TxBytes": 0, "Created": "2026-01-02T10:00:00Z", "LastSeen": "2026-06-01T08:00:00Z", "Online": online, "ExitNode": false, "ExitNodeOption": false, "Active": false});
        d.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        d
    };
    let exit = s["prefs"]["ExitNodeIP"] == "100.100.1.3";
    json!({
        "Version": "1.106.6-1-t30c547a20-g232ccd588", "BackendState": s["state"], "AuthURL": if s["state"] == "NeedsLogin" { s["url"].clone() } else { json!("") },
        "Health": if s["state"] == "Stopped" { json!(["Tailscale is stopped."]) } else { json!([]) },
        "CurrentTailnet": if on { json!({"Name": "me@example.com", "MagicDNSSuffix": "tail1234.ts.net"}) } else { Value::Null }, "CertDomains": [NAME],
        "Self": device("n1", "hub", "linux", 1, on, json!({"AllowedIPs": ["100.100.1.1/32"], "LastSeen": "0001-01-01T00:00:00Z"})),
        "User": {"7": {"ID": 7, "LoginName": "me@example.com", "DisplayName": "Me"}},
        "Peer": if on { json!({
            "k2": device("n2", "phone", "android", 2, true, json!({"Active": true, "CurAddr": "192.168.1.7:41641", "RxBytes": 1_048_576, "TxBytes": 524_288, "KeyExpiry": "2027-05-01T00:00:00Z"})),
            "k3": device("n3", "office-router", "linux", 3, true, json!({"ExitNodeOption": true, "ExitNode": exit, "PrimaryRoutes": ["10.20.0.0/24"], "Tags": ["tag:router"], "Active": true})),
            "k4": device("n4", "old-laptop", "windows", 4, false, json!({"Expired": true})),
        }) } else { Value::Null },
    })
}

// The two APIs

type Store = Arc<Mutex<Value>>;
async fn api(port: u16) {
    let device = |id: &str, name: &str, ok: bool| json!({"nodeId": id, "id": id, "name": format!("{name}.tail1234.ts.net"), "hostname": name, "addresses": ["100.100.1.9"], "user": "me@example.com", "os": "linux", "clientVersion": "1.106.6", "updateAvailable": false, "authorized": ok, "keyExpiryDisabled": false, "expires": "2027-05-01T00:00:00Z", "created": "2026-01-02T10:00:00Z", "lastSeen": "2026-06-01T08:00:00Z", "connectedToControl": ok, "tags": [], "advertisedRoutes": ["10.20.0.0/24"], "enabledRoutes": []});
    let s = json!({
        "calls": [], "count": 0,
        "devices": [device("n1", "hub", true), device("n2", "phone", true), device("n3", "office-router", true), device("n9", "new-tv", false)],
        "users": [{"id": "u1", "displayName": "Me", "loginName": "me@example.com", "role": "owner", "status": "active", "deviceCount": 4, "currentlyConnected": true, "lastSeen": "2026-06-01T08:00:00Z"},
                  {"id": "u2", "displayName": "Guest", "loginName": "guest@example.com", "role": "member", "status": "needs-approval", "deviceCount": 1, "lastSeen": "2026-06-01T08:00:00Z"}],
        "keys": {"k0": {"id": "k0", "keyType": "api", "description": "a token"}},
        "dns": {"nameservers": ["1.1.1.1"], "searchpaths": [], "split-dns": {}, "preferences": true},
        "acl": "// My rules\n{\"grants\": [{\"src\": [\"*\"], \"dst\": [\"*\"], \"ip\": [\"*\"]}]}", "etag": 1,
        "zones": [{"id": "z1", "name": "example.com", "status": "active", "account": {"id": "a1", "name": "Me"}}, {"id": "z2", "name": "other.org", "status": "pending", "account": {"id": "a1", "name": "Me"}}],
        "records": [{"id": "r1", "zone": "z1", "type": "A", "name": "taken.example.com", "content": "203.0.113.5", "proxied": false}],
        "tunnels": {},
    });
    let store: Store = Arc::new(Mutex::new(s));
    let l = tokio::net::TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    axum::serve(l, Router::new().fallback(answer).with_state(store)).await.unwrap();
}

async fn answer(State(s): State<Store>, m: Method, uri: Uri, h: HeaderMap, body: Bytes) -> Response {
    let mut s = s.lock().unwrap();
    let path = uri.path().to_string();
    if path == "/calls" {
        return Json(s.clone()).into_response();
    }
    s["calls"].as_array_mut().unwrap().push(json!(format!("{m} {path}")));
    let key = h.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("").trim_start_matches("Bearer ").to_string();
    let parts: Vec<&str> = path.split('/').skip(2).collect();
    if path.starts_with("/cf/") {
        let b = serde_json::from_slice(&body).unwrap_or_default();
        return match cloudflare(&mut s, &m, &parts, uri.query().unwrap_or(""), &key, b) {
            Ok(v) => Json(json!({"success": true, "errors": [], "result": v, "result_info": {"total_pages": 1}})).into_response(),
            Err((st, code, e)) => {
                (StatusCode::from_u16(st).unwrap(), Json(json!({"success": false, "errors": [{"code": code, "message": e}], "result": null}))).into_response()
            }
        };
    }
    if path == "/ts/oauth/token" {
        let ok = String::from_utf8_lossy(&body).contains("client_secret=tskey-client-good");
        return if ok {
            Json(json!({"access_token": "oauth-token", "expires_in": 3600})).into_response()
        } else {
            (StatusCode::UNAUTHORIZED, Json(json!({"message": "API token invalid"}))).into_response()
        };
    }
    if !["tskey-api-good", "oauth-token"].contains(&key.as_str()) {
        return (StatusCode::UNAUTHORIZED, Json(json!({"message": "API token invalid"}))).into_response();
    }
    let etag = format!("\"{}\"", s["etag"]);
    if parts[..] == ["tailnet", "-", "acl"] {
        if m == Method::GET {
            return ([("etag", etag)], s["acl"].as_str().unwrap().to_string()).into_response();
        }
        if h.get("if-match").and_then(|v| v.to_str().ok()) != Some(&etag) {
            return (StatusCode::PRECONDITION_FAILED, Json(json!({"message": "precondition failed, invalid old hash"}))).into_response();
        }
        s["acl"] = json!(String::from_utf8_lossy(&body));
        s["etag"] = json!(s["etag"].as_i64().unwrap() + 1);
        return s["acl"].as_str().unwrap().to_string().into_response();
    }
    if parts[..] == ["tailnet", "-", "acl", "validate"] {
        let bad = String::from_utf8_lossy(&body).contains("nobody@");
        return if bad {
            Json(json!({"message": "test(s) failed", "data": [{"user": "nobody@", "errors": ["address \"nas:22\": want: Accept, got: Drop"]}]})).into_response()
        } else {
            "".into_response()
        };
    }
    match tailnet(&mut s, &m, &parts, serde_json::from_slice(&body).unwrap_or_default()) {
        Some(v) => Json(v).into_response(),
        None => (StatusCode::NOT_FOUND, Json(json!({"message": "not found"}))).into_response(),
    }
}

fn tailnet(s: &mut Value, m: &Method, p: &[&str], b: Value) -> Option<Value> {
    Some(match (m.as_str(), p) {
        ("GET", ["tailnet", "-", "devices"]) => json!({"devices": s["devices"]}),
        ("DELETE", ["device", id]) => {
            s["devices"].as_array_mut()?.retain(|d| d["id"] != *id);
            json!(null)
        }
        ("POST", ["device", id, what]) => {
            let d = s["devices"].as_array_mut()?.iter_mut().find(|d| d["id"] == *id)?;
            match *what {
                "authorized" => d["authorized"] = b["authorized"].clone(),
                "name" => d["name"] = json!(format!("{}.tail1234.ts.net", b["name"].as_str()?)),
                "tags" => d["tags"] = b["tags"].clone(),
                "key" => d["keyExpiryDisabled"] = b["keyExpiryDisabled"].clone(),
                "routes" => d["enabledRoutes"] = b["routes"].clone(),
                "expire" => d["expired"] = json!(true),
                _ => return None,
            }
            json!(null)
        }
        ("GET", ["tailnet", "-", "users"]) => json!({"users": s["users"]}),
        ("POST", ["users", id, what]) => {
            let u = s["users"].as_array_mut()?.iter_mut().find(|u| u["id"] == *id)?;
            match *what {
                "role" => u["role"] = b["role"].clone(),
                "approve" | "restore" => u["status"] = json!("active"),
                "suspend" => u["status"] = json!("suspended"),
                "delete" => s["users"].as_array_mut()?.retain(|u| u["id"] != *id),
                _ => return None,
            }
            json!(null)
        }
        ("GET", ["tailnet", "-", "keys"]) => json!({"keys": s["keys"].as_object()?.keys().map(|k| json!({"id": k})).collect::<Vec<_>>()}),
        ("GET", ["tailnet", "-", "keys", id]) => s["keys"].get(*id)?.clone(),
        ("POST", ["tailnet", "-", "keys"]) => {
            s["count"] = json!(s["count"].as_i64()? + 1);
            let id = format!("kNew{}", s["count"]);
            let mut k = json!({"id": id, "keyType": "auth", "created": "2026-01-02T10:00:00Z", "expires": "2027-01-02T10:00:00Z", "capabilities": b["capabilities"], "description": b["description"]});
            s["keys"][&id] = k.clone();
            k["key"] = json!(format!("tskey-auth-{id}"));
            k
        }
        ("DELETE", ["tailnet", "-", "keys", id]) => s["keys"].as_object_mut()?.remove(*id)?,
        ("GET", ["tailnet", "-", "dns", what]) => {
            let v = s["dns"][*what].clone();
            match *what {
                "nameservers" => json!({"dns": v}),
                "searchpaths" => json!({"searchPaths": v}),
                "preferences" => json!({"magicDNS": v}),
                _ => v,
            }
        }
        (_, ["tailnet", "-", "dns", what]) => {
            s["dns"][*what] = match *what {
                "nameservers" => b["dns"].clone(),
                "searchpaths" => b["searchPaths"].clone(),
                "preferences" => b["magicDNS"].clone(),
                _ => b,
            };
            json!({})
        }
        _ => return None,
    })
}

type Refusal = (u16, i64, String);
fn cloudflare(s: &mut Value, m: &Method, p: &[&str], query: &str, key: &str, b: Value) -> Result<Value, Refusal> {
    let gone = || (404, 1003, "not found".to_string());
    match key {
        "cf-good-key-0123456789" => {}
        // Opens the domain, but has no permission for tunnels.
        "cf-dns-only-0123456789" if p[0] == "zones" => {}
        "cf-dns-only-0123456789" => return Err((403, 10000, "Authentication error".into())),
        _ => return Err((400, 6003, "Invalid request headers".into())),
    }
    let q = |k: &str| query.split('&').find_map(|x| x.strip_prefix(k)?.strip_prefix('=')).unwrap_or("").to_string();
    let id = |s: &mut Value, x: &str| {
        s["count"] = json!(s["count"].as_i64().unwrap() + 1);
        format!("{x}{}", s["count"])
    };
    Ok(match (m.as_str(), p) {
        ("GET", ["zones"]) => s["zones"].clone(),
        ("GET", ["zones", z, "dns_records"]) => {
            json!(s["records"].as_array().unwrap().iter().filter(|r| r["zone"] == *z && r["name"] == q("name")).collect::<Vec<_>>())
        }
        ("POST", ["zones", z, "dns_records"]) => {
            let mut r = b;
            r["id"] = json!(id(s, "r"));
            r["zone"] = json!(z);
            s["records"].as_array_mut().unwrap().push(r.clone());
            r
        }
        ("PUT" | "DELETE", ["zones", z, "dns_records", i]) => {
            let all = s["records"].as_array_mut().unwrap();
            let at = all.iter().position(|r| r["id"] == *i).ok_or_else(gone)?;
            if m == Method::DELETE {
                all.remove(at)
            } else {
                all[at] = b;
                all[at]["id"] = json!(i);
                all[at]["zone"] = json!(z);
                all[at].clone()
            }
        }
        ("GET", ["accounts", _, "cfd_tunnel"]) => json!(s["tunnels"].as_object().unwrap().values().collect::<Vec<_>>()),
        ("POST", ["accounts", _, "cfd_tunnel"]) => {
            if s["tunnels"].as_object().unwrap().values().any(|t| t["name"] == b["name"]) {
                return Err((409, 1013, "You already have a tunnel with this name".into()));
            }
            // cloudflared wants a real UUID and a real secret in the token.
            let i = format!("00000000-0000-4000-8000-{:0>12}", id(s, ""));
            s["tunnels"][&i] = json!({"id": i, "name": b["name"], "status": "healthy", "secret": STANDARD.encode([7; 32])});
            s["tunnels"][&i].clone()
        }
        ("GET", ["accounts", _, "cfd_tunnel", t]) => s["tunnels"].get(*t).ok_or_else(gone)?.clone(),
        ("PATCH", ["accounts", _, "cfd_tunnel", t]) => {
            assert_eq!(STANDARD.decode(b["tunnel_secret"].as_str().unwrap()).unwrap().len(), 32);
            s["tunnels"][*t]["secret"] = b["tunnel_secret"].clone();
            json!({})
        }
        ("DELETE", ["accounts", _, "cfd_tunnel", t]) => s["tunnels"].as_object_mut().unwrap().remove(*t).ok_or_else(gone)?,
        ("DELETE", ["accounts", _, "cfd_tunnel", _, "connections"]) => json!(null),
        ("GET", ["accounts", _, "cfd_tunnel", t, "configurations"]) => json!({"config": s["tunnels"][*t]["config"]}),
        ("PUT", ["accounts", _, "cfd_tunnel", t, "configurations"]) => {
            // Cloudflare refuses rules without one that catches everything at the end.
            let last = b["config"]["ingress"].as_array().and_then(|i| i.last().cloned()).unwrap_or_default();
            if last["hostname"].is_string() {
                return Err((400, 1056, "The last ingress rule must match all URLs".into()));
            }
            s["tunnels"][*t]["config"] = b["config"].clone();
            json!({})
        }
        ("GET", ["accounts", a, "cfd_tunnel", t, "token"]) => json!(STANDARD.encode(json!({"a": a, "t": t, "s": s["tunnels"][*t]["secret"]}).to_string())),
        _ => return Err(gone()),
    })
}
