//! Starts the real `hkmcp-hub` program in a temporary folder and talks to it over HTTP.
#![allow(dead_code)]
use reqwest::{Method, StatusCode};
use rmcp::{
    RoleClient, ServiceExt,
    model::*,
    service::RunningService,
    transport::{StreamableHttpClientTransport, streamable_http_client::StreamableHttpClientTransportConfig},
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

pub const MOCK: &str = env!("CARGO_BIN_EXE_mock-mcp");
pub const HUB: &str = env!("CARGO_BIN_EXE_hkmcp-hub");
pub const PASSWORD: &str = "a long test password";

/// A port that nothing uses. Tests run side by side, and the system may name a port again before the first test has taken it,
/// which would make one test talk to the hub of another.
pub fn free_port() -> u16 {
    static GIVEN: std::sync::Mutex<Vec<u16>> = std::sync::Mutex::new(vec![]);
    loop {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut given = GIVEN.lock().unwrap();
        if !given.contains(&port) {
            given.push(port);
            return port;
        }
    }
}

/// A child process that ends with the test.
pub struct Proc(pub Child);
impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub struct TestHub {
    pub dir: PathBuf,
    _tmp: Option<tempfile::TempDir>,
    pub port: u16,
    pub proc: Option<Proc>,
    pub admin: User,
}

/// A signed-in dashboard user.
#[derive(Clone)]
pub struct User {
    pub http: reqwest::Client,
    pub base: String,
    pub csrf: String,
}

pub fn client() -> reqwest::Client {
    hkmcp_hub::net::tls::install_crypto();
    reqwest::Client::builder().no_proxy().cookie_store(true).tls_danger_accept_invalid_certs(true).redirect(reqwest::redirect::Policy::none()).build().unwrap()
}

impl User {
    pub async fn call(&self, m: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut r = self.http.request(m, format!("{}/api/v1{path}", self.base)).header("x-csrf-token", &self.csrf);
        if let Some(b) = body {
            r = r.json(&b);
        }
        let r = r.send().await.unwrap();
        let s = r.status();
        let t = r.text().await.unwrap();
        (s, serde_json::from_str(&t).unwrap_or(Value::String(t)))
    }
    pub async fn get(&self, path: &str) -> Value {
        let (s, v) = self.call(Method::GET, path, None).await;
        assert_eq!(s, 200, "GET {path}: {v}");
        v
    }
    pub async fn post(&self, path: &str, body: Value) -> Value {
        let (s, v) = self.call(Method::POST, path, Some(body)).await;
        assert_eq!(s, 200, "POST {path}: {v}");
        v
    }
    pub async fn login(base: &str, name: &str, password: &str) -> Self {
        let http = client();
        let r = http.post(format!("{base}/api/v1/auth/login")).json(&json!({"username": name, "password": password})).send().await.unwrap();
        assert_eq!(r.status(), 200, "{}", r.text().await.unwrap());
        let v: Value = r.json().await.unwrap();
        Self { http, base: base.into(), csrf: v["csrf"].as_str().unwrap().into() }
    }
}

pub fn start(dir: &Path, port: u16) -> Proc {
    start_with(dir, port, &[])
}
pub fn start_with(dir: &Path, port: u16, env: &[(&str, String)]) -> Proc {
    let log = std::fs::File::options().create(true).append(true).open(dir.join("test-output.txt")).unwrap();
    let c = Command::new(HUB)
        .args(["run", "--bind", "127.0.0.1", "--port", &port.to_string(), "--data-dir"])
        .arg(dir)
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stdout(log.try_clone().unwrap())
        .stderr(log)
        .spawn()
        .unwrap();
    Proc(c)
}

pub async fn wait_healthy(base: &str) {
    let http = client();
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(20) {
        if http.get(format!("{base}/health")).send().await.is_ok_and(|r| r.status() == 200) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{base} did not become healthy");
}

pub async fn eventually<F: AsyncFnMut() -> bool>(what: &str, mut f: F) {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(20) {
        if f().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("timed out waiting: {what}");
}

impl TestHub {
    pub async fn new() -> Self {
        Self::with(&[]).await
    }
    pub async fn with(env: &[(&str, String)]) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().to_path_buf();
        let port = free_port();
        let proc = start_with(&dir, port, env);
        let base = format!("http://127.0.0.1:{port}");
        wait_healthy(&base).await;
        let token = std::fs::read_to_string(dir.join("setup-token")).unwrap();
        let http = client();
        let r = http.post(format!("{base}/api/v1/auth/setup")).json(&json!({"token": token, "username": "admin", "password": PASSWORD})).send().await.unwrap();
        assert_eq!(r.status(), 200);
        let v: Value = r.json().await.unwrap();
        let admin = User { http, base, csrf: v["csrf"].as_str().unwrap().into() };
        let hub = Self { dir, _tmp: Some(tmp), port, proc: Some(proc), admin };
        hub.settings(|s| {
            s["security"]["allowed_commands"].as_array_mut().unwrap().push(json!(MOCK));
            s["marketplace"]["auto_sync"] = json!(false);
        })
        .await;
        hub
    }
    pub fn base(&self) -> &str {
        &self.admin.base
    }
    pub async fn settings(&self, f: impl FnOnce(&mut Value)) {
        let mut s = self.admin.get("/settings").await["settings"].clone();
        f(&mut s);
        let (st, v) = self.admin.call(Method::PUT, "/settings", Some(json!({"settings": s}))).await;
        assert_eq!(st, 200, "{v}");
    }
    /// Adds the mock over stdio and waits until its tools are known.
    pub async fn add_mock(&self, name: &str, config: Value) -> String {
        let mut c = json!({"command": MOCK});
        c.as_object_mut().unwrap().extend(config.as_object().cloned().unwrap_or_default());
        self.add(json!({"name": name, "kind": "stdio", "config": c})).await
    }
    pub async fn add(&self, server: Value) -> String {
        let id = self.admin.post("/servers", server).await["id"].as_str().unwrap().to_string();
        self.admin.post(&format!("/servers/{id}/refresh"), json!({})).await;
        id
    }
    pub async fn key(&self, body: Value) -> String {
        self.admin.post("/keys", body).await["token"].as_str().unwrap().into()
    }
    pub async fn user(&self, name: &str, role: &str) -> (String, User) {
        let id = self.admin.post("/users", json!({"username": name, "password": PASSWORD, "role": role})).await["id"].as_str().unwrap().to_string();
        (id, User::login(self.base(), name, PASSWORD).await)
    }
    pub async fn mcp(&self, slug: &str, token: &str) -> RunningService<RoleClient, ClientConfig> {
        self.try_mcp(slug, token).await.unwrap()
    }
    pub async fn try_mcp(&self, slug: &str, token: &str) -> Result<RunningService<RoleClient, ClientConfig>, String> {
        let url = if slug.is_empty() { format!("{}/mcp", self.base()) } else { format!("{}/mcp/{slug}", self.base()) };
        let cfg = StreamableHttpClientTransportConfig::with_uri(url).auth_header(token);
        let t = StreamableHttpClientTransport::with_client(client(), cfg);
        ClientConfig::new(ClientCapabilities::default(), Implementation::new("test-client", "1.0")).serve(t).await.map_err(|e| e.to_string())
    }
    /// One raw request, for checks below the protocol library.
    pub async fn raw(&self, path: &str, headers: &[(&str, &str)], body: Value) -> reqwest::Response {
        let mut r = client().post(format!("{}{path}", self.base())).header("accept", "application/json, text/event-stream").json(&body);
        for (k, v) in headers {
            r = r.header(*k, *v);
        }
        r.send().await.unwrap()
    }
    pub fn log(&self) -> String {
        std::fs::read_to_string(self.dir.join("test-output.txt")).unwrap_or_default()
    }
}

pub fn args(v: Value) -> JsonObject {
    v.as_object().cloned().unwrap()
}
pub async fn call(c: &RunningService<RoleClient, ClientConfig>, tool: &str, a: Value) -> Result<CallToolResult, String> {
    c.call_tool(CallToolRequestParams::new(tool.to_string()).with_arguments(args(a))).await.map_err(|e| e.to_string())
}
pub fn text(r: &CallToolResult) -> String {
    r.content.iter().filter_map(|c| c.as_text().map(|t| t.text.clone())).collect()
}
pub async fn say(c: &RunningService<RoleClient, ClientConfig>, tool: &str, a: Value) -> String {
    text(&call(c, tool, a).await.unwrap())
}

pub fn mock_http(flag: &str, env: &[(&str, &str)]) -> (Proc, u16) {
    let port = free_port();
    let c = Proc(Command::new(MOCK).args([flag, &port.to_string()]).envs(env.iter().copied()).stdin(Stdio::null()).spawn().unwrap());
    for _ in 0..100 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return (c, port);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("mock did not start");
}
