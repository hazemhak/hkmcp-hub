//! Catalog sync against a registry that pages, fails and changes; plus live installs on request.
mod common;
use axum::{
    Json, Router,
    extract::{Query, State},
    http::StatusCode,
    response::IntoResponse,
    routing::get,
};
use common::*;
use reqwest::Method;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

#[derive(Default)]
struct Reg {
    /// name, version, status, updated
    items: Vec<(String, String, String, String)>,
    requests: Vec<HashMap<String, String>>,
    fail_next: u32,
    /// Refuse pages from this offset on.
    broken_at: Option<usize>,
    data: HashMap<String, Value>,
}
type Shared = Arc<Mutex<Reg>>;

async fn servers(State(s): State<Shared>, Query(q): Query<HashMap<String, String>>) -> axum::response::Response {
    let mut r = s.lock().unwrap();
    r.requests.push(q.clone());
    let at: usize = q.get("cursor").and_then(|c| c.strip_prefix("at-")?.parse().ok()).unwrap_or(0);
    if r.fail_next > 0 {
        r.fail_next -= 1;
        return (StatusCode::SERVICE_UNAVAILABLE, [("retry-after", "0")]).into_response();
    }
    if r.broken_at.is_some_and(|b| at >= b) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let since = q.get("updated_since");
    let all: Vec<_> = r.items.iter().filter(|i| since.is_none_or(|s| i.3 >= *s) && (since.is_some() || i.2 != "deleted")).cloned().collect();
    let page: Vec<Value> = all
        .iter()
        .skip(at)
        .take(100)
        .map(|(name, version, status, updated)| {
            let server = r.data.get(name).cloned().unwrap_or_else(|| json!({"name": name, "description": format!("Works with {name}"), "version": version, "remotes": [{"type": "streamable-http", "url": format!("https://{}.example.com/mcp", name.replace('/', "-"))}]}));
            json!({"server": server, "_meta": {"io.modelcontextprotocol.registry/official": {"status": status, "updatedAt": updated, "publishedAt": updated, "isLatest": true}}})
        })
        .collect();
    let mut meta = json!({"count": page.len()});
    if at + 100 < all.len() {
        meta["nextCursor"] = json!(format!("at-{}", at + 100));
    }
    Json(json!({"servers": page, "metadata": meta})).into_response()
}

async fn registry(n: usize) -> (Shared, u16) {
    let s = Shared::default();
    s.lock().unwrap().items = (0..n).map(|i| (format!("com.test/server-{i:03}"), "1.0.0".into(), "active".into(), "2026-01-01T00:00:00Z".into())).collect();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let app = Router::new().route("/v0.1/servers", get(servers)).with_state(s.clone());
    tokio::spawn(async move { axum::serve(l, app).await });
    (s, port)
}
async fn add(hub: &TestHub, port: u16) -> String {
    // Keeps the real registry out of these tests.
    hub.admin.call(Method::PATCH, "/registries/official", Some(json!({"enabled": false}))).await;
    hub.admin.post("/registries", json!({"name": "Test", "url": format!("http://127.0.0.1:{port}"), "allow_lan": true})).await["id"].as_str().unwrap().into()
}
async fn state(hub: &TestHub, id: &str) -> Value {
    hub.admin.get("/registries").await["items"].as_array().unwrap().iter().find(|r| r["id"] == id).unwrap().clone()
}
async fn synced(hub: &TestHub, id: &str, after: i64) {
    eventually("sync to finish", async || state(hub, id).await["last_sync_at"].as_i64().is_some_and(|t| t > after)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sync_pages_retries_and_applies_changes() {
    let hub = TestHub::new().await;
    let (reg, port) = registry(250).await;
    reg.lock().unwrap().fail_next = 2;
    let id = add(&hub, port).await;
    synced(&hub, &id, 0).await;
    let s = state(&hub, &id).await;
    assert_eq!((s["entries"].as_i64(), s["last_error"].is_null()), (Some(250), true), "{s}");
    assert_eq!(reg.lock().unwrap().requests.len(), 5, "three pages and two retries");

    let hits = hub.admin.get("/marketplace?q=server%20042").await;
    assert_eq!((hits["total"].as_i64(), hits["items"][0]["name"].as_str()), (Some(1), Some("com.test/server-042")), "{hits}");

    // Changes: one new version, one deprecated, one deleted, one new.
    {
        let mut r = reg.lock().unwrap();
        let now = "2999-01-01T00:00:00Z".to_string();
        r.items[1] = ("com.test/server-001".into(), "1.1.0".into(), "active".into(), now.clone());
        r.items[2].2 = "deprecated".into();
        r.items[2].3 = now.clone();
        r.items[3].2 = "deleted".into();
        r.items[3].3 = now.clone();
        r.items.push(("com.test/brand-new".into(), "0.1.0".into(), "active".into(), now));
        r.requests.clear();
    }
    let before = s["last_sync_at"].as_i64().unwrap();
    hub.admin.post(&format!("/registries/{id}/sync"), json!({})).await;
    synced(&hub, &id, before).await;
    {
        let r = reg.lock().unwrap();
        assert!(r.requests.len() == 1 && r.requests[0].contains_key("updated_since"), "only changes are fetched: {:?}", r.requests);
    }
    assert_eq!(state(&hub, &id).await["entries"], 250);
    assert_eq!(hub.admin.get("/marketplace?q=001").await["items"][0]["version"], "1.1.0");
    assert_eq!(hub.admin.get("/marketplace?q=002").await["total"], 0);
    assert_eq!(hub.admin.get("/marketplace?q=002&status=deprecated").await["total"], 1);
    assert_eq!(hub.admin.get("/marketplace?q=003&status=any").await["total"], 0);
    assert_eq!(hub.admin.get("/marketplace?q=brand").await["total"], 1);
    // Favorites belong to one user.
    hub.admin.post("/marketplace/favorite", json!({"registry": id, "name": "com.test/brand-new", "favorite": true})).await;
    assert_eq!(hub.admin.get("/marketplace?favorites=true").await["total"], 1);
    let (_, v) = hub.user("vera", "viewer").await;
    assert_eq!(v.get("/marketplace?favorites=true").await["total"], 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn interrupted_sync_resumes_after_a_restart() {
    let mut hub = TestHub::new().await;
    let (reg, port) = registry(350).await;
    reg.lock().unwrap().broken_at = Some(200);
    let id = add(&hub, port).await;
    synced(&hub, &id, 0).await;
    let s = state(&hub, &id).await;
    assert_eq!(s["entries"], 200, "finished pages are kept: {s}");
    assert!(s["last_error"].as_str().unwrap().contains("403"));
    // Browsing works from the local copy while the registry is down.
    assert_eq!(hub.admin.get("/marketplace?size=1").await["total"], 200);

    hub.proc = None; // A hard kill, not a clean stop.
    reg.lock().unwrap().broken_at = None;
    reg.lock().unwrap().requests.clear();
    hub.proc = Some(start(&hub.dir, hub.port));
    wait_healthy(hub.base()).await;
    let before = s["last_sync_at"].as_i64().unwrap();
    hub.admin.post(&format!("/registries/{id}/sync"), json!({})).await;
    synced(&hub, &id, before).await;
    assert_eq!(state(&hub, &id).await["entries"], 350);
    let r = reg.lock().unwrap();
    assert_eq!(r.requests[0].get("cursor").map(String::as_str), Some("at-200"), "it continued where it stopped");
}

#[tokio::test(flavor = "multi_thread")]
async fn installs_need_the_exact_approval() {
    let hub = TestHub::new().await;
    let (reg, port) = registry(1).await;
    let (_m, mock) = mock_http("--http", &[]);
    reg.lock().unwrap().data.insert(
        "com.test/server-000".into(),
        json!({"name": "com.test/server-000", "title": "Demo", "description": "d", "version": "1.0.0",
            "remotes": [{"type": "streamable-http", "url": "https://demo.example.com/{tenant}", "variables": {"tenant": {"isRequired": true, "description": "Your tenant"}}, "headers": [{"name": "X-Key", "isRequired": true, "isSecret": true}]}],
            "packages": [{"registryType": "mcpb", "identifier": "https://x/y.mcpb", "version": "1.0.0", "transport": {"type": "stdio"}}]}),
    );
    let id = add(&hub, port).await;
    synced(&hub, &id, 0).await;
    let e = hub.admin.get(&format!("/marketplace/entry?registry={id}&name=com.test/server-000")).await;
    assert!(e["choices"][0]["unsupported"].is_string() && e["choices"][1]["fields"].as_array().unwrap().len() == 2, "{e}");
    let mut b = json!({"registry": id, "name": "com.test/server-000", "option": 1, "values": {"var:tenant": "acme"}});
    let (s, v) = hub.admin.call(Method::POST, "/marketplace/preview", Some(b.clone())).await;
    assert!(s == 400 && v["error"]["message"].as_str().unwrap().contains("X-Key"), "{v}");
    b["values"]["header:X-Key"] = json!("k");
    let p = hub.admin.post("/marketplace/preview", b.clone()).await;
    assert!(!p.to_string().contains("\"k\"") && p["headers"] == json!(["X-Key"]), "{p}");
    assert_eq!(p["url"], "https://demo.example.com/acme");
    b["approval"] = json!("no");
    assert_eq!(hub.admin.call(Method::POST, "/marketplace/install", Some(b.clone())).await.0, 409);
    b["approval"] = p["approval"].clone();
    // Approving one tenant does not approve another.
    let mut other = b.clone();
    other["values"]["var:tenant"] = json!("evil");
    assert_eq!(hub.admin.call(Method::POST, "/marketplace/install", Some(other)).await.0, 409);
    let sid = hub.admin.post("/marketplace/install", b).await["id"].as_str().unwrap().to_string();
    let srv = hub.admin.get(&format!("/servers/{sid}")).await;
    assert_eq!((srv["installed_version"].as_str(), srv["approved_by"].as_str(), srv["name"].as_str()), (Some("1.0.0"), Some("admin"), Some("Demo")));
    assert_eq!(hub.admin.get("/marketplace?installed=true").await["total"], 1);

    // A registry cannot point an installation at the local network.
    reg.lock().unwrap().data.insert(
        "com.test/server-000".into(),
        json!({"name": "com.test/server-000", "version": "2.0.0", "remotes": [{"type": "streamable-http", "url": format!("http://127.0.0.1:{mock}/mcp")}]}),
    );
    let t = state(&hub, &id).await["last_sync_at"].as_i64().unwrap();
    hub.admin.post(&format!("/registries/{id}/sync"), json!({"full": true})).await;
    synced(&hub, &id, t).await;
    let p = hub.admin.post("/marketplace/preview", json!({"registry": id, "name": "com.test/server-000", "option": 0})).await;
    assert!(p["problems"][0].as_str().unwrap().contains("private"), "{p}");
    assert_eq!(hub.admin.get("/updates").await[0]["latest"], "2.0.0");
}

/// Installs, upgrades and rolls back a real npm package: `-- --ignored`
#[tokio::test(flavor = "multi_thread")]
#[ignore = "downloads packages"]
async fn real_install_upgrade_and_rollback() {
    let hub = TestHub::new().await;
    let (reg, port) = registry(1).await;
    let entry = |id: &str, v: &str| json!({"name": "com.test/server-000", "title": "Everything", "version": v, "packages": [{"registryType": "npm", "identifier": id, "version": v, "transport": {"type": "stdio"}}]});
    let publish = async |hub: &TestHub, rid: &str, v: &str, id: &str| {
        reg.lock().unwrap().data.insert("com.test/server-000".into(), entry(id, v));
        let t = state(hub, rid).await["last_sync_at"].as_i64().unwrap_or(0);
        hub.admin.post(&format!("/registries/{rid}/sync"), json!({"full": true})).await;
        synced(hub, rid, t).await;
    };
    let pkg = "@modelcontextprotocol/server-memory";
    reg.lock().unwrap().data.insert("com.test/server-000".into(), entry(pkg, "2026.7.4"));
    let rid = add(&hub, port).await;
    synced(&hub, &rid, 0).await;
    let mut b = json!({"registry": rid, "name": "com.test/server-000", "option": 0});
    let p = hub.admin.post("/marketplace/preview", b.clone()).await;
    assert_eq!((p["command"].as_str(), p["problems"].as_array().unwrap().len()), (Some("npx -y @modelcontextprotocol/server-memory@2026.7.4"), 0), "{p}");
    b["approval"] = p["approval"].clone();
    let sid = hub.admin.post("/marketplace/install", b).await["id"].as_str().unwrap().to_string();
    let tools = hub.admin.post(&format!("/servers/{sid}/refresh"), json!({})).await["tools"].as_i64().unwrap();
    assert!(tools > 3);

    // A version that does not exist is caught before anything changes.
    publish(&hub, &rid, "9999.1.1", pkg).await;
    let p = hub.admin.post(&format!("/updates/{sid}/preview"), json!({})).await;
    assert!(p["preview"]["problems"][0].as_str().unwrap().contains("npm has no"), "{p}");
    assert_eq!(hub.admin.call(Method::POST, &format!("/updates/{sid}/apply"), Some(json!({"approval": p["preview"]["approval"]}))).await.0, 409);

    publish(&hub, &rid, "2026.8.31", pkg).await;
    let p = hub.admin.post(&format!("/updates/{sid}/preview"), json!({})).await;
    let r = hub.admin.post(&format!("/updates/{sid}/apply"), json!({"approval": p["preview"]["approval"]})).await;
    assert_eq!(r["version"], "2026.8.31");
    assert!(hub.admin.get(&format!("/servers/{sid}")).await["command_line"].as_str().unwrap().ends_with("@2026.8.31"));
    hub.admin.post(&format!("/servers/{sid}/rollback"), json!({})).await;
    let s = hub.admin.get(&format!("/servers/{sid}")).await;
    assert!(s["command_line"].as_str().unwrap().ends_with("@2026.7.4") && s["installed_version"] == "2026.7.4", "{s}");
    hub.admin.post(&format!("/servers/{sid}/refresh"), json!({})).await;
}

/// The live registry, end to end: `-- --ignored`
#[tokio::test(flavor = "multi_thread")]
#[ignore = "downloads the public catalog"]
async fn live_registry_full_sync() {
    let hub = TestHub::new().await;
    let t = std::time::Instant::now();
    hub.admin.post("/registries/official/sync", json!({})).await;
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        let s = state(&hub, "official").await;
        if s["last_sync_at"].is_i64() {
            println!("{} entries in {:?}: {s}", s["entries"], t.elapsed());
            assert!(s["last_error"].is_null() && s["entries"].as_i64().unwrap() > 1000);
            break;
        }
        assert!(t.elapsed().as_secs() < 280, "{s}");
    }
    let t = std::time::Instant::now();
    let r = hub.admin.get("/marketplace?q=github&installable=true").await;
    println!("search: {} hits in {:?}; first {}", r["total"], t.elapsed(), r["items"][0]["name"]);
    println!("{}", hub.admin.get("/marketplace/facets").await);
}
