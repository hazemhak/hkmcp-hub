//! Tailscale: the state of this computer, and the account through Tailscale's API.
use super::*;
use crate::error::{ApiError, ApiResult};
use futures::StreamExt;
use reqwest::Method;

const KEY: &str = "tailscale_key";

fn text(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.is_empty())
}
/// Tailscale writes year 1 for "never".
fn time(v: &Value) -> Value {
    match text(v) {
        Some(t) if !t.starts_with("0001") => json!(t),
        _ => Value::Null,
    }
}

/// One device as the page shows it.
fn device(p: &Value, users: &Value) -> Value {
    let user = &users[p["UserID"].to_string()];
    let name = p["DNSName"].as_str().unwrap_or("").trim_end_matches('.');
    let none = json!([]);
    let list = |k: &str| if p[k].is_array() { p[k].clone() } else { none.clone() };
    json!({
        "id": p["ID"], "name": name, "host": p["HostName"], "os": p["OS"],
        "owner": text(&user["DisplayName"]).or(text(&user["LoginName"])),
        "addresses": list("TailscaleIPs"), "tags": list("Tags"), "routes": list("PrimaryRoutes"),
        "online": p["Online"], "last_seen": time(&p["LastSeen"]), "created": time(&p["Created"]),
        "active": p["Active"], "direct": text(&p["CurAddr"]), "relay": text(&p["Relay"]),
        "received": p["RxBytes"], "sent": p["TxBytes"],
        "exit_node": p["ExitNode"], "offers_exit_node": p["ExitNodeOption"],
        "expired": p["Expired"] == true, "key_expiry": time(&p["KeyExpiry"]),
        "city": text(&p["Location"]["City"]), "country": text(&p["Location"]["Country"]),
    })
}

pub fn view(status: &Value, prefs: &Value) -> Value {
    let users = &status["User"];
    let mut devices: Vec<Value> =
        status["Peer"].as_object().into_iter().flatten().filter(|(_, p)| p["ShareeNode"] != true).map(|(_, p)| device(p, users)).collect();
    devices.sort_by_key(|d| (d["online"] != true, d["name"].as_str().unwrap_or("").to_lowercase()));
    let me = &status["Self"];
    let state = status["BackendState"].as_str().unwrap_or("");
    let routes: Vec<&str> = prefs["AdvertiseRoutes"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let exit = |r: &&str| ["0.0.0.0/0", "::/0"].contains(r);
    let used = text(&prefs["ExitNodeID"]).or(text(&prefs["ExitNodeIP"]));
    let node = devices
        .iter()
        .find(|d| d["exit_node"] == true || used.is_some_and(|u| d["id"] == u || d["addresses"].as_array().is_some_and(|a| a.iter().any(|x| x == u))));
    let exit_node = node.and_then(|d| d["addresses"][0].as_str()).or(used).unwrap_or("").to_string();
    json!({
        "state": state, "version": status["Version"].as_str().and_then(|v| v.split('-').next()),
        "sign_in": text(&status["AuthURL"]),
        "health": status["Health"].as_array().cloned().unwrap_or_default(),
        "network": status["CurrentTailnet"]["Name"], "suffix": status["CurrentTailnet"]["MagicDNSSuffix"],
        "https_names": status["CertDomains"].as_array().cloned().unwrap_or_default(),
        "me": if state == "Running" || me["TailscaleIPs"].is_array() { device(me, users) } else { Value::Null },
        "allowed_routes": me["AllowedIPs"].as_array().cloned().unwrap_or_default(),
        "devices": devices,
        "settings": {
            "hostname": prefs["Hostname"].as_str().unwrap_or(""),
            "accept_routes": prefs["RouteAll"] == true, "accept_dns": prefs["CorpDNS"] == true,
            "offer_exit_node": routes.iter().any(exit),
            "share_routes": routes.iter().filter(|r| !exit(r)).collect::<Vec<_>>(),
            "exit_node": exit_node, "exit_node_lan": prefs["ExitNodeAllowLANAccess"] == true,
            "shields_up": prefs["ShieldsUp"] == true, "ssh": prefs["RunSSH"] == true,
            "auto_update": prefs["AutoUpdate"]["Apply"] == true,
        },
    })
}

pub async fn state() -> Result<Value> {
    let (s, p) = tokio::join!(read("tailscale", &["status", "--json"]), read("tailscale", &["debug", "prefs"]));
    Ok(view(&serde_json::from_str(&s?)?, &serde_json::from_str(&p?)?))
}

/// What Tailscale answers with on its https ports. `own` is where the hub answers.
pub fn published(serve: &Value, own: &[Mount]) -> Vec<Value> {
    let mut out = vec![];
    for (at, web) in serve["Web"].as_object().into_iter().flatten() {
        // Only https counts here. Somebody may also serve plain http in the network.
        if serve["TCP"][at.rsplit(':').next().unwrap_or("")]["HTTPS"] != true {
            continue;
        }
        let (host, port) = at.rsplit_once(':').unwrap_or((at, "443"));
        let handlers: serde_json::Map<String, Value> = web["Handlers"].as_object().cloned().unwrap_or_default();
        let target = |p: &str| handlers.get(p).and_then(|h| h["Proxy"].as_str());
        let hub = !own.is_empty() && own.iter().all(|m| target(&m.path) == Some(&m.target));
        out.push(json!({
            "port": port.parse::<u16>().unwrap_or(443), "host": host,
            "url": if port == "443" { format!("https://{host}") } else { format!("https://{host}:{port}") },
            "public": serve["AllowFunnel"][at] == true, "hub": hub,
            "paths": handlers.keys().collect::<Vec<_>>(),
            "shows": target("/").map(String::from).or(handlers.keys().next().cloned()),
        }));
    }
    out
}
pub async fn serve_state(own: &[Mount]) -> Vec<Value> {
    let t = read("tailscale", &["serve", "status", "--json"]).await.unwrap_or_default();
    published(&serde_json::from_str(&t).unwrap_or_default(), own)
}

/// The change that puts back what `new` replaces, when `new` could cut somebody off.
pub fn undo(settings: &Value, new: &Prefs) -> Option<Prefs> {
    let is = |k: &str| settings[k] == true;
    let mut u = Prefs::default();
    let mut risky = false;
    if let Some(e) = &new.exit_node {
        let old = settings["exit_node"].as_str().unwrap_or("");
        if e != old {
            u.exit_node = Some(old.into());
            u.exit_node_lan = Some(is("exit_node_lan"));
            risky |= !e.is_empty();
        }
    }
    for (v, name, slot, bad) in [
        (new.shields_up, "shields_up", &mut u.shields_up, true),
        (new.accept_routes, "accept_routes", &mut u.accept_routes, true),
        (new.accept_dns, "accept_dns", &mut u.accept_dns, true),
        (new.exit_node_lan, "exit_node_lan", &mut u.exit_node_lan, false),
    ] {
        if let Some(v) = v
            && v != is(name)
        {
            *slot = Some(is(name));
            risky |= v == bad;
        }
    }
    risky.then_some(u)
}

/// Ends with whether the path is direct, as `tailscale ping` reports it.
pub async fn ping(address: &str) -> Result<Value> {
    let ip: std::net::IpAddr = address.parse().context("the address")?;
    let r = read("tailscale", &["ping", "--c=4", "--timeout=3s", &ip.to_string()]).await;
    // It ends with an error when there is no direct path, but the lines before it tell the time.
    let t = match r {
        Ok(t) => t,
        Err(e) if e.to_string().contains("direct connection not established") => return Ok(json!({"ok": true, "relayed": true})),
        Err(e) => return Ok(json!({"ok": false, "error": e.to_string()})),
    };
    let last = t.lines().rfind(|l| l.contains("pong from"));
    let ms = last.and_then(|l| {
        let t = l.rsplit(" in ").next()?;
        t.strip_suffix("ms").map_or_else(|| Some(t.strip_suffix('s')?.parse::<f64>().ok()? * 1000.0), |t| t.parse().ok())
    });
    Ok(
        json!({"ok": last.is_some(), "ms": ms, "relayed": last.is_some_and(|l| l.contains("via DERP")), "error": if last.is_none() { Some("No answer") } else { None }}),
    )
}

/// The connection to Tailscale's servers, for the health card.
pub async fn netcheck() -> Result<Value> {
    let t = read("tailscale", &["netcheck", "--format=json"]).await?;
    let v: Value = serde_json::from_str(t.get(t.find('{').context("Tailscale gave no report")?..).unwrap_or(""))?;
    let fastest = v["RegionLatency"].as_object().into_iter().flatten().filter_map(|(_, n)| n.as_f64()).fold(f64::INFINITY, f64::min);
    Ok(json!({
        "udp": v["UDP"] == true, "ipv4": v["IPv4"] == true, "ipv6": v["IPv6"] == true, "hard_nat": v["MappingVariesByDestIP"],
        "port_mapping": (["UPnP", "PMP", "PCP"].iter().any(|k| v[*k] == true)), "address": text(&v["GlobalV4"]),
        "ms": if fastest.is_finite() { Some((fastest / 1e6 * 10.0).round() / 10.0) } else { None },
    }))
}

// The account

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Key {
    /// An access token, `tskey-api-…`. It ends after 90 days at most.
    Token { token: String },
    /// An OAuth client. It does not expire.
    Client { id: String, secret: String },
}
pub async fn key(hub: &Hub) -> Result<Option<Key>> {
    stored(hub, KEY).await
}

pub struct Api<'a> {
    hub: &'a Hub,
    base: String,
    http: reqwest::Client,
    key: Key,
}

/// Parts of an address that come from the browser.
fn id(s: &str) -> ApiResult<&str> {
    if s.is_empty() || s.len() > 100 || !s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err(ApiError::bad("That is not a valid id"));
    }
    Ok(s)
}

impl<'a> Api<'a> {
    fn with(hub: &'a Hub, key: Key) -> ApiResult<Self> {
        Ok(Self { hub, base: base_url("HKMCP_TEST_TAILSCALE_API", "https://api.tailscale.com/api/v2"), http: api_client()?, key })
    }
    pub async fn open(hub: &'a Hub) -> ApiResult<Self> {
        let k = key(hub).await?.ok_or_else(|| ApiError::conflict("Add a Tailscale account key first"))?;
        Self::with(hub, k)
    }
    /// Stores a key after it worked once.
    pub async fn set_key(hub: &'a Hub, new: Key) -> ApiResult<()> {
        let ok = match &new {
            Key::Token { token } => token.starts_with("tskey-") && token.len() < 200,
            Key::Client { id, secret } => !id.is_empty() && id.len() < 100 && secret.starts_with("tskey-client-") && secret.len() < 200,
        };
        if !ok {
            return Err(ApiError::bad("That is not a Tailscale key. Access tokens start with tskey-api-, secrets of OAuth clients with tskey-client-"));
        }
        *hub.access.oauth.lock().unwrap() = None;
        Self::with(hub, new.clone())?.get("/tailnet/-/devices").await?;
        Ok(store(hub, KEY, Some(&new)).await?)
    }
    pub async fn remove_key(hub: &Hub) -> Result<()> {
        *hub.access.oauth.lock().unwrap() = None;
        store::<Key>(hub, KEY, None).await
    }

    async fn bearer(&self) -> ApiResult<String> {
        let (id, secret) = match &self.key {
            Key::Token { token } => return Ok(token.clone()),
            Key::Client { id, secret } => (id, secret),
        };
        if let Some((t, until)) = self.hub.access.oauth.lock().unwrap().clone()
            && until > now_ms()
        {
            return Ok(t);
        }
        let r = self.http.post(format!("{}/oauth/token", self.base)).form(&[("client_id", id), ("client_secret", secret)]).send().await.map_err(offline)?;
        let status = r.status().as_u16();
        let v: Value = r.json().await.unwrap_or_default();
        let Some(t) = v["access_token"].as_str().filter(|_| status == 200) else {
            return Err(said("Tailscale", if status == 400 { 401 } else { status }, v["message"].as_str()));
        };
        let until = now_ms() + (v["expires_in"].as_i64().unwrap_or(3600) - 60) * 1000;
        *self.hub.access.oauth.lock().unwrap() = Some((t.into(), until));
        Ok(t.into())
    }

    async fn send(&self, m: Method, path: &str, f: impl FnOnce(reqwest::RequestBuilder) -> reqwest::RequestBuilder) -> ApiResult<(Option<String>, String)> {
        let r = f(self.http.request(m, format!("{}{path}", self.base)).bearer_auth(self.bearer().await?)).send().await.map_err(offline)?;
        let status = r.status();
        let etag = r.headers().get("etag").and_then(|v| v.to_str().ok()).map(String::from);
        let t = r.text().await.map_err(offline)?;
        if !status.is_success() {
            let v: Value = serde_json::from_str(&t).unwrap_or_default();
            if status.as_u16() == 412 {
                return Err(ApiError::conflict("Somebody else changed the access rules meanwhile. Load them again"));
            }
            return Err(said("Tailscale", status.as_u16(), v["message"].as_str()));
        }
        Ok((etag, t))
    }
    pub async fn get(&self, path: &str) -> ApiResult<Value> {
        Ok(serde_json::from_str(&self.send(Method::GET, path, |r| r).await?.1)?)
    }
    async fn post(&self, m: Method, path: &str, body: Option<Value>) -> ApiResult<Value> {
        let (_, t) = self.send(m, path, |r| if let Some(b) = body { r.json(&b) } else { r }).await?;
        Ok(serde_json::from_str(&t).unwrap_or_default())
    }

    pub async fn devices(&self) -> ApiResult<Value> {
        let v = self.get("/tailnet/-/devices?fields=all").await?;
        let list = v["devices"].as_array().into_iter().flatten().map(|d| {
            json!({
                "id": text(&d["nodeId"]).or(text(&d["id"])), "name": d["name"], "host": d["hostname"], "os": d["os"], "owner": d["user"],
                "addresses": d["addresses"], "tags": d["tags"].as_array().cloned().unwrap_or_default(),
                "authorized": d["authorized"] != false, "online": d["connectedToControl"], "last_seen": time(&d["lastSeen"]), "created": time(&d["created"]),
                "key_expires": time(&d["expires"]), "key_never_expires": d["keyExpiryDisabled"] == true, "version": d["clientVersion"],
                "update": d["updateAvailable"] == true, "external": d["isExternal"] == true, "ephemeral": d["isEphemeral"] == true,
                "offered_routes": d["advertisedRoutes"].as_array().cloned().unwrap_or_default(), "routes": d["enabledRoutes"].as_array().cloned().unwrap_or_default(),
            })
        });
        Ok(json!(list.collect::<Vec<_>>()))
    }
    pub async fn change_device(&self, device: &str, c: DeviceChange) -> ApiResult<()> {
        let at = format!("/device/{}", id(device)?);
        let (m, path, body) = match c {
            DeviceChange::Approve => (Method::POST, "/authorized", Some(json!({"authorized": true}))),
            DeviceChange::Rename { name } => {
                if name.len() > 63 || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                    return Err(ApiError::bad("A name has up to 63 letters, digits and -"));
                }
                (Method::POST, "/name", Some(json!({"name": name})))
            }
            DeviceChange::Tags { tags } => (Method::POST, "/tags", Some(json!({"tags": tags_of(&tags)?}))),
            DeviceChange::KeyExpiry { enabled } => (Method::POST, "/key", Some(json!({"keyExpiryDisabled": !enabled}))),
            DeviceChange::ExpireKey => (Method::POST, "/expire", None),
            DeviceChange::Routes { routes } => (Method::POST, "/routes", Some(json!({"routes": routes}))),
            DeviceChange::Remove => (Method::DELETE, "", None),
        };
        self.post(m, &format!("{at}{path}"), body).await?;
        Ok(())
    }

    /// Everything about the account except its devices. A key may open only some of it, so each part has its own error.
    pub async fn account(&self) -> Value {
        let part = |r: ApiResult<Value>| r.map_or_else(|e| json!({"error": e.message}), |v| json!({"data": v}));
        let (users, keys, dns, rules) = tokio::join!(self.users(), self.keys(), self.dns(), self.rules());
        json!({"users": part(users), "keys": part(keys), "dns": part(dns), "rules": part(rules)})
    }
    async fn users(&self) -> ApiResult<Value> {
        let v = self.get("/tailnet/-/users").await?;
        let list = v["users"].as_array().into_iter().flatten().map(|u| {
            json!({"id": u["id"], "name": u["displayName"], "login": u["loginName"], "role": u["role"], "status": u["status"], "devices": u["deviceCount"], "online": u["currentlyConnected"] == true, "last_seen": time(&u["lastSeen"])})
        });
        Ok(json!(list.collect::<Vec<_>>()))
    }
    pub async fn change_user(&self, user: &str, c: UserChange) -> ApiResult<()> {
        let at = format!("/users/{}", id(user)?);
        let (path, body) = match c {
            UserChange::Role { role } => {
                if !["member", "admin", "it-admin", "network-admin", "billing-admin", "auditor"].contains(&role.as_str()) {
                    return Err(ApiError::bad("That is not a role"));
                }
                ("role", Some(json!({"role": role})))
            }
            UserChange::Approve => ("approve", None),
            UserChange::Suspend => ("suspend", None),
            UserChange::Restore => ("restore", None),
            UserChange::Remove => ("delete", None),
        };
        self.post(Method::POST, &format!("{at}/{path}"), body).await?;
        Ok(())
    }
    async fn keys(&self) -> ApiResult<Value> {
        let v = self.get("/tailnet/-/keys").await?;
        let ids: Vec<String> = v["keys"].as_array().into_iter().flatten().filter_map(|k| Some(k["id"].as_str()?.to_string())).take(100).collect();
        let mut all: Vec<Value> = futures::stream::iter(ids)
            .map(async |i| self.get(&format!("/tailnet/-/keys/{}", id(&i)?)).await)
            .buffered(6)
            .filter_map(async |r| r.ok())
            .collect()
            .await;
        // Only keys that let devices join. The list also holds access tokens and OAuth clients.
        all.retain(|k| k["capabilities"]["devices"]["create"].is_object() && !["client", "api", "federated"].contains(&k["keyType"].as_str().unwrap_or("")));
        let list = all.iter().map(|k| {
            let c = &k["capabilities"]["devices"]["create"];
            json!({"id": k["id"], "description": k["description"], "created": time(&k["created"]), "expires": time(&k["expires"]), "ended": k["invalid"] == true || !time(&k["revoked"]).is_null(),
                "reusable": c["reusable"] == true, "ephemeral": c["ephemeral"] == true, "approved": c["preauthorized"] == true, "tags": c["tags"].as_array().cloned().unwrap_or_default()})
        });
        Ok(json!(list.collect::<Vec<_>>()))
    }
    pub async fn add_key(&self, k: NewKey) -> ApiResult<Value> {
        if !(1..=90).contains(&k.days) {
            return Err(ApiError::bad("A key lasts 1 to 90 days"));
        }
        if k.description.len() > 50 || !k.description.chars().all(|c| c.is_ascii_alphanumeric() || " -_".contains(c)) {
            return Err(ApiError::bad("The description has up to 50 letters, digits, spaces, - and _"));
        }
        let body = json!({"capabilities": {"devices": {"create": {"reusable": k.reusable, "ephemeral": k.ephemeral, "preauthorized": k.approved, "tags": tags_of(&k.tags)?}}},
            "expirySeconds": u64::from(k.days) * 86400, "description": k.description});
        let v = self.post(Method::POST, "/tailnet/-/keys", Some(body)).await?;
        Ok(json!({"id": v["id"], "key": v["key"], "expires": v["expires"]}))
    }
    pub async fn remove_auth_key(&self, key: &str) -> ApiResult<()> {
        self.post(Method::DELETE, &format!("/tailnet/-/keys/{}", id(key)?), None).await?;
        Ok(())
    }
    async fn dns(&self) -> ApiResult<Value> {
        let (servers, prefs, search, split) = tokio::try_join!(
            self.get("/tailnet/-/dns/nameservers"),
            self.get("/tailnet/-/dns/preferences"),
            self.get("/tailnet/-/dns/searchpaths"),
            self.get("/tailnet/-/dns/split-dns")
        )?;
        let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
        Ok(
            json!({"nameservers": list(&servers["dns"]), "names": prefs["magicDNS"] == true, "search": list(&search["searchPaths"]), "split": if split.is_object() { split } else { json!({}) }}),
        )
    }
    pub async fn set_dns(&self, new: Dns) -> ApiResult<()> {
        let old: Value = self.dns().await?;
        let now = |k: &str, v: Value| old[k] != v;
        if now("nameservers", json!(new.nameservers)) {
            self.post(Method::POST, "/tailnet/-/dns/nameservers", Some(json!({"dns": new.nameservers}))).await?;
        }
        if now("search", json!(new.search)) {
            self.post(Method::POST, "/tailnet/-/dns/searchpaths", Some(json!({"searchPaths": new.search}))).await?;
        }
        if now("split", json!(new.split)) {
            self.post(Method::PUT, "/tailnet/-/dns/split-dns", Some(json!(new.split))).await?;
        }
        if now("names", json!(new.names)) {
            self.post(Method::POST, "/tailnet/-/dns/preferences", Some(json!({"magicDNS": new.names}))).await?;
        }
        Ok(())
    }
    async fn rules(&self) -> ApiResult<Value> {
        let (etag, t) = self.send(Method::GET, "/tailnet/-/acl", |r| r.header("accept", "application/hujson")).await?;
        Ok(json!({"text": t, "etag": etag}))
    }
    /// Tailscale checks the rules, with the tests in them, before they are saved.
    pub async fn set_rules(&self, text: String, etag: &str, save: bool) -> ApiResult<()> {
        let hujson = |r: reqwest::RequestBuilder| r.header("content-type", "application/hujson").body(text.clone());
        let (_, said) = self.send(Method::POST, "/tailnet/-/acl/validate", hujson).await?;
        let v: Value = serde_json::from_str(&said).unwrap_or_default();
        if let Some(m) = v["message"].as_str().filter(|m| !m.is_empty()) {
            let more: Vec<&str> =
                v["data"].as_array().into_iter().flatten().flat_map(|d| d["errors"].as_array().into_iter().flatten().filter_map(Value::as_str)).collect();
            return Err(ApiError::bad(format!("Tailscale found a mistake: {m}{}{}", if more.is_empty() { "" } else { ". " }, more.join(". "))));
        }
        if save {
            let etag = format!("\"{}\"", etag.trim_matches('"'));
            self.send(Method::POST, "/tailnet/-/acl", |r| hujson(r).header("if-match", etag)).await?;
        }
        Ok(())
    }
}

fn tags_of(tags: &[String]) -> ApiResult<Vec<String>> {
    tags.iter()
        .map(|t| {
            let t = t.trim().trim_start_matches("tag:");
            if t.is_empty() || t.len() > 50 || !t.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                return Err(ApiError::bad("A tag has letters, digits and -, such as tag:server"));
            }
            Ok(format!("tag:{t}"))
        })
        .collect()
}
pub(super) fn offline(e: reqwest::Error) -> ApiError {
    let e: crate::error::anyhow_lite::Error = e.without_url().into();
    ApiError::upstream(format!("The provider does not answer: {e}"))
}
pub(super) fn api_client() -> Result<reqwest::Client> {
    let local = cfg!(debug_assertions) && (std::env::var_os("HKMCP_TEST_TAILSCALE_API").is_some() || std::env::var_os("HKMCP_TEST_CLOUDFLARE_API").is_some());
    let policy = crate::net::ssrf::Policy { allow_lan: local, lan: vec!["127.0.0.0/8".parse()?] };
    crate::net::ssrf::client(policy, crate::net::ssrf::Redirects::SameOrigin, Duration::from_secs(15))
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum DeviceChange {
    Approve,
    Rename {
        name: String,
    },
    Tags {
        tags: Vec<String>,
    },
    KeyExpiry {
        enabled: bool,
    },
    ExpireKey,
    /// The complete list of networks and exit node routes that are approved.
    Routes {
        #[schemars(with = "Vec<String>")]
        routes: Vec<ipnet::IpNet>,
    },
    Remove,
}
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum UserChange {
    Role { role: String },
    Approve,
    Suspend,
    Restore,
    Remove,
}
#[derive(Debug, Deserialize, JsonSchema)]
pub struct NewKey {
    #[serde(default)]
    pub description: String,
    pub days: u16,
    #[serde(default)]
    pub reusable: bool,
    #[serde(default)]
    pub ephemeral: bool,
    /// Devices need no approval.
    #[serde(default)]
    pub approved: bool,
    #[serde(default)]
    pub tags: Vec<String>,
}
#[derive(Debug, Deserialize, JsonSchema)]
pub struct Dns {
    pub nameservers: Vec<std::net::IpAddr>,
    /// Devices are reachable by name (MagicDNS).
    pub names: bool,
    pub search: Vec<String>,
    /// Name servers for single domains.
    pub split: std::collections::BTreeMap<String, Vec<std::net::IpAddr>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undoes_only_what_can_cut_people_off() {
        let now = json!({"exit_node": "", "exit_node_lan": false, "shields_up": false, "accept_routes": false, "accept_dns": true, "ssh": false});
        let p = |f: fn(&mut Prefs)| {
            let mut p = Prefs::default();
            f(&mut p);
            undo(&now, &p)
        };
        assert_eq!(p(|p| p.ssh = Some(true)), None);
        assert_eq!(p(|p| p.accept_dns = Some(false)), None);
        assert_eq!(p(|p| p.shields_up = Some(false)), None);
        assert_eq!(p(|p| p.shields_up = Some(true)), Some(Prefs { shields_up: Some(false), ..Default::default() }));
        assert_eq!(
            p(|p| p.exit_node = Some("100.64.0.9".into())),
            Some(Prefs { exit_node: Some(String::new()), exit_node_lan: Some(false), ..Default::default() })
        );
    }

    #[test]
    fn knows_the_address_of_the_hub() {
        let s = json!({"TCP": {"443": {"HTTPS": true}, "8443": {"HTTPS": true}, "80": {"HTTP": true}}, "Web": {"nas.x.ts.net:80": {}, "nas.x.ts.net:443": {"Handlers": {"/": {"Proxy": "http://127.0.0.1:8030"}}}, "nas.x.ts.net:8443": {"Handlers": {"/": {"Proxy": "http://127.0.0.1:3000"}}}}, "AllowFunnel": {"nas.x.ts.net:443": true}});
        let own = [Mount { path: "/".into(), target: "http://127.0.0.1:8030".into() }];
        let p = published(&s, &own);
        assert_eq!(p.len(), 2);
        assert_eq!((&p[0]["url"], &p[0]["public"], &p[0]["hub"]), (&json!("https://nas.x.ts.net"), &json!(true), &json!(true)));
        assert_eq!((&p[1]["url"], &p[1]["public"], &p[1]["hub"]), (&json!("https://nas.x.ts.net:8443"), &json!(false), &json!(false)));
    }
}
