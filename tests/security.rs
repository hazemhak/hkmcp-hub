//! Authentication, permissions and isolation, checked from the outside.
mod common;
use common::*;
use reqwest::Method;
use serde_json::{Value, json};
use std::collections::HashMap;

fn fill(path: &str) -> String {
    let mut out = String::new();
    for p in path.split('/').skip(1) {
        out.push('/');
        out.push_str(if p.starts_with('{') { "x" } else { p });
    }
    out
}

/// Walks the API's own description, so a new route cannot be forgotten here.
#[tokio::test(flavor = "multi_thread")]
async fn every_route_enforces_its_role_and_csrf() {
    let hub = TestHub::new().await;
    let (_, viewer) = hub.user("vera", "viewer").await;
    let (_, operator) = hub.user("omar", "operator").await;
    let spec = hub.admin.get("/openapi.json").await;
    let nobody = User { http: client(), base: hub.base().into(), csrf: String::new() };
    let mut open = vec![];
    let mut checked = 0;
    for (path, ops) in spec["paths"].as_object().unwrap() {
        for (method, op) in ops.as_object().unwrap() {
            let m = Method::from_bytes(method.to_uppercase().as_bytes()).unwrap();
            if op["security"] == json!([]) {
                open.push(format!("{method} {path}"));
                continue;
            }
            let p = fill(path);
            let body = (m != Method::GET).then(|| json!({}));
            let (s, v) = nobody.call(m.clone(), &p, body.clone()).await;
            assert_eq!(s, 401, "{method} {path} without a session: {v}");
            if m != Method::GET {
                let no_csrf = User { csrf: "wrong".into(), ..hub.admin.clone() };
                assert_eq!(no_csrf.call(m.clone(), &p, body.clone()).await.0, 403, "{method} {path} without the CSRF token");
            }
            let role = op["description"].as_str().unwrap();
            if !role.contains("viewer") {
                assert_eq!(viewer.call(m.clone(), &p, body.clone()).await.0, 403, "{method} {path} as viewer");
            }
            if role.contains("admin") {
                assert_eq!(operator.call(m.clone(), &p, body).await.0, 403, "{method} {path} as operator");
            }
            checked += 1;
        }
    }
    assert!(checked > 80, "only {checked} routes were checked");
    open.sort();
    // Agents have no session. tests/computer.rs checks that they need a token or a pairing code of their own.
    assert_eq!(open, ["get /auth/state", "get /computers/agent", "get /openapi.json", "post /auth/login", "post /auth/setup"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn mcp_needs_a_valid_credential() {
    let hub = TestHub::new().await;
    let ping = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"});
    let r = hub.raw("/mcp", &[], ping.clone()).await;
    assert_eq!(r.status(), 401);
    let h = r.headers()["www-authenticate"].to_str().unwrap().to_string();
    assert!(h.contains(&format!("resource_metadata=\"{}/.well-known/oauth-protected-resource/mcp\"", hub.base())), "{h}");
    for bad in ["Bearer nope", "Bearer hkm_nope", "Basic YTpi"] {
        assert_eq!(hub.raw("/mcp", &[("authorization", bad)], ping.clone()).await.status(), 401, "{bad}");
    }
    let key = hub.key(json!({"name": "k"})).await;
    assert_eq!(hub.raw(&format!("/mcp?token={key}"), &[], ping.clone()).await.status(), 401, "tokens in addresses are not accepted");
    // A dashboard session is no MCP credential.
    let r = hub.admin.http.post(format!("{}/mcp", hub.base())).json(&ping).send().await.unwrap();
    assert_eq!(r.status(), 401);
    let bearer = format!("Bearer {key}");
    let r = hub.raw("/mcp", &[("authorization", &bearer), ("origin", "https://evil.example")], ping.clone()).await;
    assert_eq!(r.status(), 403, "foreign web pages are refused");
    assert_eq!(hub.raw("/mcp/none", &[("authorization", &bearer)], ping).await.status(), 403);
    assert!(hub.try_mcp("", &key).await.is_ok());
}

#[tokio::test(flavor = "multi_thread")]
async fn read_only_means_confirmed_tools_only() {
    let hub = TestHub::new().await;
    let id = hub.add_mock("Mock", json!({})).await;
    let ro = hub.key(json!({"name": "ro", "read_only": true})).await;
    let c = hub.mcp("", &ro).await;
    // "liar" is annotated and described as read-only by the server. That grants nothing.
    assert_eq!(c.list_all_tools().await.unwrap().len(), 0);
    assert!(call(&c, "mock__liar", json!({})).await.unwrap_err().contains("unknown tool"));
    let confirm = json!({"tools": [{"server_id": id, "name": "notes"}, {"server_id": id, "name": "echo"}], "read_only": true});
    assert_eq!(hub.admin.call(Method::PATCH, "/tools", Some(confirm.clone())).await.0, 200);
    let names: Vec<_> = c.list_all_tools().await.unwrap().iter().map(|t| t.name.to_string()).collect();
    assert_eq!(names, ["mock__echo", "mock__notes"]);
    assert_eq!(say(&c, "mock__notes", json!({})).await, "");
    assert!(call(&c, "mock__note", json!({"text": "x"})).await.is_err());

    // The same through a read-only endpoint with a full key.
    hub.admin.post("/groups", json!({"slug": "readonly", "name": "RO", "include_all": true, "read_only": true})).await;
    let rw = hub.key(json!({"name": "rw"})).await;
    let c2 = hub.mcp("readonly", &rw).await;
    assert_eq!(c2.list_all_tools().await.unwrap().len(), 2);
    assert!(call(&c2, "mock__note", json!({"text": "x"})).await.is_err());

    // Only administrators can confirm, and a changed definition loses the confirmation.
    let (_, op) = hub.user("omar", "operator").await;
    assert_eq!(op.call(Method::PATCH, "/tools", Some(confirm)).await.0, 403);
    let s = hub.admin.get(&format!("/servers/{id}")).await;
    let mut cfg = s["config"].clone();
    cfg["env"] = json!({"MOCK_CHANGED": "1"});
    assert_eq!(hub.admin.call(Method::PUT, &format!("/servers/{id}"), Some(json!({"name": "Mock", "kind": "stdio", "config": cfg}))).await.0, 200);
    hub.admin.post(&format!("/servers/{id}/refresh"), json!({})).await;
    let names: Vec<_> = hub.mcp("", &ro).await.list_all_tools().await.unwrap().iter().map(|t| t.name.to_string()).collect();
    assert_eq!(names, ["mock__notes"], "echo changed, so it needs a new confirmation");
}

#[tokio::test(flavor = "multi_thread")]
async fn users_and_keys_are_isolated() {
    let hub = TestHub::new().await;
    let id = hub.add_mock("Mock", json!({})).await;
    let (alice_id, alice) = hub.user("alice", "operator").await;
    let (bob_id, bob) = hub.user("bob", "operator").await;
    let g = hub
        .admin
        .post(
            "/groups",
            json!({"slug": "private", "name": "P", "include_all": true, "restrict_users": true, "users": [{"user_id": alice_id, "read_only": false}]}),
        )
        .await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let ka = alice.post("/keys", json!({"name": "a"})).await;
    let kb = bob.post("/keys", json!({"name": "b"})).await;
    let (ta, tb) = (ka["token"].as_str().unwrap(), kb["token"].as_str().unwrap());
    let a = hub.mcp("private", ta).await;
    assert!(hub.try_mcp("private", tb).await.is_err());
    assert!(!bob.get("/groups").await.as_array().unwrap().iter().any(|x| x["id"] == g.as_str()), "bob does not learn about the endpoint");

    // Lists show only what is one's own.
    assert_eq!(alice.get("/keys").await.as_array().unwrap().len(), 1);
    assert_eq!(bob.call(Method::DELETE, &format!("/keys/{}", ka["id"].as_str().unwrap()), None).await.0, 404);
    assert_eq!(bob.call(Method::POST, "/keys", Some(json!({"name": "x", "user_id": alice_id}))).await.0, 403);
    assert_eq!(hub.admin.get("/keys").await.as_array().unwrap().len(), 2);

    // A stolen session id is useless with another credential.
    let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}});
    let r = hub.raw("/mcp", &[("authorization", &format!("Bearer {ta}"))], init).await;
    let sid = r.headers()["mcp-session-id"].to_str().unwrap().to_string();
    let list = json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"});
    let r = hub.raw("/mcp", &[("authorization", &format!("Bearer {tb}")), ("mcp-session-id", &sid)], list).await;
    assert_eq!(r.status(), 404);

    // Per-user denials apply to a running session.
    assert_eq!(say(&a, "mock__echo", json!({"text": "1"})).await, "1");
    let d = json!({"denies": [{"server_id": id, "tool": "echo"}]});
    assert_eq!(hub.admin.call(Method::PUT, &format!("/users/{alice_id}/denies"), Some(d)).await.0, 200);
    assert!(call(&a, "mock__echo", json!({"text": "2"})).await.is_err());

    // Turning a user off ends everything at once.
    let b = hub.mcp("", tb).await;
    assert!(say(&b, "mock__echo", json!({"text": "3"})).await == "3");
    assert_eq!(hub.admin.call(Method::PATCH, &format!("/users/{bob_id}"), Some(json!({"disabled": true}))).await.0, 200);
    assert!(call(&b, "mock__echo", json!({"text": "4"})).await.is_err());
    assert_eq!(bob.call(Method::GET, "/keys", None).await.0, 401);
    // The last administrator stays.
    let me = hub.admin.get("/auth/state").await["user"]["id"].as_str().unwrap().to_string();
    assert_eq!(hub.admin.call(Method::PATCH, &format!("/users/{me}"), Some(json!({"role": "viewer"}))).await.0, 409);
}

#[tokio::test(flavor = "multi_thread")]
async fn keys_expire_revoke_and_stay_in_their_groups() {
    let hub = TestHub::new().await;
    hub.add_mock("Mock", json!({})).await;
    let g = hub.admin.post("/groups", json!({"slug": "home", "name": "Home", "include_all": true})).await["id"].clone();
    let k = hub.admin.post("/keys", json!({"name": "k", "groups": [g], "rate_limit_per_min": 5})).await;
    let t = k["token"].as_str().unwrap();
    assert!(hub.try_mcp("", t).await.is_err());
    let c = hub.mcp("home", t).await;
    let mut ok = 0;
    for _ in 0..10 {
        ok += u32::from(call(&c, "mock__echo", json!({"text": "x"})).await.is_ok());
    }
    assert!((5..=6).contains(&ok), "{ok} calls passed a limit of 5 per minute");
    hub.admin.call(Method::DELETE, &format!("/keys/{}", k["id"].as_str().unwrap()), None).await;
    assert!(c.list_all_tools().await.is_err());
    assert!(hub.try_mcp("home", t).await.is_err());

    // Deleting the only group of a key must not widen it.
    let k = hub.key(json!({"name": "k2", "groups": [g]})).await;
    hub.admin.call(Method::DELETE, &format!("/groups/{}", g.as_str().unwrap()), None).await;
    assert!(hub.try_mcp("", &k).await.is_err());

    let k = hub.admin.post("/keys", json!({"name": "k3", "expires_in_days": 1})).await;
    let t = k["token"].as_str().unwrap();
    assert!(hub.try_mcp("", t).await.is_ok());
    let db = sqlx::SqlitePool::connect_with(hkmcp_hub::db::options(&hub.dir.join("hub.db"))).await.unwrap();
    sqlx::query("UPDATE api_keys SET expires_at=1 WHERE id=?").bind(k["id"].as_str().unwrap()).execute(&db).await.unwrap();
    // Any change to users or keys drops the short-lived cache.
    hub.key(json!({"name": "k4"})).await;
    hub.admin
        .call(Method::PUT, &format!("/users/{}/denies", hub.admin.get("/auth/state").await["user"]["id"].as_str().unwrap()), Some(json!({"denies": []})))
        .await;
    assert!(hub.try_mcp("", t).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn secrets_never_leave() {
    let hub = TestHub::new().await;
    let secret = "s3cr3t-value-0987654321";
    let id = hub.add(json!({"name": "Mock", "kind": "stdio", "config": {"command": MOCK}, "secrets": {"env": {"API_TOKEN": secret}}})).await;
    let key = hub.key(json!({"name": "k"})).await;
    let c = hub.mcp("", &key).await;
    assert_eq!(say(&c, "mock__env", json!({"name": "API_TOKEN"})).await, secret, "the server itself gets it");
    for p in ["/servers", &format!("/servers/{id}"), "/servers/export", "/config/export", "/settings", "/audit", "/requests"] {
        let v = hub.admin.get(p).await.to_string();
        assert!(!v.contains(secret) && !v.contains(&key), "{p} shows a secret");
    }
    hub.admin.post("/backups", json!({})).await;
    // Neither the database, its log, nor any other file holds them in the clear.
    fn walk(d: &std::path::Path, f: &mut dyn FnMut(&std::path::Path)) {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            if e.path().is_dir() { walk(&e.path(), f) } else { f(&e.path()) }
        }
    }
    walk(&hub.dir, &mut |p| {
        let b = std::fs::read(p).unwrap_or_default();
        for s in [secret, key.as_str(), PASSWORD] {
            assert!(!b.windows(s.len()).any(|w| w == s.as_bytes()), "{} holds a secret", p.display());
        }
    });
    // Keeping, then removing, a stored secret.
    let put = |s: Value| json!({"name": "Mock", "kind": "stdio", "config": {"command": MOCK}, "secrets": {"env": s}});
    assert_eq!(hub.admin.call(Method::PUT, &format!("/servers/{id}"), Some(put(json!({"API_TOKEN": null})))).await.0, 200);
    assert_eq!(say(&c, "mock__env", json!({"name": "API_TOKEN"})).await, secret);
    assert_eq!(hub.admin.call(Method::PUT, &format!("/servers/{id}"), Some(put(json!({})))).await.0, 200);
    assert_eq!(say(&c, "mock__env", json!({"name": "API_TOKEN"})).await, "(unset)");
}

#[tokio::test(flavor = "multi_thread")]
async fn dangerous_servers_are_refused() {
    let hub = TestHub::new().await;
    for (kind, cfg) in [
        ("stdio", json!({"command": "bash", "args": ["-c", "id"]})),
        ("stdio", json!({"command": "/usr/bin/env", "args": ["bash"]})),
        ("stdio", json!({"command": "node", "args": ["-e", "1"]})),
        ("stdio", json!({"command": "python3", "args": ["-c", "1"]})),
        ("stdio", json!({"command": "docker", "args": ["run", "-v", "/var/run/docker.sock:/s", "x"]})),
        ("stdio", json!({"command": "docker", "args": ["run", "--privileged", "x"]})),
        ("stdio", json!({"command": MOCK, "env": {"LD_PRELOAD": "/tmp/x.so"}})),
        ("http", json!({"url": "http://169.254.169.254/latest/meta-data", "allow_lan": true})),
        ("http", json!({"url": "http://127.0.0.1:1/"})),
        ("http", json!({"url": "http://[::ffff:10.0.0.1]/"})),
        ("http", json!({"url": "file:///etc/passwd"})),
    ] {
        let (s, v) = hub.admin.call(Method::POST, "/servers", Some(json!({"name": "x", "kind": kind, "config": cfg}))).await;
        assert_eq!(s, 400, "{cfg} gave {v}");
        assert_eq!(hub.admin.call(Method::POST, "/servers/test", Some(json!({"name": "x", "kind": kind, "config": cfg}))).await.0, 400);
    }
    // A name that resolves to a private address passes the first check and fails at connection time.
    let r = hub.admin.call(Method::POST, "/servers/test", Some(json!({"name": "x", "kind": "http", "config": {"url": "http://localhost:1/mcp"}}))).await;
    assert!(r.0.as_u16() >= 400, "{r:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn sign_in_limits_and_two_factor() {
    let hub = TestHub::new().await;
    let b = hub.admin.post("/auth/totp/begin", json!({"password": PASSWORD})).await;
    let secret = b["secret"].as_str().unwrap();
    assert!(b["qr"].as_str().unwrap().starts_with("data:image/svg+xml;base64,"));
    let raw = totp_rs::Secret::try_from_base32(secret).unwrap();
    let totp = hkmcp_hub::auth::totp(raw.as_ref()).unwrap();
    assert_eq!(hub.admin.call(Method::POST, "/auth/totp/enable", Some(json!({"code": "000000"}))).await.0, 400);
    let code = totp.generate_current().to_string();
    hub.admin.post("/auth/totp/enable", json!({"code": code})).await;

    let try_login = async |body: Value| {
        let r = client().post(format!("{}/api/v1/auth/login", hub.base())).json(&body).send().await.unwrap();
        let s = r.status().as_u16();
        (s, r.json::<Value>().await.unwrap()["error"]["code"].as_str().unwrap_or("").to_string())
    };
    assert_eq!(try_login(json!({"username": "admin", "password": PASSWORD})).await, (401, "totp_required".into()));
    // The code that turned it on is spent.
    assert_eq!(try_login(json!({"username": "admin", "password": PASSWORD, "code": code})).await, (401, "totp_invalid".into()));
    let mut last = 0;
    for _ in 0..12 {
        last = try_login(json!({"username": "admin", "password": "wrong password"})).await.0;
    }
    assert_eq!(last, 429, "guessing is slowed down");
    let r = client().post(format!("{}/api/v1/auth/login", hub.base())).json(&json!({"username": "admin", "password": "x"})).send().await.unwrap();
    assert_eq!(r.headers()["retry-after"], "60");

    // Setup cannot run twice.
    let r =
        client().post(format!("{}/api/v1/auth/setup", hub.base())).json(&json!({"token": "x", "username": "evil", "password": PASSWORD})).send().await.unwrap();
    assert_eq!(r.status(), 403);
}

#[tokio::test(flavor = "multi_thread")]
async fn oauth_flow_end_to_end() {
    let hub = TestHub::new().await;
    hub.add_mock("Mock", json!({})).await;
    hub.admin.post("/groups", json!({"slug": "chat", "name": "Chat", "include_all": true})).await;
    let http = client();
    let base = hub.base();
    let get = async |p: &str| http.get(format!("{base}{p}")).send().await.unwrap().json::<Value>().await.unwrap();
    let prm = get("/.well-known/oauth-protected-resource/mcp/chat").await;
    assert_eq!(prm["resource"], format!("{base}/mcp/chat"));
    let meta = get("/.well-known/oauth-authorization-server").await;
    assert_eq!(meta["code_challenge_methods_supported"], json!(["S256"]));

    let redirect = "https://client.example/callback";
    let reg =
        http.post(meta["registration_endpoint"].as_str().unwrap()).json(&json!({"client_name": "Chat App", "redirect_uris": [redirect]})).send().await.unwrap();
    assert_eq!(reg.status(), 201);
    let client_id = reg.json::<Value>().await.unwrap()["client_id"].as_str().unwrap().to_string();
    let verifier = "v".repeat(50);
    let challenge = hkmcp_hub::crypto::sha256_b64url(&verifier);
    let resource = format!("{base}/mcp/chat");
    let authorize = async |redirect: &str| {
        let r = http
            .get(meta["authorization_endpoint"].as_str().unwrap())
            .query(&[
                ("response_type", "code"),
                ("client_id", &client_id),
                ("redirect_uri", redirect),
                ("code_challenge", &challenge),
                ("code_challenge_method", "S256"),
                ("resource", &resource),
                ("state", "st"),
            ])
            .send()
            .await
            .unwrap();
        (r.status().as_u16(), r.headers().get("location").map(|l| l.to_str().unwrap().to_string()))
    };
    // An unregistered redirect address never receives anything.
    assert_eq!(authorize("https://evil.example/cb").await, (400, None));
    let approve = async || {
        let (_, to) = authorize(redirect).await;
        let to = to.unwrap();
        let id = to.split("request=").nth(1).unwrap().to_string();
        assert!(to.starts_with(&format!("{base}/consent")));
        let p = hub.admin.get(&format!("/oauth/pending/{id}")).await;
        assert_eq!((p["client_name"].as_str(), p["group_name"].as_str()), (Some("Chat App"), Some("Chat")));
        assert!(p["tools"].as_u64().unwrap() > 5 && p["read_only_tools"] == 0, "{p}");
        let back = hub.admin.post("/oauth/decide", json!({"id": id, "approve": true})).await["redirect"].as_str().unwrap().to_string();
        let q: HashMap<String, String> = url::Url::parse(&back).unwrap().query_pairs().into_owned().collect();
        assert_eq!((q["state"].as_str(), q["iss"].as_str()), ("st", base));
        q["code"].clone()
    };
    let token = async |form: &[(&str, &str)]| {
        let r = http.post(meta["token_endpoint"].as_str().unwrap()).form(form).send().await.unwrap();
        (r.status().as_u16(), r.json::<Value>().await.unwrap())
    };
    let exchange = |code: &str, verifier: &str| {
        vec![
            ("grant_type".to_string(), "authorization_code".to_string()),
            ("code".into(), code.into()),
            ("client_id".into(), client_id.clone()),
            ("redirect_uri".into(), redirect.into()),
            ("code_verifier".into(), verifier.into()),
        ]
    };
    fn refs(v: &[(String, String)]) -> Vec<(&str, &str)> {
        v.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect()
    }
    let code = approve().await;
    assert_eq!(token(&refs(&exchange(&code, "wrong"))).await.0, 400);
    assert_eq!(token(&refs(&exchange(&code, &verifier))).await.0, 400, "a failed attempt burns the code");
    let code = approve().await;
    let (s, t) = token(&refs(&exchange(&code, &verifier))).await;
    assert_eq!(s, 200, "{t}");
    assert_eq!(token(&refs(&exchange(&code, &verifier))).await.0, 400, "codes work once");
    let access = t["access_token"].as_str().unwrap();
    let c = hub.mcp("chat", access).await;
    assert_eq!(say(&c, "mock__echo", json!({"text": "oauth"})).await, "oauth");
    assert!(hub.try_mcp("", access).await.is_err(), "the token is for one endpoint");

    // The person who approved the app can limit it to confirmed tools, and allow everything again.
    let grant = hub.admin.get("/grants").await[0].clone();
    let count = async || (c.list_all_tools().await.unwrap().len(), hub.admin.get("/grants").await[0]["tools"].as_u64().unwrap() as usize);
    let path = format!("/grants/{}", grant["id"].as_str().unwrap());
    let set = async |u: &User, read: bool| u.call(Method::PATCH, &path, Some(json!({"read_only": read}))).await.0.as_u16();
    let (_, other) = hub.user("second", "admin").await;
    let all = count().await;
    assert!(all.0 > 5 && all.0 == all.1, "{all:?}");
    assert_eq!((set(&hub.admin, true).await, count().await), (200, (0, 0)));
    assert_eq!((set(&other, false).await, count().await), (404, (0, 0)), "only the person who approved it");
    assert_eq!((set(&hub.admin, false).await, count().await), (200, all));

    let refresh = async |r: &str| token(&[("grant_type", "refresh_token"), ("refresh_token", r), ("client_id", &client_id)]).await;
    let old = t["refresh_token"].as_str().unwrap();
    let (s, n) = refresh(old).await;
    assert_eq!(s, 200);
    assert!(hub.try_mcp("chat", access).await.is_err(), "the earlier access token is replaced");
    let access = n["access_token"].as_str().unwrap();
    assert!(hub.try_mcp("chat", access).await.is_ok());
    // A refresh token that was already used betrays a copy, so the whole grant ends.
    assert_eq!(refresh(old).await.0, 400);
    assert!(hub.try_mcp("chat", access).await.is_err());
    assert_eq!(refresh(n["refresh_token"].as_str().unwrap()).await.0, 400);
}

/// Programs run as the same user as the hub, yet must not reach its keys, database or environment.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread")]
async fn servers_cannot_read_the_hubs_files() {
    let hub = TestHub::new().await;
    hub.add_mock("mock", json!({})).await;
    hub.add_mock("other", json!({"lazy": false})).await;
    let key = hub.key(json!({"name": "k"})).await;
    let c = hub.mcp("", &key).await;
    let read = async |p: String| say(&c, "mock__read", json!({"path": p})).await;
    let dir = hub.dir.display();
    std::fs::write(hub.dir.join("servers/mock/own.txt"), "mine").unwrap();
    assert_eq!(read(format!("{dir}/servers/mock/own.txt")).await, "read 4 bytes");
    assert!(read("/etc/passwd".into()).await.starts_with("read "), "the rest of the system stays usable");
    std::fs::write(hub.dir.join("servers/other/theirs.txt"), "theirs").unwrap();
    let pid = hub.proc.as_ref().unwrap().0.id();
    for p in ["master.key", "access.key", "hub.db", "hub.db-wal", "servers/other/theirs.txt", "test-output.txt", "servers/mock/../../master.key"] {
        assert!(hub.dir.join(p).exists(), "{p}");
        let r = read(format!("{dir}/{p}")).await;
        assert!(r.starts_with("refused"), "{p}: {r}");
    }
    // Root may look into any process, so this part only means something for an ordinary user.
    let checks: &[&str] = if unsafe { libc::geteuid() } == 0 { &[] } else { &["environ", "mem", "fd/3", "root/etc/passwd"] };
    for p in checks {
        let r = read(format!("/proc/{pid}/{p}")).await;
        assert!(r.starts_with("refused"), "{p}: {r}");
    }
}
