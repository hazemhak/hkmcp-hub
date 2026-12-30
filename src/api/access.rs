//! Secure Access in the dashboard: Tailscale and Cloudflare Tunnel on the hub's own computer.
use super::*;
use crate::access::{
    self, Access, Action, Op, Prefs, Program, Unit,
    cloudflare::{self, Address, Cf},
    tailscale::{self, Api as Tailnet, DeviceChange, Dns, Key, NewKey, UserChange},
};
use axum::extract::{Path, Query};
use serde::Deserialize;
use std::time::Duration;

pub fn routes(a: &mut Api) {
    a.tag = "access";
    a.get("/access/job", ADMIN, "The installation that runs, or the last one", job);
    a.post::<Install, _, _>("/access/install", ADMIN, "access.install", "Install, update or uninstall Tailscale or cloudflared", install);
    a.post::<Service, _, _>("/access/service", ADMIN, "access.service", "Start, stop or restart a service", service);
    a.get("/access/log", ADMIN, "The last lines of a service's log", log);
    a.post::<UndoChoice, _, _>("/access/undo", ADMIN, "access.confirm", "Keep a risky change, or undo it now", undo);
    a.post::<Url, _, _>("/access/check", ADMIN, "", "Open an address of the hub as a visitor does", check);
    a.write::<Url, _, _>(Method::PUT, "/access/public-url", ADMIN, "access.public_url", "Make an address the hub's public address", public_url);

    a.get("/access/tailscale", ADMIN, "Tailscale on this computer, with all devices", ts);
    a.post::<Up, _, _>("/access/tailscale/up", ADMIN, "access.tailscale.up", "Connect or sign in", up);
    a.post::<(), _, _>("/access/tailscale/down", ADMIN, "access.tailscale.down", "Disconnect", down);
    a.post::<(), _, _>("/access/tailscale/logout", ADMIN, "access.tailscale.logout", "Sign this computer out", logout);
    a.get("/access/tailscale/accounts", ADMIN, "Accounts that this computer is signed in to", accounts);
    a.post::<Account, _, _>("/access/tailscale/accounts", ADMIN, "access.tailscale.account", "Switch to another account, or forget it", account);
    a.write::<Prefs, _, _>(Method::PATCH, "/access/tailscale/settings", ADMIN, "access.tailscale.change", "Change settings of this computer", set);
    a.post::<Https, _, _>("/access/tailscale/https", ADMIN, "access.tailscale.https", "Open the hub over https, privately or publicly, or stop that", https);
    a.post::<Ping, _, _>("/access/tailscale/ping", ADMIN, "", "Measure the way to a device", ping);
    a.get("/access/tailscale/netcheck", ADMIN, "Check the connection to Tailscale", netcheck);
    a.write::<Key, _, _>(Method::PUT, "/access/tailscale/key", ADMIN, "access.tailscale.key", "Store a key for the account", ts_key);
    a.delete("/access/tailscale/key", ADMIN, "access.tailscale.key_delete", "Forget the key for the account", ts_key_delete);
    a.get("/access/tailscale/devices", ADMIN, "All devices of the account", devices);
    a.post::<DeviceChange, _, _>("/access/tailscale/devices/{id}", ADMIN, "access.tailscale.device", "Change or remove a device", device);
    a.get("/access/tailscale/network", ADMIN, "Users, invitation keys, DNS and access rules of the account", network);
    a.post::<UserChange, _, _>("/access/tailscale/users/{id}", ADMIN, "access.tailscale.user", "Change or remove a user", user);
    a.post::<NewKey, _, _>("/access/tailscale/auth-keys", ADMIN, "access.tailscale.auth_key", "Make a key that lets devices join", auth_key);
    a.delete("/access/tailscale/auth-keys/{id}", ADMIN, "access.tailscale.auth_key_delete", "Delete an invitation key", auth_key_delete);
    a.write::<Dns, _, _>(Method::PUT, "/access/tailscale/dns", ADMIN, "access.tailscale.dns", "Change the DNS settings of the account", dns);
    a.write::<Rules, _, _>(Method::PUT, "/access/tailscale/rules", ADMIN, "access.tailscale.rules", "Check or save the access rules", rules);

    a.get("/access/cloudflare", ADMIN, "Cloudflare Tunnel on this computer", cf);
    a.write::<CfKey, _, _>(Method::PUT, "/access/cloudflare/key", ADMIN, "access.cloudflare.key", "Store a Cloudflare key", cf_key);
    a.delete("/access/cloudflare/key", ADMIN, "access.cloudflare.key_delete", "Forget the Cloudflare key", cf_key_delete);
    a.get("/access/cloudflare/zones", ADMIN, "Domains that the key opens", zones);
    a.post::<Setup, _, _>("/access/cloudflare/setup", ADMIN, "access.cloudflare.setup", "Make a tunnel for the hub and start it", setup);
    a.post::<TokenOnly, _, _>("/access/cloudflare/token", ADMIN, "access.cloudflare.token", "Run a tunnel that was made at Cloudflare", token);
    a.get("/access/cloudflare/addresses", ADMIN, "Addresses of the tunnel", addresses);
    a.post::<AddressChange, _, _>("/access/cloudflare/addresses", ADMIN, "access.cloudflare.address", "Add or change an address of the tunnel", address);
    a.delete("/access/cloudflare/addresses/{host}", ADMIN, "access.cloudflare.address_delete", "Remove an address from the tunnel", address_delete);
    a.post::<(), _, _>("/access/cloudflare/secret", ADMIN, "access.cloudflare.secret", "Give the tunnel a new secret", secret);
    a.post::<RemoveTunnel, _, _>("/access/cloudflare/remove", ADMIN, "access.cloudflare.remove", "Remove the tunnel", remove_tunnel);
}

type Reply = ApiResult<Response>;

fn said(e: crate::error::anyhow_lite::Error) -> ApiError {
    ApiError::conflict(e.to_string())
}
/// One change at a time, so that two windows cannot mix theirs.
async fn ask(c: &Ctx, op: Op) -> ApiResult<String> {
    let Ok(_one) = c.hub.access.one.try_lock() else { return Err(ApiError::conflict("Another change is running. Wait for it to end")) };
    c.hub.access.ask(&op, Duration::from_secs(120), |_| {}).await.map_err(said)
}
/// What both pages need to know about the hub and this visitor.
async fn common(c: &Ctx) -> Value {
    let a = &c.hub.access;
    let two_factor: bool = sqlx::query_scalar("SELECT totp_enabled FROM users WHERE id=?").bind(&c.user.user_id).fetch_one(&c.hub.db).await.unwrap_or(false);
    let s = c.hub.settings.load();
    let (job, undo, undone) = (a.job.lock().unwrap().clone(), a.undo.lock().unwrap().clone(), a.undone.lock().unwrap().clone());
    json!({
        "unsupported": access::unsupported(), "helper": a.ready(), "job": job, "undo": undo, "undone": undone,
        "two_factor": two_factor, "public_url": s.network.public_url, "address_list": !s.network.allowed_ips.is_empty(),
        "blocked": access::mounts(&c.hub).err().map(|e| e.to_string()),
        "host": c.info.host,
    })
}

async fn job(c: Ctx) -> Json<Value> {
    let j = c.hub.access.job.lock().unwrap().clone();
    Json(json!(j))
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum What {
    Install,
    Update,
    Uninstall,
}
#[derive(Deserialize, JsonSchema)]
struct Install {
    program: Program,
    what: What,
    /// Also remove its settings and the sign-in of this computer.
    #[serde(default)]
    forget: bool,
}
async fn install(c: Ctx, Body(b): Body<Install>) -> Reply {
    if let Some(u) = access::unsupported() {
        return Err(ApiError::conflict(format!("This computer cannot do that from here ({u})")));
    }
    let p = b.program;
    let (action, op) = match b.what {
        What::Install => ("install", Op::Install { program: p }),
        What::Update => ("update", Op::Update { program: p }),
        What::Uninstall => {
            if p == Program::Cloudflared && cloudflare::tunnel(&c.hub).await?.is_some() {
                return Err(ApiError::conflict("Remove the tunnel first"));
            }
            if p == Program::Tailscale
                && let Ok(s) = tailscale::state().await
                && let Some(host) = s["me"]["name"].as_str()
            {
                access::clear_public_url(&c.hub, &c.user.username, host).await.map_err(said)?;
            }
            ("uninstall", Op::Uninstall { program: p, forget: b.forget })
        }
    };
    let j = Access::start_job(&c.hub, p, action, op).map_err(said)?;
    Ok(audited(format!("{action} {}", p.name()), json!(j)))
}

#[derive(Deserialize, JsonSchema)]
struct Service {
    unit: Unit,
    action: Action,
}
async fn service(c: Ctx, Body(b): Body<Service>) -> Reply {
    ask(&c, Op::Service { unit: b.unit, action: b.action }).await?;
    Ok(audited(format!("{:?} {}", b.action, b.unit.name()).to_lowercase(), json!({"ok": true})))
}
#[derive(Deserialize)]
struct LogOf {
    unit: Unit,
}
async fn log(c: Ctx, Query(q): Query<LogOf>) -> ApiResult<Json<Value>> {
    let t = c.hub.access.ask(&Op::Log { unit: q.unit, lines: 300 }, Duration::from_secs(25), |_| {}).await.map_err(said)?;
    Ok(Json(json!({"text": crate::logs::redact(&t)})))
}

#[derive(Deserialize, JsonSchema)]
struct UndoChoice {
    id: String,
    keep: bool,
}
async fn undo(c: Ctx, Body(b): Body<UndoChoice>) -> Reply {
    let there = if b.keep { c.hub.access.keep(&b.id) } else { Access::undo_now(&c.hub, &b.id, access::AT_REQUEST).await.map_err(said)? };
    if !there {
        return Err(ApiError::conflict("The change was already undone"));
    }
    Ok(audited(if b.keep { "kept" } else { "undone" }, json!({"ok": true})))
}

#[derive(Deserialize, JsonSchema)]
struct Url {
    url: String,
}
/// Only the hub's own addresses, so this cannot be used to look at other computers.
async fn own_address(c: &Ctx, url: &str) -> ApiResult<()> {
    let bad = || ApiError::bad("That is not an address of this hub");
    let u = url::Url::parse(url).map_err(|_| bad())?;
    if u.scheme() != "https" || u.path() != "/" {
        return Err(bad());
    }
    let same = |o: &str| url::Url::parse(o).is_ok_and(|o| o.origin() == u.origin());
    let own = access::mounts(&c.hub).unwrap_or_default();
    if tailscale::serve_state(&own).await.iter().any(|p| p["hub"] == true && same(p["url"].as_str().unwrap_or(""))) {
        return Ok(());
    }
    if let Some(t) = cloudflare::tunnel(&c.hub).await?
        && u.port().is_none()
    {
        // The addresses of a tunnel that was made elsewhere are not known here.
        if !t.managed {
            return Ok(());
        }
        let list = Cf::open(&c.hub).await?.addresses(&c.hub, &t).await?;
        if list["items"].as_array().into_iter().flatten().any(|i| i["hub"] == true && i["hostname"].as_str() == u.host_str()) {
            return Ok(());
        }
    }
    Err(bad())
}
async fn check(c: Ctx, Body(b): Body<Url>) -> ApiResult<Json<Value>> {
    own_address(&c, &b.url).await?;
    let r = access::check(&b.url).await;
    Ok(Json(json!({"ok": r.is_ok(), "error": r.err().map(|e| e.to_string())})))
}
async fn public_url(c: Ctx, Body(b): Body<Url>) -> Reply {
    own_address(&c, &b.url).await?;
    let url = b.url.trim_end_matches('/');
    access::set_public_url(&c.hub, &c.user.username, url).await.map_err(said)?;
    Ok(audited(url, json!({"ok": true})))
}

// Tailscale

async fn ts(c: Ctx) -> ApiResult<Json<Value>> {
    let own = access::mounts(&c.hub).unwrap_or_default();
    let (mut v, program, state, https, key) = tokio::join!(
        common(&c),
        access::installed(Program::Tailscale, Unit::Tailscale),
        tailscale::state(),
        tailscale::serve_state(&own),
        tailscale::key(&c.hub)
    );
    v["program"] = program;
    match state {
        Ok(s) => {
            let name = s["me"]["name"].as_str();
            let inside = match c.info.ip {
                std::net::IpAddr::V4(ip) => "100.64.0.0/10".parse::<ipnet::Ipv4Net>().is_ok_and(|n| n.contains(&ip)),
                std::net::IpAddr::V6(ip) => "fd7a:115c:a1e0::/48".parse::<ipnet::Ipv6Net>().is_ok_and(|n| n.contains(&ip)),
            };
            v["visiting"] = json!(inside || name.is_some_and(|n| !n.is_empty() && c.info.host.split(':').next() == Some(n)));
            v["state"] = s;
        }
        Err(e) => v["problem"] = json!(e.to_string()),
    }
    v["https"] = json!(https);
    v["key"] = json!(key?.map(|k| match k {
        Key::Token { .. } => "token",
        Key::Client { .. } => "client",
    }));
    Ok(Json(v))
}

#[derive(Deserialize, JsonSchema)]
struct Up {
    /// Sign in again, although this computer is signed in.
    #[serde(default)]
    again: bool,
    /// Join with an invitation key instead of the browser.
    auth_key: Option<String>,
}
async fn up(c: Ctx, Body(b): Body<Up>) -> Reply {
    let link = ask(&c, Op::Up { reauth: b.again, auth_key: b.auth_key.map(|k| k.trim().to_string()).filter(|k| !k.is_empty()) }).await?;
    Ok(audited(if link.is_empty() { "connected" } else { "waiting for the sign-in" }, json!({"link": Some(link).filter(|l| !l.is_empty())})))
}
async fn down(c: Ctx) -> ApiResult<Json<Value>> {
    ask(&c, Op::Down).await?;
    Ok(done())
}
async fn logout(c: Ctx) -> ApiResult<Json<Value>> {
    ask(&c, Op::Logout).await?;
    Ok(done())
}
async fn accounts(c: Ctx) -> ApiResult<Json<Value>> {
    let t = c.hub.access.ask(&Op::Accounts, Duration::from_secs(20), |_| {}).await.map_err(said)?;
    Ok(Json(serde_json::from_str(&t).unwrap_or_else(|_| json!([]))))
}
#[derive(Deserialize, JsonSchema)]
struct Account {
    id: String,
    #[serde(default)]
    forget: bool,
}
async fn account(c: Ctx, Body(b): Body<Account>) -> Reply {
    let detail = format!("{} {}", if b.forget { "forgot" } else { "switched to" }, b.id);
    ask(&c, if b.forget { Op::ForgetAccount { account: b.id } } else { Op::Switch { account: b.id } }).await?;
    Ok(audited(detail, json!({"ok": true})))
}

async fn set(c: Ctx, Body(b): Body<Prefs>) -> Reply {
    if c.hub.access.undo.lock().unwrap().is_some() {
        return Err(ApiError::conflict("Keep or undo the last change first"));
    }
    let now = tailscale::state().await.map_err(said)?["settings"].take();
    let shares = |offer: Option<bool>, routes: Option<usize>| {
        offer.unwrap_or(now["offer_exit_node"] == true) || routes.unwrap_or_else(|| now["share_routes"].as_array().map_or(0, Vec::len)) > 0
    };
    let (before, after) = (shares(None, None), shares(b.offer_exit_node, b.share_routes.as_ref().map(Vec::len)));
    let forwarding = (b.offer_exit_node.is_some() || b.share_routes.is_some()).then_some(after).filter(|a| *a || before);
    let back = tailscale::undo(&now, &b);
    let detail = serde_json::to_string(&b)?;
    ask(&c, Op::Set { prefs: b, forwarding }).await?;
    let undo = back.map(|prefs| Access::undo_later(&c.hub, Op::Set { prefs, forwarding: None }));
    Ok(audited(detail, json!({"undo": undo})))
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Reach {
    Off,
    /// Only devices of the Tailscale network.
    Private,
    /// Everyone on the internet, through Tailscale Funnel.
    Public,
}
#[derive(Deserialize, JsonSchema)]
struct Https {
    reach: Reach,
    #[serde(default = "https_port")]
    port: u16,
}
fn https_port() -> u16 {
    443
}
async fn https(c: Ctx, Body(b): Body<Https>) -> Reply {
    let mounts = access::mounts(&c.hub).map_err(said);
    let used = tailscale::serve_state(mounts.as_deref().unwrap_or_default()).await;
    let old = used.iter().find(|p| p["port"] == b.port);
    if let Reach::Off = b.reach {
        let paths = old.and_then(|p| p["paths"].as_array()).into_iter().flatten().filter_map(|p| p.as_str().map(String::from)).collect();
        ask(&c, Op::ServeOff { port: b.port, paths }).await?;
        let mut forgot = false;
        // The public address may name another port of the same computer.
        if let Some(url) = old.and_then(|p| p["url"].as_str())
            && c.hub.settings.load().network.public_url == url
        {
            forgot = access::clear_public_url(&c.hub, &c.user.username, old.and_then(|p| p["host"].as_str()).unwrap_or("")).await.map_err(said)?;
        }
        return Ok(audited(format!("off, port {}", b.port), json!({"ok": true, "public_url_cleared": forgot})));
    }
    let public = matches!(b.reach, Reach::Public);
    // Before the address opens, so no visitor passes as this computer itself.
    access::trust_this_computer(&c.hub, &c.user.username).await.map_err(said)?;
    let link = ask(&c, Op::Serve { public, port: b.port, mounts: mounts? }).await?;
    let detail = format!("{}, port {}", if public { "public" } else { "private" }, b.port);
    if !link.is_empty() {
        return Ok(audited(format!("{detail}: Tailscale asks to turn this on for the network"), json!({"link": link})));
    }
    Ok(audited(detail, json!({"ok": true})))
}
#[derive(Deserialize, JsonSchema)]
struct Ping {
    address: String,
}
async fn ping(_: Ctx, Body(b): Body<Ping>) -> ApiResult<Json<Value>> {
    if b.address.parse::<std::net::IpAddr>().is_err() {
        return Err(ApiError::bad("That is not an address of a device"));
    }
    Ok(Json(tailscale::ping(&b.address).await.map_err(said)?))
}
async fn netcheck(_: Ctx) -> ApiResult<Json<Value>> {
    Ok(Json(tailscale::netcheck().await.map_err(said)?))
}

async fn ts_key(c: Ctx, Body(b): Body<Key>) -> ApiResult<Json<Value>> {
    Tailnet::set_key(&c.hub, b).await?;
    Ok(done())
}
async fn ts_key_delete(c: Ctx) -> ApiResult<Json<Value>> {
    Tailnet::remove_key(&c.hub).await?;
    Ok(done())
}
async fn devices(c: Ctx) -> ApiResult<Json<Value>> {
    Ok(Json(Tailnet::open(&c.hub).await?.devices().await?))
}
async fn device(c: Ctx, Path(id): Path<String>, Body(b): Body<DeviceChange>) -> Reply {
    let detail = format!("{b:?}");
    Tailnet::open(&c.hub).await?.change_device(&id, b).await?;
    Ok(audited(detail, json!({"ok": true})))
}
async fn network(c: Ctx) -> ApiResult<Json<Value>> {
    Ok(Json(Tailnet::open(&c.hub).await?.account().await))
}
async fn user(c: Ctx, Path(id): Path<String>, Body(b): Body<UserChange>) -> Reply {
    let detail = format!("{b:?}");
    Tailnet::open(&c.hub).await?.change_user(&id, b).await?;
    Ok(audited(detail, json!({"ok": true})))
}
async fn auth_key(c: Ctx, Body(b): Body<NewKey>) -> Reply {
    let detail = format!("{} days, reusable {}, tags {:?}", b.days, b.reusable, b.tags);
    Ok(audited(detail, Tailnet::open(&c.hub).await?.add_key(b).await?))
}
async fn auth_key_delete(c: Ctx, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    Tailnet::open(&c.hub).await?.remove_auth_key(&id).await?;
    Ok(done())
}
async fn dns(c: Ctx, Body(b): Body<Dns>) -> Reply {
    let detail = format!("{b:?}");
    Tailnet::open(&c.hub).await?.set_dns(b).await?;
    Ok(audited(detail, json!({"ok": true})))
}
#[derive(Deserialize, JsonSchema)]
struct Rules {
    text: String,
    /// The version that was edited, so that a change of somebody else is not lost.
    etag: String,
    /// `false` only checks them.
    save: bool,
}
async fn rules(c: Ctx, Body(b): Body<Rules>) -> Reply {
    let save = b.save;
    Tailnet::open(&c.hub).await?.set_rules(b.text, &b.etag, save).await?;
    Ok(audited(if save { "saved" } else { "checked only" }, json!({"ok": true})))
}

// Cloudflare

async fn cf(c: Ctx) -> ApiResult<Json<Value>> {
    let (mut v, program, health, other) =
        tokio::join!(common(&c), access::installed(Program::Cloudflared, Unit::Tunnel), cloudflare::health(), access::service(Unit::OtherTunnel));
    v["program"] = program;
    v["health"] = health;
    v["other"] = other;
    v["key"] = json!(cloudflare::has_key(&c.hub).await?);
    let t = cloudflare::tunnel(&c.hub).await?;
    v["tunnel"] = json!(t.map(|t| json!({"id": t.id, "name": t.name, "managed": t.managed})));
    Ok(Json(v))
}
#[derive(Deserialize, JsonSchema)]
struct CfKey {
    key: String,
}
async fn cf_key(c: Ctx, Body(b): Body<CfKey>) -> ApiResult<Json<Value>> {
    Ok(Json(Cf::set_key(&c.hub, &b.key).await?))
}
async fn cf_key_delete(c: Ctx) -> ApiResult<Json<Value>> {
    Cf::remove_key(&c.hub).await?;
    Ok(done())
}
async fn zones(c: Ctx) -> ApiResult<Json<Value>> {
    Ok(Json(json!(Cf::open(&c.hub).await?.zones().await?)))
}
#[derive(Deserialize, JsonSchema)]
struct Setup {
    name: String,
    hostname: String,
    /// Replace what the name leads to now.
    #[serde(default)]
    replace: bool,
}
fn one_change(c: &Ctx) -> ApiResult<tokio::sync::MutexGuard<'_, ()>> {
    c.hub.access.one.try_lock().map_err(|_| ApiError::conflict("Another change is running. Wait for it to end"))
}
async fn setup(c: Ctx, Body(b): Body<Setup>) -> Reply {
    let _one = one_change(&c)?;
    let host = cloudflare::hostname(&b.hostname)?;
    let name = b.name.trim();
    if name.is_empty() || name.chars().count() > 60 || name.chars().any(char::is_control) {
        return Err(ApiError::bad("Give the tunnel a name with up to 60 characters"));
    }
    access::trust_this_computer(&c.hub, &c.user.username).await.map_err(said)?;
    Cf::open(&c.hub).await?.setup(&c.hub, name, &host, b.replace).await?;
    Ok(audited(host.clone(), json!({"url": format!("https://{host}")})))
}
#[derive(Deserialize, JsonSchema)]
struct TokenOnly {
    /// The token, or the whole command that Cloudflare shows.
    token: String,
}
async fn token(c: Ctx, Body(b): Body<TokenOnly>) -> ApiResult<Json<Value>> {
    let _one = one_change(&c)?;
    access::trust_this_computer(&c.hub, &c.user.username).await.map_err(said)?;
    cloudflare::use_token(&c.hub, &b.token).await?;
    Ok(done())
}
async fn own_tunnel(c: &Ctx) -> ApiResult<cloudflare::Tunnel> {
    match cloudflare::tunnel(&c.hub).await? {
        Some(t) if t.managed => Ok(t),
        Some(_) => Err(ApiError::conflict("This tunnel was made at Cloudflare. Change it there")),
        None => Err(ApiError::conflict("This hub has no tunnel")),
    }
}
async fn addresses(c: Ctx) -> ApiResult<Json<Value>> {
    let t = own_tunnel(&c).await?;
    Ok(Json(Cf::open(&c.hub).await?.addresses(&c.hub, &t).await?))
}
#[derive(Deserialize, JsonSchema)]
#[serde(tag = "to", rename_all = "snake_case")]
enum AddressChange {
    /// The hub itself.
    Hub {
        hostname: String,
        #[serde(default)]
        replace: bool,
    },
    Service(Address),
}
async fn address(c: Ctx, Body(b): Body<AddressChange>) -> Reply {
    let _one = one_change(&c)?;
    let t = own_tunnel(&c).await?;
    let cf = Cf::open(&c.hub).await?;
    let detail = match b {
        AddressChange::Hub { hostname, replace } => {
            let host = cloudflare::hostname(&hostname)?;
            cf.set_hub(&c.hub, &t, &host, replace).await?;
            format!("{host} to the hub")
        }
        AddressChange::Service(a) => {
            let d = format!("{} to {}", a.hostname, a.service);
            cf.set_address(&t, a).await?;
            d
        }
    };
    Ok(audited(detail, json!({"ok": true})))
}
async fn address_delete(c: Ctx, Path(host): Path<String>) -> ApiResult<Json<Value>> {
    let _one = one_change(&c)?;
    let host = cloudflare::hostname(&host)?;
    let t = own_tunnel(&c).await?;
    Cf::open(&c.hub).await?.remove_address(&t, &host).await?;
    access::clear_public_url(&c.hub, &c.user.username, &host).await.map_err(said)?;
    Ok(done())
}
async fn secret(c: Ctx) -> ApiResult<Json<Value>> {
    let _one = one_change(&c)?;
    let t = own_tunnel(&c).await?;
    Cf::open(&c.hub).await?.new_secret(&c.hub, &t).await?;
    Ok(done())
}
#[derive(Deserialize, JsonSchema)]
struct RemoveTunnel {
    /// Also delete it at Cloudflare, with its addresses.
    everywhere: bool,
}
async fn remove_tunnel(c: Ctx, Body(b): Body<RemoveTunnel>) -> Reply {
    let _one = one_change(&c)?;
    if !b.everywhere {
        cloudflare::forget(&c.hub).await?;
        return Ok(audited("on this computer only", json!({"ok": true})));
    }
    let t = own_tunnel(&c).await?;
    let hosts = Cf::open(&c.hub).await?.remove(&c.hub, &t).await?;
    for h in &hosts {
        access::clear_public_url(&c.hub, &c.user.username, h).await.map_err(said)?;
    }
    Ok(audited(hosts.join(", "), json!({"ok": true})))
}
