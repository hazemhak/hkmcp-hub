//! Measures the numbers in docs/PERFORMANCE.md. Run it on a quiet machine:
//! `cargo test --release --features test-tools --test bench -- --ignored --nocapture`
mod common;
use common::*;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// A session over plain HTTP, so the client side adds as little as possible.
struct Raw {
    http: reqwest::Client,
    url: String,
    token: String,
    session: Option<String>,
}
impl Raw {
    async fn send(&self, body: Value) -> reqwest::Result<reqwest::Response> {
        let mut r = self.http.post(&self.url).header("accept", "application/json, text/event-stream").bearer_auth(&self.token).json(&body);
        if let Some(s) = &self.session {
            r = r.header("mcp-session-id", s);
        }
        r.send().await
    }
    async fn open(http: reqwest::Client, url: String, token: &str) -> Self {
        let mut c = Self { http, url, token: token.into(), session: None };
        let r = c.send(json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "bench", "version": "1"}}})).await.unwrap();
        assert_eq!(r.status(), 200);
        c.session = r.headers().get("mcp-session-id").map(|v| v.to_str().unwrap().into());
        r.text().await.unwrap();
        c.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).await.unwrap();
        c
    }
    /// Calls `echo` and returns the time it took, or nothing when the answer was wrong.
    async fn echo(&self, tool: &str) -> Option<Duration> {
        let t = Instant::now();
        let r =
            self.send(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": {"text": "hello-bench"}}})).await.ok()?;
        let ok = r.status() == 200 && r.text().await.ok()?.contains("hello-bench");
        ok.then(|| t.elapsed())
    }
}

fn at(v: &mut [Duration], p: f64) -> f64 {
    v.sort_unstable();
    v[((v.len() - 1) as f64 * p) as usize].as_secs_f64() * 1000.0
}
fn memory(pid: u32) -> f64 {
    let s = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    s.lines().find_map(|l| l.strip_prefix("VmRSS:")).unwrap().trim().trim_end_matches(" kB").parse::<f64>().unwrap() / 1024.0
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement, not a check"]
async fn measure() {
    let mut hub = TestHub::new().await;
    let pid = |h: &TestHub| h.proc.as_ref().unwrap().0.id();
    let http = || reqwest::Client::builder().no_proxy().pool_max_idle_per_host(600).build().unwrap();
    println!("processors: {}", std::thread::available_parallelism().unwrap());

    let mut starts = vec![];
    for _ in 0..5 {
        hub.proc = None;
        let t = Instant::now();
        hub.proc = Some(start(&hub.dir, hub.port));
        while std::net::TcpStream::connect(("127.0.0.1", hub.port)).is_err() {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        wait_healthy(hub.base()).await;
        starts.push(t.elapsed());
    }
    println!("start until healthy: median {:.0} ms, slowest {:.0} ms", at(&mut starts, 0.5), at(&mut starts, 1.0));
    tokio::time::sleep(Duration::from_secs(5)).await;
    println!("memory, idle, no servers: {:.1} MB", memory(pid(&hub)));

    // 100 servers over HTTP from four processes, and 20 local programs.
    let mocks: Vec<_> = (0..4).map(|_| mock_http("--http", &[])).collect();
    for i in 0..100 {
        let url = format!("http://127.0.0.1:{}/mcp", mocks[i % 4].1);
        hub.add(json!({"name": format!("web {i}"), "slug": format!("web{i}"), "kind": "http", "config": {"url": url, "allow_lan": true}})).await;
    }
    for i in 0..20 {
        hub.add_mock(&format!("local{i}"), json!({"lazy": false})).await;
    }
    let o = hub.admin.get("/overview").await;
    println!("servers: {}, tools: {}", o["servers"], o["tools"]);
    tokio::time::sleep(Duration::from_secs(5)).await;
    println!("memory, idle, 120 connected servers: {:.1} MB", memory(pid(&hub)));

    let token = hub.key(json!({"name": "bench"})).await;
    let hub_url = format!("{}/mcp", hub.base());
    let direct = Raw::open(http(), format!("http://127.0.0.1:{}/mcp", mocks[0].1), "none").await;
    let through = Raw::open(http(), hub_url.clone(), &token).await;
    for _ in 0..200 {
        direct.echo("echo").await.unwrap();
        through.echo("web0__echo").await.unwrap();
        through.echo("local0__echo").await.unwrap();
    }
    let (mut a, mut b, mut c) = (vec![], vec![], vec![]);
    for _ in 0..2000 {
        a.push(direct.echo("echo").await.unwrap());
        b.push(through.echo("web0__echo").await.unwrap());
        c.push(through.echo("local0__echo").await.unwrap());
    }
    for (name, v) in [("direct to an HTTP server", &mut a), ("through the hub to the same server", &mut b), ("through the hub to a local program", &mut c)] {
        println!("one at a time, {name}: median {:.2} ms, P95 {:.2} ms, P99 {:.2} ms", at(v, 0.5), at(v, 0.95), at(v, 0.99));
    }

    // 500 clients, each with its own session and always one request open.
    let shared = http();
    let clients = futures::future::join_all((0..500).map(|_| Raw::open(shared.clone(), hub_url.clone(), &token))).await;
    let t = Instant::now();
    let work = clients.iter().enumerate().map(|(i, c)| async move {
        let mut v = vec![];
        for n in 0..60 {
            v.push(c.echo(&format!("web{}__echo", (i + n) % 100)).await);
        }
        v
    });
    let all = futures::future::join_all(work).await.concat();
    let took = t.elapsed().as_secs_f64();
    let mut good: Vec<_> = all.iter().flatten().copied().collect();
    println!(
        "500 at once: {} requests, {} failed, {:.0} per second, median {:.0} ms, P95 {:.0} ms, P99 {:.0} ms",
        all.len(),
        all.len() - good.len(),
        all.len() as f64 / took,
        at(&mut good, 0.5),
        at(&mut good, 0.95),
        at(&mut good, 0.99)
    );
    println!("memory right after: {:.1} MB", memory(pid(&hub)));
    drop(clients);
    tokio::time::sleep(Duration::from_secs(20)).await;
    println!("memory 20 seconds later: {:.1} MB", memory(pid(&hub)));
}
