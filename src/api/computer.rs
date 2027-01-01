//! The Computer Use Manager: computers, their live view, workflows and the agent's files.
use super::*;
use crate::{
    computer::{Computers, SERVER_ID, downloads, link, rules::Rules, tools, workflows},
    native::{Caller, From},
};
use axum::{
    extract::{
        Path,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::HeaderValue,
};
use futures::SinkExt;
use hkcua_protocol::{Hand, MAX_MESSAGE, PAIR_SCHEME, Picture, Profile, ToAgent};
use serde::Deserialize;
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;

pub fn routes(a: &mut Api) {
    a.tag = "computers";
    a.get("/computers", VIEWER, "Windows computers with the computer use agent, and their state", list);
    a.get("/computers/agent", OPEN, "Where agents connect, as a WebSocket. Needs the token of a computer or a pairing code", agent);
    a.post::<(), _, _>("/computers/pairing", ADMIN, "computer.pairing_code", "Make a code that adds one computer", pairing);
    a.write::<Change, _, _>(Method::PATCH, "/computers/{id}", ADMIN, "computer.edit", "Change the name or the rules of a computer, or turn it off", change);
    a.post::<(), _, _>("/computers/{id}/revoke", ADMIN, "computer.revoke", "Take a computer's access away. It has to be paired again", revoke);
    a.delete("/computers/{id}", ADMIN, "computer.delete", "Remove a computer and take its access away", remove);
    a.post::<Control, _, _>(
        "/computers/{id}/control",
        OPERATOR,
        "computer.control",
        "Pause, resume, stop, lock or unlock a computer, or sign an account in on it",
        control,
    );
    a.post::<(), _, _>("/computers/stop", OPERATOR, "computer.stop_all", "Stop the work on all computers at once", stop_all);
    a.post::<Run, _, _>("/computers/{id}/execute", ADMIN, "computer.execute", "Run actions on a computer", execute);
    a.post::<(), _, _>("/computers/{id}/update", ADMIN, "computer.update", "Send the signed agent of this hub to a computer", update);
    a.get("/computers/{id}/performance", VIEWER, "Measured times of the last requests", performance);
    a.get("/computers/{id}/screen", OPERATOR, "Live view and manual control, as a WebSocket", screen);
    a.get("/computers/workflows", OPERATOR, "Saved workflows", flows);
    a.post::<Flow, _, _>("/computers/workflows", ADMIN, "computer.workflow.save", "Save a workflow. An id changes that one", save_flow);
    a.delete("/computers/workflows/{id}", ADMIN, "computer.workflow.delete", "Delete a workflow", delete_flow);
    a.get("/computers/downloads", VIEWER, "The agent's files in this hub", files);
    a.get("/computers/downloads/{file}", VIEWER, "Download a file of the agent", file);
}

fn all(c: &Ctx) -> &Arc<Computers> {
    &c.hub.gateway.shared.computers
}
fn person(c: &Ctx) -> Caller {
    Caller {
        from: From::Admin,
        user_id: c.user.user_id.clone(),
        user: c.user.username.clone(),
        client_id: format!("user:{}", c.user.user_id),
        client: "Dashboard".into(),
        confirmed: true,
    }
}
async fn known(c: &Ctx, id: &str) -> ApiResult<crate::computer::Computer> {
    all(c).get(id).await?.ok_or_else(|| ApiError::not_found("Computer"))
}

async fn list(c: Ctx) -> ApiResult<Json<Value>> {
    let a = all(&c);
    let computers: Vec<Value> = a
        .all()
        .await?
        .iter()
        .map(|x| {
            let l = a.link(&x.id);
            let mut v = json!(x);
            v["online"] = json!(l.is_some());
            if let Some(l) = l {
                v["info"] = json!(**l.info.load());
                v["status"] = json!(**l.status.load());
                v["latency_ms"] = json!(l.latency_ms());
                v["connected_at"] = json!(l.since);
                v["address"] = json!(l.ip);
                v["manual_by"] = json!(l.manual_by());
                v["newer"] = json!(downloads::version().filter(|n| tools::newer(n, &l.info.load().agent_version)));
            }
            if let Some(s) = a.service(&x.id) {
                let i = s.info.load();
                v["service"] = json!({"version": i.agent_version, "updates": i.updates});
                if c.user.role >= Role::Operator {
                    v["service"]["accounts"] = json!(i.accounts);
                }
                if let Some(n) = downloads::version().filter(|n| tools::newer(n, &i.agent_version)) {
                    v["newer"] = json!(n);
                }
            }
            if c.user.role < Role::Operator {
                // Titles can hold what somebody is working on.
                v["status"]["title"] = json!("");
                v["address"] = Value::Null;
            }
            v
        })
        .collect();
    let on = c.hub.gateway.server(SERVER_ID).is_some_and(|s| s.up.def.enabled);
    Ok(Json(
        json!({"enabled": on, "computers": computers, "actions": hkcua_protocol::Action::NAMES, "agent_version": downloads::version(), "signed": downloads::signed()}),
    ))
}

async fn pairing(c: Ctx) -> ApiResult<Json<Value>> {
    if !all(&c).on() {
        return Err(ApiError::conflict("Turn the Computer Use Manager on first"));
    }
    let n = c.hub.settings.load().network.clone();
    let url = c.info.url_for(&n, false);
    let (code, until) = all(&c).new_code(&c.user.username);
    // The agent only talks over https. A certificate of the hub's own is compared by its fingerprint.
    let fingerprint = (n.tls == crate::settings::Tls::SelfSigned).then(|| crate::net::tls::info(&c.hub.data_dir, n.tls)).flatten().map(|i| i.sha256);
    Ok(Json(json!({"code": code, "expires_at": until, "url": url, "secure": url.starts_with("https://"), "fingerprint": fingerprint})))
}

#[derive(Deserialize, JsonSchema)]
struct Change {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    enabled: Option<bool>,
    /// Whether AI apps may know about it and use it.
    #[serde(default)]
    mcp_enabled: Option<bool>,
    /// All rules of the computer, as the list shows them.
    #[serde(default)]
    rules: Option<Value>,
}
async fn change(c: Ctx, Path(id): Path<String>, Body(b): Body<Change>) -> ApiResult<Response> {
    let old = known(&c, &id).await?;
    let name = b.name.map(|n| n.trim().to_string());
    if name.as_ref().is_some_and(|n| n.is_empty() || n.chars().count() > 60 || n.chars().any(char::is_control)) {
        return Err(ApiError::bad("The name must have 1 to 60 characters"));
    }
    let rules = match b.rules {
        Some(r) => {
            let mut r: Rules = serde_json::from_value(r).map_err(|e| ApiError::bad(format!("Rules: {e}")))?;
            r.validate().map_err(|e| ApiError::bad(e.to_string()))?;
            Some(r)
        }
        None => None,
    };
    all(&c).change(&id, name.as_deref(), b.enabled, rules.as_ref()).await?;
    if let Some(on) = b.mcp_enabled.filter(|on| *on != old.mcp_enabled) {
        crate::devices::set(&c.hub.gateway, &[id], on).await?;
    }
    let mut said = vec![old.name];
    said.extend(b.mcp_enabled.filter(|on| *on != old.mcp_enabled).map(|on| if on { "AI access on".into() } else { "AI access off".into() }));
    said.extend(name.map(|n| format!("name: {n}")));
    said.extend(b.enabled.map(|e| if e { "on".into() } else { "off".into() }));
    said.extend(rules.filter(|r| *r != old.rules).map(|r| json!(r).to_string()));
    Ok(audited(said.join(", "), json!({"ok": true})))
}
async fn revoke(c: Ctx, Path(id): Path<String>) -> ApiResult<Response> {
    let x = known(&c, &id).await?;
    all(&c).revoke(&id, false).await?;
    Ok(audited(x.name, json!({"ok": true})))
}
async fn remove(c: Ctx, Path(id): Path<String>) -> ApiResult<Response> {
    let x = known(&c, &id).await?;
    all(&c).revoke(&id, true).await?;
    Ok(audited(x.name, json!({"ok": true})))
}

#[derive(Deserialize, JsonSchema)]
struct Control {
    /// pause, resume, stop, lock, unlock or sign_in
    action: String,
    /// For sign_in: the name of an account that is set up at the computer. Not needed when there is only one.
    #[serde(default)]
    account: Option<String>,
}
async fn control(c: Ctx, Path(id): Path<String>, Body(b): Body<Control>) -> ApiResult<Response> {
    let ct = c.hub.stop.child_token();
    let _end = ct.clone().drop_guard();
    let v = all(&c).control(&person(&c), &id, &b.action, b.account.as_deref(), &ct).await?;
    Ok(audited([Some(b.action), b.account].into_iter().flatten().collect::<Vec<_>>().join(" "), v))
}
async fn stop_all(c: Ctx) -> ApiResult<Json<Value>> {
    Ok(Json(all(&c).stop_work(&person(&c), None, None).await?))
}

#[derive(Deserialize, JsonSchema)]
struct Run {
    /// Actions as computer_execute takes them.
    #[serde(default)]
    actions: Option<Value>,
    /// Or the name of a saved workflow.
    #[serde(default)]
    workflow: Option<String>,
    #[serde(default)]
    inputs: Map<String, Value>,
}
async fn execute(c: Ctx, Path(id): Path<String>, Body(b): Body<Run>) -> ApiResult<Json<Value>> {
    let r = match (b.workflow, b.actions) {
        (Some(w), None) => all(&c).workflow(&w, &b.inputs).await?,
        (None, Some(a)) => tools::request(json!({"actions": a}))?,
        _ => return Err(ApiError::bad("Give either actions or a workflow")),
    };
    // Ends with the request: a browser that leaves stops the work.
    let ct = c.hub.stop.child_token();
    let _end = ct.clone().drop_guard();
    let (id, mut o) = all(&c).execute(&person(&c), &id, r, "computer_execute", None, &ct, None).await?;
    o.images.clear();
    let mut v = json!(o);
    v["id"] = json!(id);
    Ok(Json(v))
}
async fn update(c: Ctx, Path(id): Path<String>) -> ApiResult<Response> {
    let x = known(&c, &id).await?;
    let (l, s) = (all(&c).link(&id), all(&c).service(&id));
    let first = l.as_ref().or(s.as_ref()).ok_or_else(|| ApiError::conflict("The computer is not connected"))?;
    if !first.info.load().updates {
        return Err(ApiError::conflict(
            "The agent on this computer was built without a signing key, so it cannot update itself. Download the new one and run it there",
        ));
    }
    let all = downloads::update().ok_or_else(|| ApiError::conflict("This hub has no signed agent. Download the new one and run it on the computer"))?;
    // An agent that the service started is a part of it. The service replaces both.
    let own = l.as_ref().filter(|l| s.is_none() || !l.info.load().features.iter().any(|f| f == "of_service"));
    for l in own.into_iter().chain(&s).filter(|l| downloads::version().is_some_and(|n| tools::newer(&n, &l.info.load().agent_version))) {
        all.iter().cloned().for_each(|m| l.send(m));
    }
    Ok(audited(x.name, json!({"ok": true})))
}

/// Middle and slow values of a list, in milliseconds.
fn spread(mut v: Vec<f64>) -> Value {
    if v.is_empty() {
        return Value::Null;
    }
    v.sort_by(f64::total_cmp);
    let at = |p: f64| (v[((v.len() - 1) as f64 * p).round() as usize] * 100.0).round() / 100.0;
    json!({"n": v.len(), "p50": at(0.5), "p95": at(0.95), "max": at(1.0)})
}
async fn performance(c: Ctx, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    known(&c, &id).await?;
    let m = all(&c).measures(&id);
    let ms = |us: u64| us as f64 / 1000.0;
    let each =
        |f: &dyn Fn(&hkcua_protocol::Times) -> (u64, u64)| spread(m.iter().map(|x| f(&x.times)).filter(|x| x.1 > 0).map(|(t, n)| ms(t) / n as f64).collect());
    let work = || m.iter().filter(|x| x.what == "execute");
    Ok(Json(json!({
        "latency_ms": all(&c).link(&id).and_then(|l| l.latency_ms()),
        "input": each(&|t| (t.input, t.inputs.into())),
        "find": each(&|t| (t.find, t.finds.into())),
        "find_cached": each(&|t| (t.cached, t.cached_finds.into())),
        "capture": each(&|t| (t.capture, u64::from(t.capture > 0))),
        "encode": each(&|t| (t.encode, u64::from(t.encode > 0))),
        "execution": spread(work().map(|x| ms(x.times.total)).collect()),
        "waiting": spread(work().map(|x| ms(x.times.wait)).collect()),
        // What the network and the hub added.
        "around": spread(work().map(|x| ms(x.hub_us.saturating_sub(x.times.total))).collect()),
        "recent": m.iter().rev().take(50).collect::<Vec<_>>(),
    })))
}

// ---- workflows ----

async fn flows(c: Ctx) -> ApiResult<Json<Value>> {
    Ok(Json(json!(workflows::list(&c.hub.db).await?)))
}
#[derive(Deserialize, JsonSchema)]
struct Flow {
    #[serde(default)]
    id: Option<String>,
    name: String,
    #[serde(default)]
    description: String,
    actions: Value,
}
async fn save_flow(c: Ctx, Body(b): Body<Flow>) -> ApiResult<Response> {
    workflows::check(&b.name, &b.description, &b.actions)?;
    if b.id.is_none() && workflows::get(&c.hub.db, &b.name).await?.is_some() {
        return Err(ApiError::conflict("That name is already in use"));
    }
    let id = workflows::save(&c.hub.db, b.id.as_deref(), &b.name, &b.description, &b.actions, &c.user.username).await?;
    all(&c).changed();
    Ok(audited(b.name, json!({"id": id})))
}
async fn delete_flow(c: Ctx, Path(id): Path<String>) -> ApiResult<Response> {
    let w = workflows::get(&c.hub.db, &id).await?.ok_or_else(|| ApiError::not_found("Workflow"))?;
    workflows::delete(&c.hub.db, &w.id).await?;
    all(&c).changed();
    Ok(audited(w.name, json!({"ok": true})))
}

// ---- the agent's files ----

async fn files(_: Ctx) -> Json<Value> {
    Json(
        json!({"version": downloads::version(), "signed": downloads::signed(), "files": downloads::list(), "releases": format!("{}/releases", crate::update::REPOSITORY)}),
    )
}
async fn file(_: Ctx, Path(name): Path<String>) -> ApiResult<Response> {
    let data = downloads::get(&name).ok_or_else(|| ApiError::not_found("File"))?;
    let mut r = data.into_response();
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/octet-stream"));
    // One of the hub's own fixed names.
    h.insert(header::CONTENT_DISPOSITION, HeaderValue::from_str(&format!("attachment; filename=\"{name}\"")).map_err(ApiError::internal)?);
    Ok(r)
}

// ---- the agent's connection ----

async fn agent(
    axum::extract::State(hub): axum::extract::State<Arc<Hub>>,
    axum::Extension(info): axum::Extension<ClientInfo>,
    h: HeaderMap,
    up: WebSocketUpgrade,
) -> ApiResult<Response> {
    let a = hub.gateway.shared.computers.clone();
    if !a.on() {
        return Err(ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "disabled", "The Computer Use Manager of this hub is turned off"));
    }
    // Tokens and codes must not cross a network in the open. This computer itself is fine.
    if !info.https && !info.ip.is_loopback() {
        return Err(ApiError::new(StatusCode::UPGRADE_REQUIRED, "https_needed", "Connect with https"));
    }
    let sent = h.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.split_once(' '));
    let refused = || ApiError::unauthorized("This computer is not paired with the hub, or its access was taken away");
    let guess = |n| hub.auth.allow_attempt(&format!("agent:{}", info.ip), n);
    let proof = match sent {
        Some((k, code)) if k == PAIR_SCHEME => {
            if !guess(10) {
                return Err(ApiError::new(StatusCode::TOO_MANY_REQUESTS, "slow_down", "Too many codes were tried. Wait a minute"));
            }
            link::Proof::Pair(code.to_string())
        }
        Some((k, t)) if k.eq_ignore_ascii_case("bearer") => {
            let (id, token) = t.split_once('.').ok_or_else(refused)?;
            match a.known(id, token).await {
                Some(c) => link::Proof::Known(c),
                None if guess(60) => return Err(refused()),
                None => return Err(ApiError::new(StatusCode::TOO_MANY_REQUESTS, "slow_down", "Too many attempts. Wait a minute")),
            }
        }
        _ => return Err(refused()),
    };
    let ip = info.ip.to_string();
    Ok(up.max_message_size(MAX_MESSAGE).max_frame_size(MAX_MESSAGE).on_upgrade(move |s| link::serve(a, s, proof, ip)))
}

// ---- live view ----

#[derive(Deserialize)]
struct First {
    csrf: String,
}
#[derive(Deserialize)]
#[serde(default)]
#[derive(Default)]
struct Order {
    hands: Vec<Hand>,
    shown: Option<u64>,
    monitor: Option<u32>,
    profile: Option<Profile>,
    picture: Option<Picture>,
    manual: Option<bool>,
}
async fn screen(c: Ctx, Path(id): Path<String>, up: WebSocketUpgrade) -> ApiResult<Response> {
    let x = known(&c, &id).await?;
    let l = all(&c).link(&id).ok_or_else(|| ApiError::conflict("The computer is not connected"))?;
    if !x.rules.permissions.and(l.info.load().permissions).view {
        return Err(ApiError::forbidden("Looking at the screen is not allowed on this computer"));
    }
    Ok(up.max_message_size(1 << 20).on_upgrade(move |s| async move { show(c, x, l, s).await }))
}
async fn show(c: Ctx, x: crate::computer::Computer, l: Arc<link::Link>, mut s: WebSocket) {
    let first = tokio::time::timeout(Duration::from_secs(10), s.recv()).await;
    let Ok(Some(Ok(Message::Text(m)))) = first else { return };
    // Proves that the hub's own page opened the socket: browsers let any page do that.
    if !serde_json::from_str::<First>(&m).is_ok_and(|f| crypto::ct_eq(&f.csrf, &c.user.csrf)) {
        return;
    }
    let a = all(&c).clone();
    let who = person(&c);
    a.note(&x, &who, "computer_live_view", &json!({}), Duration::ZERO, "", None).await;
    let mut w = l.watch();
    let end = signed_out(c.hub.clone(), c.user.id_hash.clone());
    tokio::pin!(end);
    let mut whole = false;
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    let mut told = String::new();
    loop {
        let m = tokio::select! {
            f = w.frames.recv() => match f {
                // A browser starts with a whole picture.
                Ok(f) if whole || f.whole => {
                    whole = true;
                    Message::Binary(f.bytes.clone())
                }
                Ok(f) => {
                    l.send(ToAgent::Shown { seq: f.seq });
                    continue;
                }
                Err(RecvError::Lagged(_)) => {
                    whole = false;
                    l.send(ToAgent::Whole);
                    continue;
                }
                Err(RecvError::Closed) => break,
            },
            _ = tick.tick() => {
                let now = json!({"status": **l.status.load(), "latency_ms": l.latency_ms(), "manual": l.has_hands(w.id), "manual_by": l.manual_by(), "monitors": l.info.load().monitors}).to_string();
                if now == told {
                    continue;
                }
                told.clone_from(&now);
                Message::Text(now.into())
            }
            m = s.recv() => {
                match m {
                    Some(Ok(Message::Text(m))) => {
                        let Ok(o) = serde_json::from_str::<Order>(&m) else { break };
                        if let Some(seq) = o.shown {
                            l.send(ToAgent::Shown { seq });
                        }
                        if o.monitor.is_some() || o.profile.is_some() {
                            let p = o.profile.map(|p| if p == Profile::Custom { o.picture.unwrap_or(x.rules.picture) } else { p.picture() });
                            whole = false;
                            l.show(o.monitor, p);
                        }
                        if let Some(on) = o.manual {
                            let allowed = a.get(&x.id).await.ok().flatten().is_some_and(|x| x.rules.permissions.and(l.info.load().permissions).input);
                            let has = l.has_hands(w.id);
                            if (!on || allowed) && has != l.set_manual(w.id, on.then_some(&c.user.username)) {
                                a.note(&x, &who, if on { "computer_manual_start" } else { "computer_manual_end" }, &json!({}), Duration::ZERO, "", None).await;
                            }
                            tick.reset_immediately();
                        }
                        if !o.hands.is_empty() && l.has_hands(w.id) {
                            l.send(ToAgent::Hands { events: o.hands });
                        }
                    }
                    Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                    _ => {}
                }
                continue;
            }
            () = &mut end => break,
            () = l.closed.cancelled() => break,
        };
        if !matches!(tokio::time::timeout(Duration::from_secs(20), s.send(m)).await, Ok(Ok(()))) {
            return;
        }
    }
    let _ = tokio::time::timeout(Duration::from_secs(5), s.close()).await;
}
