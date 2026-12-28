//! Real MCP clients through the real hub to real server processes.
mod common;
use common::*;
use rmcp::model::*;
use serde_json::json;
use std::time::{Duration, Instant};

#[tokio::test(flavor = "multi_thread")]
async fn stdio_server_end_to_end() {
    let hub = TestHub::new().await;
    // The hub's own environment must not leak into servers.
    let id = hub.add_mock("Mock", json!({"env": {"GREETING": "hi"}})).await;
    let key = hub.key(json!({"name": "k"})).await;
    let c = hub.mcp("", &key).await;
    let tools = c.list_all_tools().await.unwrap();
    assert!(tools.iter().any(|t| t.name == "mock__echo") && tools.len() == 13, "{tools:?}");
    assert_eq!(say(&c, "mock__echo", json!({"text": "héllo"})).await, "héllo");
    assert_eq!(say(&c, "mock__add", json!({"a": 2, "b": 3})).await, "5");
    assert_eq!(say(&c, "mock__env", json!({"name": "GREETING"})).await, "hi");
    assert_eq!(say(&c, "mock__env", json!({"name": "CARGO_MANIFEST_DIR"})).await, "(unset)");
    assert_eq!(call(&c, "mock__fail", json!({})).await.unwrap().is_error, Some(true));
    assert!(call(&c, "mock__nope", json!({})).await.unwrap_err().contains("unknown tool"));

    let p = c.get_prompt(GetPromptRequestParams::new("mock__greet").with_arguments(args(json!({"name": "Sam"})))).await.unwrap();
    assert!(serde_json::to_string(&p).unwrap().contains("Hello Sam"));
    let r = c.read_resource(ReadResourceRequestParams::new("mock://readme")).await.unwrap();
    assert!(serde_json::to_string(&r).unwrap().contains("content of mock://readme"));
    let r = c.read_resource(ReadResourceRequestParams::new("mock://item/7")).await.unwrap();
    assert!(serde_json::to_string(&r).unwrap().contains("content of mock://item/7"));

    // A disabled tool disappears and cannot be called, in the running session too.
    hub.admin.call(reqwest::Method::PATCH, "/tools", Some(json!({"tools": [{"server_id": id, "name": "echo"}], "enabled": false}))).await;
    assert!(call(&c, "mock__echo", json!({"text": "x"})).await.is_err());
    assert_eq!(c.list_all_tools().await.unwrap().len(), 12);

    let o = hub.admin.get("/overview").await;
    assert_eq!((o["servers"].as_i64(), o["states"]["online"].as_i64(), o["sessions"].as_i64()), (Some(1), Some(1), Some(1)), "{o}");
    assert!(o["last_24h"]["requests"].as_i64().unwrap() >= 6, "{}", o["last_24h"]);
    c.cancel().await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn remote_transports_and_rest() {
    let hub = TestHub::new().await;
    let (_a, http) = mock_http("--http", &[("MOCK_TOKEN", "remote-secret")]);
    let (_b, sse) = mock_http("--sse", &[]);
    let url = format!("http://127.0.0.1:{http}/mcp");
    // Without the LAN switch the hub refuses private addresses.
    let (st, v) = hub.admin.call(reqwest::Method::POST, "/servers", Some(json!({"name": "x", "kind": "http", "config": {"url": url}}))).await;
    assert_eq!(st, 400, "{v}");
    hub.add(
        json!({"name": "Web", "kind": "http", "config": {"url": url, "allow_lan": true}, "secrets": {"headers": {"Authorization": "Bearer remote-secret"}}}),
    )
    .await;
    hub.add(json!({"name": "Old", "kind": "sse", "config": {"url": format!("http://127.0.0.1:{sse}/sse"), "allow_lan": true}})).await;
    let doc = json!({"openapi": "3.0.0", "info": {"title": "Items", "version": "1"}, "servers": [{"url": format!("http://127.0.0.1:{http}")}],
        "paths": {"/items/{id}": {"get": {"operationId": "getItem", "parameters": [{"name": "id", "in": "path", "required": true, "schema": {"type": "string"}}], "responses": {}}},
            "/items": {"post": {"operationId": "createItem", "requestBody": {"content": {"application/json": {"schema": {"type": "object", "properties": {"n": {"type": "integer"}}}}}}, "responses": {}}}}});
    let conv = hub.admin.post("/openapi/preview", json!({"text": doc.to_string()})).await;
    assert_eq!(conv["operations"].as_array().unwrap().len(), 2, "{conv}");
    hub.add(json!({"name": "Items", "kind": "rest", "config": {"url": conv["base_url"], "operations": conv["operations"], "allow_lan": true}, "secrets": {"headers": {"x-api-key": "k123"}}})).await;

    let c = hub.mcp("", &hub.key(json!({"name": "k"})).await).await;
    assert_eq!(say(&c, "web__echo", json!({"text": "a"})).await, "a");
    assert_eq!(say(&c, "old__echo", json!({"text": "b"})).await, "b");
    let r = say(&c, "items__getItem", json!({"id": "a/../b"})).await;
    assert!(r.contains("a/../b") && r.contains("k123"), "{r}");
    let r = call(&c, "items__createItem", json!({"body": {"n": 5}})).await.unwrap();
    assert!(text(&r).contains("\"n\"") && r.is_error != Some(true), "{r:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn crash_reconnect_timeout_and_cancel() {
    let hub = TestHub::new().await;
    let id = hub.add_mock("Mock", json!({"call_timeout_secs": 1})).await;
    let c = hub.mcp("", &hub.key(json!({"name": "k"})).await).await;
    let before = say(&c, "mock__instance", json!({})).await;
    let r = call(&c, "mock__crash", json!({})).await.unwrap();
    assert_eq!(r.is_error, Some(true), "a crash is reported, not hung: {r:?}");
    // The next call starts the server again without anyone's help.
    let mut after = String::new();
    eventually("the server to come back", async || match call(&c, "mock__instance", json!({})).await {
        Ok(r) if r.is_error != Some(true) => {
            after = text(&r);
            true
        }
        _ => false,
    })
    .await;
    assert_ne!(before, after);

    let t = Instant::now();
    let r = call(&c, "mock__sleep", json!({"ms": 20000})).await.unwrap();
    assert!(r.is_error == Some(true) && t.elapsed() < Duration::from_secs(4), "{r:?} after {:?}", t.elapsed());
    assert!(text(&r).contains("timed out"), "{}", text(&r));
    // The timed-out call is cancelled upstream, and the connection still works.
    eventually("cancellation upstream", async || say(&c, "mock__notes", json!({})).await.contains("cancelled")).await;
    let s = hub.admin.get(&format!("/servers/{id}")).await;
    assert_eq!(s["status"]["state"], "online", "{s}");
}

#[tokio::test(flavor = "multi_thread")]
async fn breaker_opens_and_recovers() {
    let hub = TestHub::new().await;
    hub.settings(|s| {
        s["gateway"]["breaker_threshold"] = json!(2);
        s["gateway"]["breaker_cooldown_secs"] = json!(1);
        s["gateway"]["connect_timeout_secs"] = json!(2);
    })
    .await;
    let (mock, port) = mock_http("--http", &[]);
    hub.add(json!({"name": "Web", "kind": "http", "config": {"url": format!("http://127.0.0.1:{port}/mcp"), "allow_lan": true}})).await;
    let c = hub.mcp("", &hub.key(json!({"name": "k"})).await).await;
    assert_eq!(say(&c, "web__echo", json!({"text": "1"})).await, "1");
    drop(mock);
    for _ in 0..4 {
        assert_eq!(call(&c, "web__echo", json!({"text": "2"})).await.unwrap().is_error, Some(true));
    }
    let t = Instant::now();
    assert_eq!(call(&c, "web__echo", json!({"text": "3"})).await.unwrap().is_error, Some(true));
    assert!(t.elapsed() < Duration::from_millis(500), "an open breaker fails fast, took {:?}", t.elapsed());
    let _again = Proc(std::process::Command::new(MOCK).args(["--http", &port.to_string()]).spawn().unwrap());
    eventually("recovery", async || call(&c, "web__echo", json!({"text": "4"})).await.is_ok_and(|r| r.is_error != Some(true))).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn sessions_are_isolated_when_asked() {
    let hub = TestHub::new().await;
    hub.add_mock("Own", json!({"isolation": "session"})).await;
    hub.add_mock("Shared", json!({})).await;
    let key = hub.key(json!({"name": "k"})).await;
    let (a, b) = (hub.mcp("", &key).await, hub.mcp("", &key).await);
    say(&a, "own__note", json!({"text": "from a"})).await;
    assert_eq!(say(&b, "own__notes", json!({})).await, "");
    assert_eq!(say(&a, "own__notes", json!({})).await, "from a");
    assert_eq!(say(&a, "shared__instance", json!({})).await, say(&b, "shared__instance", json!({})).await);
    let pid: u32 = say(&a, "own__instance", json!({})).await.split('/').next().unwrap().parse().unwrap();
    a.cancel().await.unwrap();
    #[cfg(target_os = "linux")]
    eventually("the session's process to end", async || !std::path::Path::new(&format!("/proc/{pid}")).exists()).await;
    let _ = pid;
}

#[tokio::test(flavor = "multi_thread")]
async fn lazy_start_idle_stop_and_parallel_calls() {
    let hub = TestHub::new().await;
    let id = hub.add_mock("Lazy", json!({"lazy": true, "idle_shutdown_secs": 1})).await;
    eventually("idle shutdown", async || hub.admin.get(&format!("/servers/{id}")).await["status"]["state"] == "sleeping").await;
    let c = hub.mcp("", &hub.key(json!({"name": "k"})).await).await;
    // Its tools stay listed while it sleeps, and a call wakes it.
    assert_eq!(c.list_all_tools().await.unwrap().len(), 13);
    let t = Instant::now();
    let calls = (0..20).map(|_| call(&c, "lazy__sleep", json!({"ms": 300})));
    let r = futures::future::join_all(calls).await;
    assert!(r.iter().all(|r| r.as_ref().is_ok_and(|r| text(r) == "slept")), "{r:?}");
    assert!(t.elapsed() < Duration::from_secs(3), "20 calls run in parallel, took {:?}", t.elapsed());
}

#[tokio::test(flavor = "multi_thread")]
async fn name_conflicts_and_prefixes() {
    let hub = TestHub::new().await;
    hub.add_mock("One", json!({"prefix": ""})).await;
    hub.add_mock("Two", json!({"prefix": ""})).await;
    let c = hub.mcp("", &hub.key(json!({"name": "k"})).await).await;
    let names: Vec<String> = c.list_all_tools().await.unwrap().iter().map(|t| t.name.to_string()).collect();
    assert_eq!(names.len(), 26);
    assert!(names.contains(&"echo".into()) && names.contains(&"two__echo".into()), "{names:?}");
    assert_ne!(say(&c, "instance", json!({})).await, say(&c, "two__instance", json!({})).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn progress_reaches_the_client() {
    use rmcp::{ClientHandler, RoleClient, ServiceExt, service::NotificationContext, transport::*};
    #[derive(Clone, Default)]
    struct H(std::sync::Arc<std::sync::atomic::AtomicU32>);
    impl ClientHandler for H {
        async fn on_progress(&self, _: ProgressNotificationParam, _: NotificationContext<RoleClient>) {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }
    let hub = TestHub::new().await;
    hub.add_mock("Mock", json!({})).await;
    let key = hub.key(json!({"name": "k"})).await;
    let h = H::default();
    let cfg = streamable_http_client::StreamableHttpClientTransportConfig::with_uri(format!("{}/mcp", hub.base())).auth_header(&key);
    let c = h.clone().serve(StreamableHttpClientTransport::with_client(client(), cfg)).await.unwrap();
    let r = c.call_tool(CallToolRequestParams::new("mock__progress").with_arguments(args(json!({"steps": 5})))).await.unwrap();
    assert_eq!(text(&r), "done");
    eventually("five progress messages", async || h.0.load(std::sync::atomic::Ordering::SeqCst) == 5).await;
}

/// The packages people actually install. Needs Node.js, uv and the internet, so it runs on request:
/// `cargo test --features test-tools --test gateway -- --ignored`
#[tokio::test(flavor = "multi_thread")]
#[ignore = "downloads packages"]
async fn real_npm_and_pypi_servers() {
    let hub = TestHub::new().await;
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.txt"), "real file").unwrap();
    hub.add(json!({"name": "Everything", "kind": "stdio", "config": {"command": "npx", "args": ["-y", "@modelcontextprotocol/server-everything@2.5.1"]}}))
        .await;
    hub.add(
        json!({"name": "Files", "kind": "stdio", "config": {"command": "npx", "args": ["-y", "@modelcontextprotocol/server-filesystem@2.6.0", dir.path()]}}),
    )
    .await;
    hub.add(json!({"name": "Time", "kind": "stdio", "config": {"command": "uvx", "args": ["mcp-server-time@2026.12.25"]}})).await;
    let c = hub.mcp("", &hub.key(json!({"name": "k"})).await).await;
    for t in c.list_all_tools().await.unwrap() {
        println!("{}", t.name);
    }
    assert!(say(&c, "everything__echo", json!({"message": "hi"})).await.contains("hi"));
    assert!(say(&c, "files__read_text_file", json!({"path": dir.path().join("a.txt")})).await.contains("real file"));
    assert!(say(&c, "time__get_current_time", json!({"timezone": "Africa/Cairo"})).await.contains("Africa/Cairo"));
}
