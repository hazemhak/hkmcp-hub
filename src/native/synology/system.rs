//! State and load, logs, packages, network, reverse proxy and certificates.
use super::{
    super::{Ctx, Fail, page, text},
    Client, FEATURES, features, list, num, pick, storage, without_secrets,
};
use crate::settings::now_ms;
use serde_json::{Map, Value, json};
use std::{collections::HashMap, sync::Arc};

/// `2027-01-31T08:00:00Z`, `2027-01-31`, or `2h` for that long ago, as seconds.
pub(super) fn when(s: &str) -> Result<Option<i64>, Fail> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(None);
    }
    let bad = || Fail::invalid(format!("\"{s}\" is no time. Write it like 2027-01-31T08:00:00Z, or like 2h for two hours ago"));
    if let Ok(t) = chrono::DateTime::parse_from_rfc3339(s) {
        return Ok(Some(t.timestamp()));
    }
    if let Ok(d) = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return Ok(d.and_hms_opt(0, 0, 0).map(|t| t.and_utc().timestamp()));
    }
    let unit = match s.chars().last() {
        Some('m') => 60,
        Some('h') => 3600,
        Some('d') => 86_400,
        _ => return Err(bad()),
    };
    let n: i64 = s[..s.len() - 1].parse().map_err(|_| bad())?;
    (0..=100_000).contains(&n).then(|| Some(now_ms() / 1000 - n * unit)).ok_or_else(bad)
}

async fn load(c: &Client) -> Result<Value, Fail> {
    c.kept("load", 2, c.call("SYNO.Core.System.Utilization", "get", 1, &[])).await
}
fn cpu(u: &Value) -> Value {
    let n = |k: &str| num(&u["cpu"][k]).unwrap_or(0);
    json!({"percent": (n("user_load") + n("system_load") + n("other_load")).min(100), "user": n("user_load"), "system": n("system_load"), "other": n("other_load"),
        "load": [n("1min_load") as f64 / 100.0, n("5min_load") as f64 / 100.0, n("15min_load") as f64 / 100.0]})
}
/// DSM counts in KB.
fn memory(u: &Value) -> Value {
    let m = &u["memory"];
    let n = |k: &str| num(&m[k]).unwrap_or(0) << 10;
    let (total, avail) = (n("total_real"), n("avail_real") + n("cached") + n("buffer"));
    json!({"total": total, "used": (total - avail).max(0), "available": avail, "percent": num(&m["real_usage"]), "swap_total": n("total_swap"), "swap_used": (n("total_swap") - n("avail_swap")).max(0)})
}
fn traffic(u: &Value) -> Vec<Value> {
    list(u, "network").iter().map(|n| json!({"name": n["device"], "received_per_second": num(&n["rx"]), "sent_per_second": num(&n["tx"])})).collect()
}
/// `100:23:45` with the hours first.
fn uptime(v: &Value) -> Option<i64> {
    let p: Vec<i64> = v.as_str()?.split(':').map(|x| x.trim().parse().ok()).collect::<Option<_>>()?;
    match p[..] {
        [h, m, s] => Some(h * 3600 + m * 60 + s),
        _ => None,
    }
}

pub(super) async fn usage(c: &Client) -> Result<Value, Fail> {
    let (u, s, i) = tokio::join!(load(c), storage::load(c), c.kept("info", 60, c.call("SYNO.DSM.Info", "getinfo", 2, &[])));
    // An account without rights still sees that the NAS is there.
    let i = i?;
    let allowed = |r: Result<Value, Fail>| match r {
        Err(f) if matches!(f.code, "permission_denied" | "unsupported") => Ok(Value::Null),
        r => r,
    };
    let (u, s) = (allowed(u)?, allowed(s)?);
    let mut v = json!({"uptime": num(&i["uptime"]).map(|n| json!({"seconds": n})), "temperature": num(&i["temperature"]), "temperature_warning": i["temperature_warn"]});
    if !u.is_null() {
        v["cpu"] = cpu(&u);
        v["memory"] = memory(&u);
        v["network"] = json!(traffic(&u));
    }
    if !s.is_null() {
        v["disks"] = json!(
            storage::volumes(&s)
                .into_iter()
                .map(|d| {
                    let mut x = pick(&d, &["total", "used", "available", "percent"]);
                    x["mount"] = d["name"].clone();
                    x
                })
                .collect::<Vec<_>>()
        );
        v["alerts"] = json!(storage::alerts(&s).len());
    }
    Ok(v)
}

// ---- packages ----

async fn packages(c: &Client) -> Result<Vec<Value>, Fail> {
    let v = c
        .call(
            "SYNO.Core.Package",
            "list",
            2,
            &[("additional", json!(["description", "status", "startable", "install_type", "beta", "maintainer"])), ("ignore_hidden", json!(false))],
        )
        .await?;
    Ok(list(&v, "packages")
        .iter()
        .map(|p| {
            let m = &p["additional"];
            json!({"id": p["id"], "name": p["name"], "version": p["version"], "state": m["status"], "can_stop": m["startable"], "system": m["install_type"] == "system", "beta": m["beta"], "maintainer": m["maintainer"], "description": m["description"]})
        })
        .collect())
}
pub(super) async fn package(c: &Client, asked: &str) -> Result<Value, Fail> {
    let all = packages(c).await?;
    let by = |k: &str| all.iter().find(|p| p[k].as_str().is_some_and(|v| v.eq_ignore_ascii_case(asked))).cloned();
    by("id").or_else(|| by("name")).ok_or_else(|| Fail::new("not_found", format!("The package \"{asked}\" is not installed.")))
}
/// The newest version of every package in Synology's list, by id.
pub(super) async fn offers(c: &Client) -> Result<HashMap<String, String>, Fail> {
    let v = c
        .kept(
            "offers",
            900,
            c.call_for(
                "SYNO.Core.Package.Server",
                "list",
                2,
                &[("blforcereload", json!(false)), ("blloadothers", json!(false))],
                std::time::Duration::from_secs(60),
            ),
        )
        .await?;
    Ok(list(&v, "packages").iter().filter_map(|p| Some((p["id"].as_str()?.to_string(), p["version"].as_str()?.to_string()))).collect())
}
async fn control(c: &Client, a: &Map<String, Value>, start: bool) -> Result<Value, Fail> {
    let p = package(c, text(a, "package")).await?;
    if p["can_stop"] == false && !start {
        return Err(Fail::new("unsupported", "DSM does not let this package be stopped."));
    }
    let word = if start { "start" } else { "stop" };
    c.call_for("SYNO.Core.Package.Control", word, 1, &[("id", p["id"].clone())], std::time::Duration::from_secs(180)).await?;
    let now = package(c, p["id"].as_str().unwrap_or("")).await?;
    Ok(json!({"package": p["id"], "state": now["state"]}))
}

// ---- reverse proxy ----

const PROXY: &str = "SYNO.Core.AppPortal.ReverseProxy";

fn proxy_view(r: &Value) -> Value {
    let side = |s: &Value, host: &str| json!({"protocol": if num(&s["protocol"]) == Some(1) { "https" } else { "http" }, "host": s["fqdn"].as_str().filter(|h| !h.is_empty()).unwrap_or(host), "port": num(&s["port"])});
    let ws = list(r, "customize_headers").iter().any(|h| h["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case("upgrade")));
    json!({"id": r["UUID"].as_str().or(r["_key"].as_str()), "description": r["description"], "source": side(&r["frontend"], "*"), "target": side(&r["backend"], ""), "hsts": r["frontend"]["https"]["hsts"], "websocket": ws})
}
async fn proxies(c: &Client) -> Result<Vec<Value>, Fail> {
    Ok(list(&c.call(PROXY, "list", 1, &[]).await?, "entries").to_vec())
}
fn proxy_of(all: &[Value], asked: &str) -> Result<Value, Fail> {
    let fit: Vec<&Value> = all
        .iter()
        .filter(|r| {
            [&r["UUID"], &r["_key"], &r["description"], &r["frontend"]["fqdn"]]
                .iter()
                .any(|v| v.as_str().is_some_and(|v| !v.is_empty() && v.eq_ignore_ascii_case(asked)))
        })
        .collect();
    match fit[..] {
        [] => Err(Fail::new("not_found", format!("There is no reverse proxy rule \"{asked}\"."))),
        [one] => Ok(one.clone()),
        _ => Err(Fail::new("ambiguous", "Several rules fit. Use the id.")),
    }
}
fn host_name<'a>(s: &'a str, what: &str) -> Result<&'a str, Fail> {
    super::super::target::valid_host(s).map_err(|_| Fail::invalid(format!("{what} is not a host name or an address")))?;
    Ok(s)
}
/// A rule with what was asked for on top of `old`, so that settings the hub does not know stay as they are.
fn proxy_rule(old: Option<&Value>, a: &Map<String, Value>) -> Result<Value, Fail> {
    let mut r = old.cloned().unwrap_or_else(|| {
        json!({
            "description": "", "proxy_connect_timeout": 60, "proxy_read_timeout": 60, "proxy_send_timeout": 60, "proxy_http_version": 1, "proxy_intercept_errors": false,
            "frontend": {"acl": null, "fqdn": "", "port": 443, "protocol": 1, "https": {"hsts": false}}, "backend": {"fqdn": "", "port": 0, "protocol": 0}, "customize_headers": [],
        })
    });
    let protocol = |s: &str| json!(i64::from(s == "https"));
    for (k, side, field) in [("source_protocol", "frontend", "protocol"), ("target_protocol", "backend", "protocol")] {
        if a.contains_key(k) {
            r[side][field] = protocol(text(a, k));
        }
    }
    for (k, side) in [("source_host", "frontend"), ("target_host", "backend")] {
        if a.contains_key(k) {
            r[side]["fqdn"] = json!(host_name(text(a, k), k)?);
        }
    }
    for (k, side) in [("source_port", "frontend"), ("target_port", "backend")] {
        if let Some(p) = a.get(k) {
            r[side]["port"] = p.clone();
        }
    }
    if let Some(d) = a.get("description") {
        r["description"] = d.clone();
    }
    if let Some(h) = a.get("hsts") {
        r["frontend"]["https"] = json!({"hsts": h});
    }
    if let Some(on) = a.get("websocket").and_then(Value::as_bool) {
        let mut l: Vec<Value> = list(&r, "customize_headers")
            .iter()
            .filter(|h| !h["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case("upgrade") || n.eq_ignore_ascii_case("connection")))
            .cloned()
            .collect();
        if on {
            l.extend([json!({"name": "Upgrade", "value": "$http_upgrade"}), json!({"name": "Connection", "value": "$connection_upgrade"})]);
        }
        r["customize_headers"] = json!(l);
    }
    if r["backend"]["fqdn"].as_str().unwrap_or("").is_empty()
        || num(&r["backend"]["port"]).unwrap_or(0) == 0
        || r["frontend"]["fqdn"].as_str().unwrap_or("").is_empty()
    {
        return Err(Fail::invalid("A rule needs source_host, target_host and target_port"));
    }
    Ok(r)
}
/// DSM's own addresses, which a rule must not take over.
fn same_source(a: &Value, b: &Value) -> bool {
    num(&a["frontend"]["port"]) == num(&b["frontend"]["port"])
        && a["frontend"]["fqdn"].as_str().unwrap_or("").eq_ignore_ascii_case(b["frontend"]["fqdn"].as_str().unwrap_or(""))
}
async fn proxy(c: &Client, op: &str, a: &Map<String, Value>) -> Result<Value, Fail> {
    let all = proxies(c).await?;
    match op {
        "list_reverse_proxies" => return Ok(page("rules", all.iter().map(proxy_view).collect(), a, 200)),
        "reverse_proxy_info" => {
            let r = proxy_of(&all, text(a, "rule"))?;
            let mut v = proxy_view(&r);
            v["timeouts"] = pick(&r, &["proxy_connect_timeout", "proxy_read_timeout", "proxy_send_timeout"]);
            v["headers"] = json!(list(&r, "customize_headers").iter().map(|h| h["name"].clone()).collect::<Vec<_>>());
            v["access_control"] = r["frontend"]["acl"].clone();
            return Ok(v);
        }
        "delete_reverse_proxy" => {
            let r = proxy_of(&all, text(a, "rule"))?;
            let id = r["UUID"].as_str().or(r["_key"].as_str()).unwrap_or("").to_string();
            c.call(PROXY, "delete", 1, &[("uuids", json!([id]))]).await?;
            if proxies(c).await?.iter().any(|x| x["UUID"] == id.as_str()) {
                return Err(Fail::new("synology", "The NAS answered, but the rule is still there."));
            }
            return Ok(json!({"removed": proxy_view(&r)}));
        }
        _ => {}
    }
    let old = if op == "update_reverse_proxy" { Some(proxy_of(&all, text(a, "rule"))?) } else { None };
    let new = proxy_rule(old.as_ref(), a)?;
    if all.iter().any(|r| same_source(r, &new) && old.as_ref().is_none_or(|o| o["UUID"] != r["UUID"])) {
        return Err(Fail::new("exists", "There is a rule for this host and port already."));
    }
    c.call(PROXY, if old.is_some() { "update" } else { "create" }, 1, &[("entry", new.clone())]).await?;
    let now = proxies(c).await?;
    now.iter().find(|r| same_source(r, &new)).map(proxy_view).ok_or_else(|| Fail::new("synology", "The NAS answered, but the rule is not there."))
}

// ---- certificates ----

/// `Mar  3 12:00:00 2027 GMT`
fn cert_time(v: &Value) -> Option<i64> {
    let s = v.as_str()?.split_whitespace().collect::<Vec<_>>().join(" ");
    chrono::NaiveDateTime::parse_from_str(s.trim_end_matches(" GMT"), "%b %d %H:%M:%S %Y").ok().map(|t| t.and_utc().timestamp())
}
fn certificate(x: &Value) -> Value {
    let end = cert_time(&x["valid_till"]);
    json!({"id": x["id"], "description": x["desc"], "name": x["subject"]["common_name"], "other_names": x["subject"]["sub_alt_name"], "issuer": x["issuer"]["organization"].as_str().or(x["issuer"]["common_name"].as_str()),
        "default": x["is_default"], "renews_itself": x["renewable"], "ends_at": end.map(|t| t * 1000), "days_left": end.map(|t| (t - now_ms() / 1000).div_euclid(86_400)), "services": list(x, "services").len()})
}

async fn logs(c: &Client, a: &Map<String, Value>) -> Result<Value, Fail> {
    let n = |k: &str, d: i64| a.get(k).and_then(Value::as_i64).unwrap_or(d);
    let p = [
        ("start", json!(n("offset", 0))),
        ("limit", json!(n("limit", 50))),
        ("target", json!("LOCAL")),
        ("logtype", json!("system")),
        ("dir", json!("desc")),
        ("keyword", json!(text(a, "filter"))),
        ("level", json!(text(a, "level"))),
        ("date_from", json!(when(text(a, "from"))?.unwrap_or(0))),
        ("date_to", json!(when(text(a, "until"))?.unwrap_or(0))),
    ];
    let v = c.call("SYNO.Core.SyslogClient.Log", "list", 1, &p).await?;
    Ok(
        json!({"total": v["total"], "entries": list(&v, "items").iter().map(|e| json!({"time": e["time"], "level": e["level"], "who": e["who"], "text": e["descr"]})).collect::<Vec<_>>()}),
    )
}

/// One read-only look at an optional app. Each line is a request that its package is known to answer.
async fn app(c: &Client, which: &str) -> Result<Value, Fail> {
    let (api, method, known, params): (&str, &str, u32, Vec<(&str, Value)>) = match which {
        "cloud_sync" => ("SYNO.CloudSync", "list_conn", 1, vec![("is_tray", json!(false)), ("group_by", json!("group_by_user"))]),
        "vpn" => (
            "SYNO.VPNServer.Management.Connection",
            "enum",
            1,
            vec![("sort", json!("login_time")), ("dir", json!("DESC")), ("start", json!(0)), ("limit", json!(100))],
        ),
        "web_station" => ("SYNO.WebStation.Status", "get", 1, vec![]),
        "log_center" => ("SYNO.Core.SyslogClient.Status", "cnt_get", 1, vec![]),
        "active_insight" => ("SYNO.ActiveInsight.Package", "get_status", 2, vec![]),
        "note_station" => ("SYNO.NoteStation.Notebook", "list", 2, vec![]),
        _ => ("SYNO.Virtualization.API.Guest", "list", 1, vec![]),
    };
    let mut v = c.call(api, method, known, &params).await?;
    without_secrets(&mut v);
    Ok(json!({"app": which, "answer": v}))
}

async fn run_inner(ctx: &Ctx<'_>, c: &Arc<Client>, op: &str, a: &Map<String, Value>) -> Result<Value, Fail> {
    let n = |k: &str, d: i64| a.get(k).and_then(Value::as_i64).unwrap_or(d);
    Ok(match op {
        "discover_capabilities" => {
            let apis = c.apis();
            let f = features(&apis);
            let t = ctx.h.target.load();
            let there = |on: bool| FEATURES.iter().filter(|x| (f[x.0] == true) == on).map(|x| x.1).collect::<Vec<_>>();
            json!({"apis": apis.len(), "available": there(true), "not_available": there(false), "experimental_functions": t.config.experimental, "camera_and_photo_pictures": t.config.media})
        }
        "app_status" => app(c, text(a, "app")).await?,
        "system_info" => {
            let i = c.call("SYNO.DSM.Info", "getinfo", 2, &[]).await?;
            let s = c.call("SYNO.Core.System", "info", 3, &[]).await.unwrap_or_default();
            let mut v = ctx.h.facts.load().as_ref().clone().unwrap_or_default();
            if let Some(o) = v.as_object_mut() {
                o.retain(|k, _| !matches!(k.as_str(), "features" | "apis" | "apis_at"));
            }
            v["uptime_seconds"] = json!(num(&i["uptime"]).or_else(|| uptime(&s["up_time"])));
            v["time"] = i["time"].clone();
            v["ntp_server"] = s["ntp_server"].clone();
            v["time_zone"] = s["time_zone_desc"].as_str().or(s["time_zone"].as_str()).into();
            v["usb_devices"] = json!(list(&s, "usb_dev").iter().map(|d| pick(d, &["cls", "producer", "product"])).collect::<Vec<_>>());
            v
        }
        "system_status" => {
            let mut v = usage(c).await?;
            if let Ok(h) = c.call("SYNO.Core.System.SystemHealth", "get", 1, &[]).await {
                v["health"] = pick(&h, &["hostname", "interfaces", "rule", "uptime"]);
            }
            if let Ok(s) = storage::load(c).await {
                v["alerts"] = json!(storage::alerts(&s));
            }
            v
        }
        "cpu_usage" => cpu(&load(c).await?),
        "memory_usage" => memory(&load(c).await?),
        "network_usage" => json!({"interfaces": traffic(&load(c).await?)}),
        "system_temperature" => {
            let i = c.call("SYNO.DSM.Info", "getinfo", 2, &[]).await?;
            let disks = storage::load(c)
                .await
                .map(|s| {
                    list(&s, "disks")
                        .iter()
                        .map(|d| json!({"name": d["longName"].as_str().or(d["name"].as_str()), "celsius": num(&d["temp"]).filter(|t| *t > 0)}))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            json!({"system_celsius": num(&i["temperature"]), "warning": i["temperature_warn"], "disks": disks})
        }
        "system_logs" => logs(c, a).await?,
        "notifications" => {
            let v = c.call("SYNO.Core.DSMNotify", "notify", 1, &[("action", json!("load")), ("lastRead", json!(0)), ("lastSeen", json!(0))]).await?;
            page("notifications", list(&v, "items").iter().map(|e| pick(e, &["time", "title", "msg", "level", "className"])).collect(), a, 50)
        }
        "connected_users" => {
            let v = c.call("SYNO.Core.CurrentConnection", "get", 1, &[]).await?;
            page(
                "connections",
                list(&v, "items")
                    .iter()
                    .map(|x| json!({"user": x["who"], "from": x["from"], "type": x["type"], "since": x["time"], "what": x["descr"]}))
                    .collect(),
                a,
                200,
            )
        }
        "reboot" | "shutdown" => {
            c.call("SYNO.Core.System", op, 3, &[("force", json!(false)), ("local", json!(true))]).await?;
            json!({"done": true, "note": if op == "reboot" { "The NAS restarts. It takes some minutes until it answers again." } else { "The NAS turns itself off." }})
        }
        "list_packages" => {
            let mut all = packages(c).await?;
            // Without the internet there is still the list of what is installed.
            let new = offers(c).await.unwrap_or_default();
            for p in &mut all {
                if let Some(v) = p["id"].as_str().and_then(|i| new.get(i)).filter(|v| p["version"] != v.as_str()) {
                    p["update"] = json!(v);
                }
            }
            page("packages", all, a, 200)
        }
        "package_status" => package(c, text(a, "package")).await?,
        "start_package" => control(c, a, true).await?,
        "stop_package" => control(c, a, false).await?,
        "network_interfaces" => {
            let v = c.call("SYNO.Core.Network.Interface", "list", 1, &[]).await?;
            let l = v.as_array().cloned().unwrap_or_else(|| list(&v, "interfaces").to_vec());
            json!({"interfaces": l.iter().map(|i| pick(i, &["ifname", "type", "ip", "mask", "status", "speed", "use_dhcp", "mac", "mtu"])).collect::<Vec<_>>()})
        }
        "network_settings" => {
            let v = c.call("SYNO.Core.Network", "get", 2, &[]).await?;
            pick(&v, &["server_name", "gateway", "v6gateway", "dns_primary", "dns_secondary", "dns_manual", "gateway_info", "use_dhcp_domain"])
        }
        "list_reverse_proxies" | "reverse_proxy_info" | "create_reverse_proxy" | "update_reverse_proxy" | "delete_reverse_proxy" => proxy(c, op, a).await?,
        "list_certificates" | "certificate_expiry" | "certificate_assignments" => {
            let v = c.call("SYNO.Core.Certificate.CRT", "list", 1, &[]).await?;
            let all = list(&v, "certificates");
            match op {
                "list_certificates" => json!({"certificates": all.iter().map(certificate).collect::<Vec<_>>()}),
                "certificate_expiry" => {
                    let days = n("days", 30);
                    let l: Vec<Value> = all.iter().map(certificate).filter(|x| x["days_left"].as_i64().is_some_and(|d| d <= days)).collect();
                    json!({"within_days": days, "checked": all.len(), "certificates": l})
                }
                _ => {
                    json!({"services": all.iter().flat_map(|x| list(x, "services").iter().map(|s| json!({"service": s["display_name"], "owner": s["owner"], "certificate": x["desc"].as_str().filter(|d| !d.is_empty()).or(x["subject"]["common_name"].as_str()), "certificate_id": x["id"]}))).collect::<Vec<_>>()})
                }
            }
        }
        _ => return Err(Fail::invalid("unknown operation")),
    })
}

pub(super) async fn run(ctx: &Ctx<'_>, c: &Arc<Client>, op: &str, a: &Map<String, Value>) -> Option<Result<Value, Fail>> {
    let mine = matches!(
        op,
        "discover_capabilities"
            | "app_status"
            | "system_info"
            | "system_status"
            | "cpu_usage"
            | "memory_usage"
            | "network_usage"
            | "system_temperature"
            | "system_logs"
            | "notifications"
            | "connected_users"
            | "reboot"
            | "shutdown"
            | "list_packages"
            | "package_status"
            | "start_package"
            | "stop_package"
            | "network_interfaces"
            | "network_settings"
            | "list_reverse_proxies"
            | "reverse_proxy_info"
            | "create_reverse_proxy"
            | "update_reverse_proxy"
            | "delete_reverse_proxy"
            | "list_certificates"
            | "certificate_expiry"
            | "certificate_assignments"
    );
    if !mine {
        return None;
    }
    Some(Box::pin(run_inner(ctx, c, op, a)).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times() {
        assert_eq!(when("2027-01-31T08:00:00Z").unwrap(), Some(1_801_382_400));
        assert_eq!(when("2027-01-31").unwrap(), Some(1_801_353_600));
        let ago = now_ms() / 1000 - when("2h").unwrap().unwrap();
        assert!((7199..=7201).contains(&ago));
        assert_eq!(when("").unwrap(), None);
        for bad in ["yesterday", "-2h", "h", "2w", "ö"] {
            assert!(when(bad).is_err(), "{bad}");
        }
        assert_eq!(uptime(&json!("100:01:05")), Some(360_065));
        assert_eq!(cert_time(&json!("Mar  3 12:00:00 2027 GMT")), Some(1_804_075_200));
    }

    #[test]
    fn load_is_added_up() {
        let u = json!({"cpu": {"user_load": 5, "system_load": 2, "other_load": 1, "1min_load": 50}, "memory": {"total_real": 4096, "avail_real": 1024, "cached": 512, "buffer": 512, "real_usage": 50, "total_swap": 10, "avail_swap": 4}});
        assert_eq!(cpu(&u)["percent"], 8);
        let m = memory(&u);
        assert_eq!((m["total"].as_i64(), m["used"].as_i64(), m["swap_used"].as_i64()), (Some(4 << 20), Some(2 << 20), Some(6 << 10)));
    }

    #[test]
    fn rules_keep_what_is_unknown() {
        let a = |v: Value| v.as_object().cloned().unwrap();
        let new = proxy_rule(None, &a(json!({"source_host": "a.example.com", "target_host": "localhost", "target_port": 8080, "websocket": true}))).unwrap();
        assert_eq!(
            (new["frontend"]["port"].as_i64(), new["frontend"]["protocol"].as_i64(), new["customize_headers"].as_array().unwrap().len()),
            (Some(443), Some(1), 2)
        );
        let mut old = new.clone();
        old["frontend"]["acl"] = json!("lan only");
        old["UUID"] = json!("u1");
        let changed = proxy_rule(Some(&old), &a(json!({"target_port": 9090, "websocket": false}))).unwrap();
        assert_eq!(
            (changed["frontend"]["acl"].as_str(), changed["UUID"].as_str(), changed["backend"]["port"].as_i64()),
            (Some("lan only"), Some("u1"), Some(9090))
        );
        assert!(changed["customize_headers"].as_array().unwrap().is_empty() && proxy_view(&old)["websocket"] == true);
        assert!(proxy_rule(None, &a(json!({"source_host": "a.example.com"}))).is_err());
        assert!(proxy_rule(None, &a(json!({"source_host": "a b", "target_host": "x", "target_port": 1}))).is_err());
    }
}
