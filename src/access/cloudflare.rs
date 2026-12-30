//! Cloudflare Tunnel: setup through Cloudflare's API, the addresses of the tunnel, and its health on this computer.
use super::{tailscale::offline, *};
use crate::error::{ApiError, ApiResult};
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::Method;

const KEY: &str = "cloudflare_key";
const TUNNEL: &str = "cloudflare_tunnel";
const LAST: &str = "http_status:404";

/// The tunnel that runs here.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tunnel {
    pub account: String,
    pub id: String,
    pub name: String,
    /// The hub made it, so its addresses are changed here. Otherwise somebody pasted its token.
    pub managed: bool,
}

pub async fn tunnel(hub: &Hub) -> Result<Option<Tunnel>> {
    stored(hub, TUNNEL).await
}
pub async fn has_key(hub: &Hub) -> Result<bool> {
    Ok(stored::<String>(hub, KEY).await?.is_some())
}

/// Account and tunnel from a token, which is JSON in base64.
fn token_parts(token: &str) -> Option<(String, String)> {
    let v: Value = serde_json::from_slice(&STANDARD.decode(token.trim()).ok()?).ok()?;
    let part = |k: &str| v[k].as_str().filter(|s| !s.is_empty() && s.len() < 80).map(String::from);
    part("s")?;
    Some((part("a")?, part("t")?))
}
/// People paste the whole command that Cloudflare shows.
pub fn find_token(text: &str) -> Option<(String, String, String)> {
    text.split_whitespace().map(|w| w.trim_matches(['"', '\''])).find_map(|w| token_parts(w).map(|(a, t)| (w.to_string(), a, t)))
}

/// What cloudflared says about itself.
pub async fn health() -> Value {
    let get = async |path: &str| {
        let c = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(3)).build().ok()?;
        c.get(format!("http://{TUNNEL_METRICS}{path}")).send().await.ok()?.text().await.ok()
    };
    let (ready, metrics) = tokio::join!(get("/ready"), get("/metrics"));
    let r: Value = ready.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let m = metrics.unwrap_or_default();
    let sum = |name: &str| {
        let v: Vec<f64> =
            m.lines().filter(|l| l.strip_prefix(name).is_some_and(|r| r.starts_with([' ', '{']))).filter_map(|l| l.rsplit(' ').next()?.parse().ok()).collect();
        (!v.is_empty()).then(|| v.iter().sum::<f64>())
    };
    let mut places: Vec<&str> = m
        .lines()
        .filter(|l| l.starts_with("cloudflared_tunnel_server_locations{") && l.ends_with(" 1"))
        .filter_map(|l| l.split("edge_location=\"").nth(1)?.split('"').next())
        .collect();
    places.sort_unstable();
    places.dedup();
    json!({"connections": r["readyConnections"], "requests": sum("cloudflared_tunnel_total_requests"), "errors": sum("cloudflared_tunnel_request_errors"), "places": places})
}

/// `hub.example.com` in a form that can be compared.
pub fn hostname(h: &str) -> ApiResult<String> {
    let h = h.trim().trim_end_matches('.').to_ascii_lowercase();
    let label =
        |l: &str| !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-') && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if h.len() > 253 || h.split('.').count() < 2 || !h.split('.').all(label) {
        return Err(ApiError::bad("The address must look like hub.example.com"));
    }
    Ok(h)
}
/// Where an address leads, such as `http://192.168.1.10:5000`.
fn service_url(s: &str) -> ApiResult<String> {
    let bad = || ApiError::bad("The service must look like http://192.168.1.10:5000, without a path. Possible are http, https, ssh, rdp, tcp and smb");
    let u = url::Url::parse(s.trim()).map_err(|_| bad())?;
    let ok =
        ["http", "https", "ssh", "rdp", "tcp", "smb"].contains(&u.scheme()) && u.host_str().is_some_and(|h| !h.is_empty()) && ["", "/"].contains(&u.path());
    if !ok || u.query().is_some() || u.fragment().is_some() || !u.username().is_empty() || u.password().is_some() {
        return Err(bad());
    }
    Ok(s.trim().trim_end_matches('/').to_string())
}

pub struct Cf {
    base: String,
    http: reqwest::Client,
    key: String,
}

impl Cf {
    fn with(key: String) -> ApiResult<Self> {
        Ok(Self { base: base_url("HKMCP_TEST_CLOUDFLARE_API", "https://api.cloudflare.com/client/v4"), http: super::tailscale::api_client()?, key })
    }
    pub async fn open(hub: &Hub) -> ApiResult<Self> {
        Self::with(stored(hub, KEY).await?.ok_or_else(|| ApiError::conflict("Add a Cloudflare key first"))?)
    }
    /// Stores a key after it showed that it can do the work.
    pub async fn set_key(hub: &Hub, key: &str) -> ApiResult<Value> {
        let key = key.trim().to_string();
        if key.len() < 20 || key.len() > 300 || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return Err(ApiError::bad("That is not a Cloudflare API token"));
        }
        let cf = Self::with(key.clone())?;
        let zones = cf.zones().await?;
        let Some(first) = zones.first() else {
            return Err(ApiError::bad("This key opens no domain. Add a domain to your Cloudflare account, or allow the key to edit its DNS"));
        };
        let account = first["account"].as_str().unwrap_or("");
        cf.call(Method::GET, &format!("/accounts/{account}/cfd_tunnel?is_deleted=false&per_page=1"), None).await.map_err(|e| {
            ApiError::new(
                e.status,
                e.code,
                format!("The key opens your domain, but not Cloudflare Tunnel. Add the permission \"Cloudflare Tunnel: Edit\". {}", e.message),
            )
        })?;
        store(hub, KEY, Some(&key)).await?;
        Ok(json!(zones))
    }
    pub async fn remove_key(hub: &Hub) -> Result<()> {
        store::<String>(hub, KEY, None).await
    }

    async fn call(&self, m: Method, path: &str, body: Option<Value>) -> ApiResult<Value> {
        Ok(self.whole(m, path, body).await?["result"].take())
    }
    async fn whole(&self, m: Method, path: &str, body: Option<Value>) -> ApiResult<Value> {
        let mut r = self.http.request(m, format!("{}{path}", self.base)).bearer_auth(&self.key).timeout(Duration::from_secs(40));
        if let Some(b) = body {
            r = r.json(&b);
        }
        let r = r.send().await.map_err(offline)?;
        let status = r.status().as_u16();
        let v: Value = r.json().await.unwrap_or_default();
        if v["success"] != true {
            let said_ = v["errors"].as_array().into_iter().flatten().filter_map(|e| e["message"].as_str()).collect::<Vec<_>>().join(". ");
            // Cloudflare answers 400 to a key that it does not know.
            let unknown = v["errors"].as_array().into_iter().flatten().any(|e| [6003, 9109, 1000].contains(&e["code"].as_i64().unwrap_or(0)));
            return Err(said("Cloudflare", if unknown && status < 500 { 401 } else { status }, Some(&said_)));
        }
        Ok(v)
    }

    pub async fn zones(&self) -> ApiResult<Vec<Value>> {
        let mut out = vec![];
        for page in 1..=20 {
            let v = self.whole(Method::GET, &format!("/zones?per_page=50&page={page}"), None).await?;
            out.extend(v["result"].as_array().into_iter().flatten().map(|z| json!({"id": z["id"], "name": z["name"], "active": z["status"] == "active", "account": z["account"]["id"], "account_name": z["account"]["name"]})));
            if v["result_info"]["total_pages"].as_i64().unwrap_or(1) <= page {
                break;
            }
        }
        Ok(out)
    }
    /// The domain that an address belongs to.
    async fn zone_of(&self, host: &str) -> ApiResult<Value> {
        let fits = |z: &Value| z["name"].as_str().is_some_and(|n| host == n || host.ends_with(&format!(".{n}")));
        let z = self.zones().await?.into_iter().filter(fits).max_by_key(|z| z["name"].as_str().map_or(0, str::len));
        z.ok_or_else(|| ApiError::bad(format!("The key opens no domain that {host} belongs to")))
    }

    async fn records(&self, zone: &str, host: &str) -> ApiResult<Vec<Value>> {
        let v = self.call(Method::GET, &format!("/zones/{zone}/dns_records?name={host}&per_page=100"), None).await?;
        Ok(v.as_array()
            .into_iter()
            .flatten()
            .filter(|r| r["name"] == host && ["A", "AAAA", "CNAME"].contains(&r["type"].as_str().unwrap_or("")))
            .cloned()
            .collect())
    }
    /// Points a name to the tunnel. A name that leads somewhere else stays, unless `replace` is set.
    async fn point(&self, zone: &str, host: &str, tunnel: &str, replace: bool) -> ApiResult<()> {
        let to = format!("{tunnel}.cfargotunnel.com");
        let old = self.records(zone, host).await?;
        if let [r] = &old[..]
            && r["content"] == to
            && r["proxied"] == true
        {
            return Ok(());
        }
        if !old.is_empty() && !replace {
            let shows = old.iter().filter_map(|r| r["content"].as_str()).collect::<Vec<_>>().join(", ");
            let mut e = ApiError::conflict(format!("{host} already leads to {shows}"));
            e.code = "name_in_use";
            return Err(e);
        }
        let body = json!({"type": "CNAME", "name": host, "content": to, "proxied": true, "comment": "HKMCP Hub"});
        // One record is changed in place, so the name never stops leading anywhere.
        if let Some((keep, rest)) = old.split_first() {
            for r in rest {
                self.call(Method::DELETE, &format!("/zones/{zone}/dns_records/{}", r["id"].as_str().unwrap_or("")), None).await?;
            }
            self.call(Method::PUT, &format!("/zones/{zone}/dns_records/{}", keep["id"].as_str().unwrap_or("")), Some(body)).await?;
        } else {
            self.call(Method::POST, &format!("/zones/{zone}/dns_records"), Some(body)).await?;
        }
        Ok(())
    }
    /// Removes a name only while it leads to this tunnel.
    async fn unpoint(&self, host: &str, tunnel: &str) -> ApiResult<()> {
        let zone = self.zone_of(host).await?;
        let zone = zone["id"].as_str().unwrap_or("");
        for r in self.records(zone, host).await? {
            if r["content"] == format!("{tunnel}.cfargotunnel.com") {
                self.call(Method::DELETE, &format!("/zones/{zone}/dns_records/{}", r["id"].as_str().unwrap_or("")), None).await?;
            }
        }
        Ok(())
    }

    async fn config(&self, t: &Tunnel) -> ApiResult<Value> {
        let v = self.call(Method::GET, &format!("{}/configurations", at(t)), None).await?;
        Ok(if v["config"].is_object() { v["config"].clone() } else { json!({}) })
    }
    async fn save_config(&self, t: &Tunnel, mut config: Value, mut rules: Vec<Value>) -> ApiResult<()> {
        if rules.last().is_none_or(|r| !r["hostname"].as_str().unwrap_or("").is_empty()) {
            rules.push(json!({"service": LAST}));
        }
        config["ingress"] = json!(rules);
        self.call(Method::PUT, &format!("{}/configurations", at(t)), Some(json!({"config": config}))).await?;
        Ok(())
    }

    /// Makes the tunnel, points the name to it and starts it here. What was made is removed again when a step fails.
    pub async fn setup(&self, hub: &Arc<Hub>, name: &str, host: &str, replace: bool) -> ApiResult<Tunnel> {
        let mounts = mounts(hub).map_err(|e| ApiError::conflict(e.to_string()))?;
        if tunnel(hub).await?.is_some() {
            return Err(ApiError::conflict("This hub already has a tunnel. Remove it first"));
        }
        let zone = self.zone_of(host).await?;
        let (zone_id, account) = (zone["id"].as_str().unwrap_or(""), zone["account"].as_str().unwrap_or("").to_string());
        if !replace && let Some(r) = self.records(zone_id, host).await?.first() {
            let mut e = ApiError::conflict(format!("{host} already leads to {}", r["content"].as_str().unwrap_or("another place")));
            e.code = "name_in_use";
            return Err(e);
        }
        let made = self.call(Method::POST, &format!("/accounts/{account}/cfd_tunnel"), Some(json!({"name": name, "config_src": "cloudflare"}))).await?;
        let t = Tunnel { account, id: made["id"].as_str().unwrap_or("").into(), name: name.into(), managed: true };
        let work = async {
            self.save_config(&t, json!({}), hub_rules(host, &mounts)).await?;
            let token = self.token(&t).await?;
            run(hub, &token).await?;
            store(hub, TUNNEL, Some(&t)).await?;
            // Last, so that the name never leads to a tunnel that does not run.
            self.point(zone_id, host, &t.id, replace).await
        };
        if let Err(e) = work.await {
            let _ = hub.access.ask(&Op::TunnelRemove, Duration::from_secs(90), |_| {}).await;
            let _ = store::<Tunnel>(hub, TUNNEL, None).await;
            if let Err(e) = self.delete_tunnel(&t).await {
                tracing::warn!(target: "hub::access", "the unfinished tunnel {name} is still at Cloudflare: {e}");
            }
            return Err(e);
        }
        Ok(t)
    }
    async fn token(&self, t: &Tunnel) -> ApiResult<String> {
        let v = self.call(Method::GET, &format!("{}/token", at(t)), None).await?;
        v.as_str().map(String::from).ok_or_else(|| ApiError::upstream("Cloudflare gave no token for the tunnel"))
    }
    async fn delete_tunnel(&self, t: &Tunnel) -> ApiResult<()> {
        // Cloudflare keeps connections for a moment after the program has ended, and refuses to delete a tunnel with some.
        let _ = self.call(Method::DELETE, &format!("{}/connections", at(t)), None).await;
        self.call(Method::DELETE, &at(t), None).await.map(|_| ())
    }

    pub async fn addresses(&self, hub: &Hub, t: &Tunnel) -> ApiResult<Value> {
        let own = mounts(hub).unwrap_or_default();
        let path = at(t);
        let (state, config) = tokio::try_join!(self.call(Method::GET, &path, None), self.config(t))?;
        let mut items: Vec<Value> = vec![];
        for r in config["ingress"].as_array().into_iter().flatten() {
            let Some(host) = r["hostname"].as_str().filter(|h| !h.is_empty()) else { continue };
            // The second rule of the hub's own address, for a separate MCP port.
            if items.iter().any(|i| i["hub"] == true && i["hostname"] == host) {
                continue;
            }
            let hub = own.iter().any(|m| r["service"] == origin(&m.target));
            items.push(
                json!({"hostname": host, "path": r["path"], "service": r["service"], "hub": hub, "any_certificate": r["originRequest"]["noTLSVerify"] == true}),
            );
        }
        Ok(json!({"status": state["status"], "items": items}))
    }
    pub async fn set_address(&self, t: &Tunnel, a: Address) -> ApiResult<()> {
        let host = hostname(&a.hostname)?;
        let service = service_url(&a.service)?;
        let zone = self.zone_of(&host).await?;
        let mut rule = json!({"hostname": host, "service": service});
        if a.any_certificate {
            rule["originRequest"] = json!({"noTLSVerify": true});
        }
        self.change_rules(t, &host, vec![rule]).await?;
        self.point(zone["id"].as_str().unwrap_or(""), &host, &t.id, a.replace).await
    }
    /// Puts the hub behind a name again, for example after its port changed.
    pub async fn set_hub(&self, hub: &Hub, t: &Tunnel, host: &str, replace: bool) -> ApiResult<()> {
        let m = mounts(hub).map_err(|e| ApiError::conflict(e.to_string()))?;
        let zone = self.zone_of(host).await?;
        self.change_rules(t, host, hub_rules(host, &m)).await?;
        self.point(zone["id"].as_str().unwrap_or(""), host, &t.id, replace).await
    }
    async fn change_rules(&self, t: &Tunnel, host: &str, new: Vec<Value>) -> ApiResult<()> {
        let config = self.config(t).await?;
        let mut rules: Vec<Value> = config["ingress"].as_array().cloned().unwrap_or_default();
        let place = rules.iter().position(|r| r["hostname"] == host);
        rules.retain(|r| r["hostname"] != host);
        // The last rule catches everything, so nothing may stand after it.
        let end = rules.iter().position(|r| r["hostname"].as_str().unwrap_or("").is_empty()).unwrap_or(rules.len());
        let place = place.unwrap_or(end).min(end);
        rules.splice(place..place, new);
        self.save_config(t, config, rules).await
    }
    pub async fn remove_address(&self, t: &Tunnel, host: &str) -> ApiResult<()> {
        self.unpoint(host, &t.id).await?;
        self.change_rules(t, host, vec![]).await
    }

    pub async fn new_secret(&self, hub: &Hub, t: &Tunnel) -> ApiResult<()> {
        let secret = STANDARD.encode(crypto::random_bytes::<32>());
        self.call(Method::PATCH, &at(t), Some(json!({"tunnel_secret": secret}))).await?;
        let token = self.token(t).await?;
        run(hub, &token).await
    }
    pub async fn remove(&self, hub: &Hub, t: &Tunnel) -> ApiResult<Vec<String>> {
        let config = self.config(t).await?;
        let mut hosts: Vec<String> =
            config["ingress"].as_array().into_iter().flatten().filter_map(|r| r["hostname"].as_str()).filter(|h| !h.is_empty()).map(String::from).collect();
        hosts.dedup();
        for h in &hosts {
            self.unpoint(h, &t.id).await?;
        }
        ask(hub, &Op::TunnelRemove).await?;
        self.delete_tunnel(t).await?;
        store::<Tunnel>(hub, TUNNEL, None).await?;
        Ok(hosts)
    }
}

fn at(t: &Tunnel) -> String {
    format!("/accounts/{}/cfd_tunnel/{}", t.account, t.id)
}
/// Cloudflare takes scheme, host and port. The path of a request goes along by itself.
fn origin(target: &str) -> String {
    url::Url::parse(&target.replace("https+insecure", "https"))
        .map_or_else(|_| target.into(), |u| format!("{}://127.0.0.1:{}", u.scheme(), u.port_or_known_default().unwrap_or(80)))
}
fn hub_rules(host: &str, mounts: &[Mount]) -> Vec<Value> {
    // The first rule that fits is used, so the MCP path comes before everything else.
    mounts
        .iter()
        .rev()
        .map(|m| {
            let mut r = json!({"hostname": host, "service": origin(&m.target)});
            if m.path != "/" {
                r["path"] = json!(format!("^{}(/|$)", m.path));
            }
            if m.target.starts_with("https+insecure") {
                r["originRequest"] = json!({"noTLSVerify": true});
            }
            r
        })
        .collect()
}
async fn ask(hub: &Hub, op: &Op) -> ApiResult<()> {
    hub.access.ask(op, Duration::from_secs(90), |_| {}).await.map(|_| ()).map_err(|e| ApiError::conflict(e.to_string()))
}
async fn run(hub: &Hub, token: &str) -> ApiResult<()> {
    ask(hub, &Op::Tunnel { token: token.into() }).await
}

/// Runs a tunnel that was made at Cloudflare. Its addresses are changed there.
pub async fn use_token(hub: &Hub, text: &str) -> ApiResult<()> {
    let (token, account, id) =
        find_token(text).ok_or_else(|| ApiError::bad("That is not the token of a tunnel. Copy the whole command that Cloudflare shows"))?;
    if tunnel(hub).await?.is_some() {
        return Err(ApiError::conflict("This hub already has a tunnel. Remove it first"));
    }
    run(hub, &token).await?;
    Ok(store(hub, TUNNEL, Some(&Tunnel { account, id, name: String::new(), managed: false })).await?)
}
/// Stops the tunnel here. At Cloudflare it stays.
pub async fn forget(hub: &Hub) -> ApiResult<()> {
    ask(hub, &Op::TunnelRemove).await?;
    Ok(store::<Tunnel>(hub, TUNNEL, None).await?)
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct Address {
    pub hostname: String,
    /// Where it leads, such as `http://192.168.1.10:5000`.
    pub service: String,
    /// Accept a certificate that is not signed by a known authority, as many devices at home have.
    #[serde(default)]
    pub any_certificate: bool,
    /// Replace what the name leads to now.
    #[serde(default)]
    pub replace: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_token_from_the_whole_command() {
        let token = STANDARD.encode(r#"{"a":"acc","t":"tun","s":"c2VjcmV0"}"#);
        let (t, a, id) = find_token(&format!("sudo cloudflared service install {token}")).unwrap();
        assert_eq!((t, a.as_str(), id.as_str()), (token, "acc", "tun"));
        assert!(find_token("cloudflared service install").is_none());
    }

    #[test]
    fn checks_names_and_services() {
        assert_eq!(hostname(" Hub.Example.com. ").unwrap(), "hub.example.com");
        for h in ["localhost", "a b.com", "-a.com", "a..com", "a.com/x"] {
            assert!(hostname(h).is_err(), "{h}");
        }
        assert_eq!(service_url("http://192.168.1.10:5000/").unwrap(), "http://192.168.1.10:5000");
        for s in ["192.168.1.10", "file:///etc", "http://a/b", "unix:/run/docker.sock", "http://u:p@a", "http_status:200"] {
            assert!(service_url(s).is_err(), "{s}");
        }
    }

    #[test]
    fn a_separate_mcp_port_comes_first() {
        let m = [
            Mount { path: "/".into(), target: "https+insecure://127.0.0.1:8030".into() },
            Mount { path: "/mcp".into(), target: "https+insecure://127.0.0.1:9000/mcp".into() },
        ];
        let r = hub_rules("h.example.com", &m);
        assert_eq!(
            r[0],
            json!({"hostname": "h.example.com", "path": "^/mcp(/|$)", "service": "https://127.0.0.1:9000", "originRequest": {"noTLSVerify": true}})
        );
        assert_eq!(r[1]["service"], "https://127.0.0.1:8030");
    }
}
