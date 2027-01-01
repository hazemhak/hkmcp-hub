//! The host itself: version, health, load, logs, networks and power.
use super::super::{page, text};
use super::{
    Client, Ctx, Fail, Mor, Obj, client,
    xml::{Node, W},
};
use serde_json::{Map, Value, json};
use std::{sync::Arc, time::Duration};

const GB: f64 = 1_073_741_824.0;
pub(super) fn gb(bytes: i64) -> f64 {
    (bytes as f64 / GB * 10.0).round() / 10.0
}
fn percent(part: f64, all: f64) -> Option<f64> {
    (all > 0.0).then(|| (part / all * 1000.0).round() / 10.0)
}
fn time(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(s).ok().map(|t| t.timestamp_millis())
}

/// Rights that decide which operations can work, and what they are for.
const RIGHTS: &[(&str, &str)] = &[
    ("VirtualMachine.Interact.PowerOn", "start machines"),
    ("VirtualMachine.Interact.PowerOff", "stop machines"),
    ("VirtualMachine.Inventory.Create", "create machines"),
    ("VirtualMachine.Inventory.Delete", "delete machines"),
    ("VirtualMachine.Config.Settings", "change machines"),
    ("VirtualMachine.State.CreateSnapshot", "take snapshots"),
    ("Datastore.FileManagement", "change files on datastores"),
    ("Host.Config.Network", "change networks"),
    ("Host.Config.Maintenance", "restart the host and use maintenance mode"),
    ("Global.Diagnostics", "read logs"),
];

pub async fn detect(ctx: &Ctx<'_>) -> Result<(), Fail> {
    let c = client(ctx).await?;
    let f = facts(&c).await?;
    ctx.n.keep_facts(ctx.h, &f).await;
    Ok(())
}
async fn facts(c: &Client) -> Result<Value, Fail> {
    let h = c.get(&c.place.host, &["name", "summary.hardware"]).await?;
    let hw = h.at("summary.hardware");
    // Both are only missing information when the account may not see them.
    let licence = licence(c).await.unwrap_or(Value::Null);
    let rights = rights(c).await.ok();
    Ok(json!({
        "os": c.about("fullName"), "version": c.about("version"), "build": c.about("build"), "api_version": c.about("apiVersion"), "speaks": c.version,
        "hostname": h.str("name"), "vendor": hw.str("vendor"), "model": hw.str("model"),
        "cpu_model": hw.str("cpuModel"), "cpu_cores": hw.int("numCpuCores"), "cpu_threads": hw.int("numCpuThreads"), "cpu_mhz": hw.int("cpuMhz"), "memory": hw.int("memorySize"),
        "license": licence, "rights": rights,
    }))
}
async fn licence(c: &Client) -> Result<Value, Fail> {
    let o = c.get(&c.manager("licenseManager")?, &["licenses"]).await?;
    // The evaluation is always in the list, but counts only when nothing else is there.
    let all: Vec<&Node> = o.at("licenses").kids.iter().collect();
    let l = all.iter().find(|l| !l.str("editionKey").eq_ignore_ascii_case("eval")).or(all.first());
    Ok(l.map_or(Value::Null, |l| {
        let features: Vec<&str> =
            l.all("properties").filter(|p| p.str("key") == "feature").map(|p| p.at("value").str("value")).filter(|v| !v.is_empty()).collect();
        json!({"name": l.str("name"), "edition": l.str("editionKey"), "features": features})
    }))
}
async fn rights(c: &Client) -> Result<Value, Fail> {
    let s = c.get(&c.manager("sessionManager")?, &["currentSession"]).await?;
    let body = W::new(|w| {
        w.mor("entity", &c.place.host).t("sessionId", s.at("currentSession").str("key"));
        RIGHTS.iter().for_each(|r| {
            w.t("privId", r.0);
        });
    });
    let r = c.call("HasPrivilegeOnEntity", &c.manager("authorizationManager")?, &body).await?;
    let has: Vec<bool> = r.all("returnval").map(|v| v.text == "true").collect();
    Ok(json!(RIGHTS.iter().zip(has).map(|(r, h)| (r.0.to_string(), json!(h))).collect::<Map<_, _>>()))
}
/// What will not work, for the dashboard.
pub fn limits(f: &Value) -> Vec<String> {
    let mut out = vec![];
    if f["license"]["edition"].as_str().is_some_and(|e| e.to_lowercase().contains("esxbasic") || e.to_lowercase().contains("hypervisor")) {
        out.push("This host has the free licence. Its API only allows looking, so machines cannot be started or changed from here.".into());
    }
    let missing: Vec<&str> = RIGHTS.iter().filter(|r| f["rights"][r.0] == false).map(|r| r.1).collect();
    if !missing.is_empty() {
        out.push(format!("The account may not: {}.", missing.join(", ")));
    }
    if f["version"].as_str().and_then(|v| v.split('.').next()?.parse::<u32>().ok()).is_some_and(|v| v < 6) {
        out.push("This version of ESXi is older than 6.0, which the hub was not made for.".into());
    }
    out
}

/// Load of the host in the form the dashboard's tables know from other servers.
pub async fn status(ctx: &Ctx<'_>) -> Result<Value, Fail> {
    let c = client(ctx).await?;
    usage(&c).await
}
async fn usage(c: &Client) -> Result<Value, Fail> {
    let h = c.get(&c.place.host, &["summary.hardware", "summary.quickStats", "runtime.bootTime"]).await?;
    let n = |p: &str| h.int(p).unwrap_or(0);
    let cpu = percent(n("summary.quickStats.overallCpuUsage") as f64, (n("summary.hardware.cpuMhz") * n("summary.hardware.numCpuCores")) as f64);
    let total = n("summary.hardware.memorySize");
    let used = n("summary.quickStats.overallMemoryUsage") << 20;
    let booted = time(h.str("runtime.bootTime"));
    let stores = stores(c).await?;
    let disks: Vec<Value> = stores
        .iter()
        .map(|s| json!({"mount": s["name"], "total": s["size"], "used": s["size"].as_i64().unwrap_or(0) - s["free"].as_i64().unwrap_or(0), "available": s["free"], "percent": s["percent"]}))
        .collect();
    Ok(json!({
        "cpu": {"percent": cpu, "threads": n("summary.hardware.numCpuThreads"), "used_mhz": n("summary.quickStats.overallCpuUsage")},
        "memory": {"total": total, "used": used, "available": (total - used).max(0), "percent": percent(used as f64, total as f64)},
        "disks": disks,
        "uptime": h.int("summary.quickStats.uptime").map(|s| json!({"seconds": s, "booted_at": booted})),
    }))
}

pub(super) async fn stores(c: &Client) -> Result<Vec<Value>, Fail> {
    let all = c.every("Datastore", &["summary"]).await?;
    let mut v: Vec<Value> = all
        .iter()
        .map(|d| {
            let (size, free) = (d.int("summary.capacity").unwrap_or(0), d.int("summary.freeSpace").unwrap_or(0));
            json!({"id": d.mor.id, "name": d.str("summary.name"), "type": d.str("summary.type"), "size": size, "free": free, "size_gb": gb(size), "free_gb": gb(free),
                "percent": percent((size - free) as f64, size as f64), "accessible": d.flag("summary.accessible"),
                "could_grow_gb": gb(d.int("summary.uncommitted").unwrap_or(0))})
        })
        .collect();
    v.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    Ok(v)
}

async fn sensors(c: &Client) -> Result<(Vec<Value>, Vec<Value>), Fail> {
    let h = c.get(&c.place.host, &["runtime.healthSystemRuntime"]).await?;
    let all: Vec<&Node> = h.at("runtime.healthSystemRuntime.systemHealthInfo").all("numericSensorInfo").collect();
    let hw = h.at("runtime.healthSystemRuntime.hardwareStatusInfo");
    let state = |n: &Node, k: &str| n.at(k).str("key").to_lowercase();
    let mut bad: Vec<Value> = all
        .iter()
        .filter(|s| matches!(state(s, "healthState").as_str(), "red" | "yellow"))
        .map(|s| json!({"name": s.str("name"), "state": state(s, "healthState"), "says": s.str("healthState.summary")}))
        .collect();
    for k in ["memoryStatusInfo", "cpuStatusInfo", "storageStatusInfo"] {
        bad.extend(
            hw.all(k)
                .filter(|s| matches!(state(s, "status").as_str(), "red" | "yellow"))
                .map(|s| json!({"name": s.str("name"), "state": state(s, "status"), "says": s.str("status.summary")})),
        );
    }
    let temps = all
        .iter()
        .filter(|s| s.str("sensorType").eq_ignore_ascii_case("temperature"))
        .filter_map(|s| {
            let v = s.int("currentReading")? as f64 * 10f64.powi(s.int("unitModifier").unwrap_or(0) as i32);
            Some(json!({"name": s.str("name"), "value": (v * 10.0).round() / 10.0, "unit": s.str("baseUnits"), "state": state(s, "healthState")}))
        })
        .collect();
    Ok((bad, temps))
}

pub(super) async fn run(ctx: &Ctx<'_>, c: &Arc<Client>, op: &str, a: &Map<String, Value>) -> Option<Result<Value, Fail>> {
    Some(match op {
        "host_info" => info(c).await,
        "host_status" => health(c).await,
        "resource_usage" => usage_with_machines(c).await,
        "hardware_info" => hardware(c).await,
        "host_logs" => logs(c, a).await,
        "host_maintenance" => maintenance(ctx, c, a).await,
        "host_reboot" | "host_shutdown" => host_power(ctx, c, op, a).await,
        "list_networks" => networks(c).await.map(|n| json!({"networks": n})),
        "list_switches" => switches(c).await,
        "manage_portgroup" => portgroup(c, a).await,
        "list_datastores" => stores(c).await.map(|s| json!({"datastores": s})),
        "task_status" => tasks(c, text(a, "task_id")).await,
        _ => return None,
    })
}

async fn info(c: &Client) -> Result<Value, Fail> {
    let mut f = facts(c).await?;
    f["limits"] = json!(limits(&f));
    Ok(f)
}

async fn health(c: &Client) -> Result<Value, Fail> {
    let h = c
        .get(
            &c.place.host,
            &[
                "overallStatus",
                "runtime.connectionState",
                "runtime.powerState",
                "runtime.inMaintenanceMode",
                "runtime.bootTime",
                "summary.rebootRequired",
                "configIssue",
            ],
        )
        .await?;
    let sensors = sensors(c).await;
    let full: Vec<Value> = stores(c).await?.into_iter().filter(|s| s["percent"].as_f64().is_some_and(|p| p >= 85.0) || s["accessible"] == false).collect();
    let issues: Vec<&str> = h.at("configIssue").kids.iter().filter_map(|i| i.opt("fullFormattedMessage")).collect();
    let mut v = json!({
        "status": h.str("overallStatus"), "connection": h.str("runtime.connectionState"), "maintenance": h.flag("runtime.inMaintenanceMode"), "booted_at": time(h.str("runtime.bootTime")),
        "restart_needed": h.flag("summary.rebootRequired"), "messages": issues, "full_datastores": full,
    });
    match sensors {
        Ok((bad, _)) => {
            v["sensor_problems"] = json!(bad);
            v["healthy"] = json!(bad.is_empty() && full.is_empty() && matches!(h.str("overallStatus"), "green" | "gray"));
        }
        Err(f) => v["sensors"] = json!(format!("not available: {}", f.message)),
    }
    Ok(v)
}

async fn usage_with_machines(c: &Client) -> Result<Value, Fail> {
    let mut v = usage(c).await?;
    let all = super::machines::rows(c).await?;
    let top = |k: &str| {
        let mut l: Vec<&Value> = all.iter().filter(|m| m[k].as_f64().is_some_and(|n| n > 0.0)).collect();
        l.sort_by(|a, b| b[k].as_f64().unwrap_or(0.0).total_cmp(&a[k].as_f64().unwrap_or(0.0)));
        l.iter().take(5).map(|m| json!({"name": m["name"], k: m[k]})).collect::<Vec<_>>()
    };
    v["machines"] =
        json!({"total": all.len(), "on": all.iter().filter(|m| m["state"] == "on").count(), "most_cpu": top("cpu_mhz"), "most_memory": top("memory_used_mb")});
    Ok(v)
}

async fn hardware(c: &Client) -> Result<Value, Fail> {
    let h = c
        .get(
            &c.place.host,
            &[
                "hardware.systemInfo",
                "hardware.cpuInfo",
                "hardware.cpuPkg",
                "hardware.memorySize",
                "hardware.biosInfo",
                "config.network.pnic",
                "config.storageDevice.hostBusAdapter",
                "config.storageDevice.scsiLun",
            ],
        )
        .await?;
    let pkg: Vec<Value> =
        h.at("hardware.cpuPkg").kids.iter().map(|p| json!({"model": p.str("description").trim(), "threads": p.all("threadId").count()})).collect();
    let nics: Vec<Value> = h
        .at("config.network.pnic")
        .kids
        .iter()
        .map(|n| json!({"name": n.str("device"), "mac": n.str("mac"), "driver": n.str("driver"), "mbit": n.int("linkSpeed.speedMb"), "up": !n.at("linkSpeed").is_none()}))
        .collect();
    let hba: Vec<Value> = h
        .at("config.storageDevice.hostBusAdapter")
        .kids
        .iter()
        .map(|n| json!({"name": n.str("device"), "model": n.str("model").trim(), "driver": n.str("driver"), "state": n.str("status")}))
        .collect();
    let disks: Vec<Value> = h
        .at("config.storageDevice.scsiLun")
        .kids
        .iter()
        .filter(|l| l.ty == "HostScsiDisk")
        .map(|l| {
            let bytes = l.int("capacity.block").unwrap_or(0) * l.int("capacity.blockSize").unwrap_or(0);
            json!({"name": l.str("displayName"), "vendor": l.str("vendor").trim(), "model": l.str("model").trim(), "size_gb": gb(bytes), "ssd": l.flag("ssd"), "state": l.all("operationalState").next().map(|s| s.text.clone())})
        })
        .collect();
    let (bad, temps) = sensors(c).await.unwrap_or_default();
    Ok(json!({
        "vendor": h.str("hardware.systemInfo.vendor"), "model": h.str("hardware.systemInfo.model"), "serial": h.at("hardware.systemInfo").opt("serialNumber"),
        "bios": {"version": h.str("hardware.biosInfo.biosVersion"), "date": h.str("hardware.biosInfo.releaseDate")},
        "cpu": {"sockets": h.int("hardware.cpuInfo.numCpuPackages"), "cores": h.int("hardware.cpuInfo.numCpuCores"), "threads": h.int("hardware.cpuInfo.numCpuThreads"), "mhz": h.int("hardware.cpuInfo.hz").map(|h| h / 1_000_000), "packages": pkg},
        "memory_gb": gb(h.int("hardware.memorySize").unwrap_or(0)), "network_cards": nics, "storage_adapters": hba, "disks": disks, "temperatures": temps, "sensor_problems": bad,
    }))
}

async fn logs(c: &Client, a: &Map<String, Value>) -> Result<Value, Fail> {
    let dm = c.manager("diagnosticManager")?;
    let log = text(a, "log");
    if log.is_empty() {
        let r = c
            .call(
                "QueryDescriptions",
                &dm,
                &W::new(|w| {
                    w.mor("host", &c.place.host);
                }),
            )
            .await?;
        return Ok(json!({"logs": r.all("returnval").map(|l| json!({"log": l.str("key"), "file": l.str("fileName")})).collect::<Vec<_>>()}));
    }
    let want = a.get("limit").and_then(Value::as_u64).unwrap_or(100) as i64;
    let find = text(a, "filter").to_lowercase();
    let read = |start: i64, lines: i64| {
        W::new(|w| {
            w.mor("host", &c.place.host).t("key", log).t("start", start).t("lines", lines);
        })
    };
    // A start behind the end answers with the number of lines and no text.
    let end = c.call("BrowseDiagnosticLog", &dm, &read(i32::MAX.into(), 1)).await?.at("returnval").int("lineEnd").unwrap_or(0);
    let span = if find.is_empty() { want } else { (want * 20).min(5000) };
    let r = c.call("BrowseDiagnosticLog", &dm, &read((end - span + 1).max(1), span)).await?;
    let mut lines: Vec<String> =
        r.at("returnval").all("lineText").map(|l| crate::logs::redact(&l.text)).filter(|l| find.is_empty() || l.to_lowercase().contains(&find)).collect();
    let skip = lines.len().saturating_sub(want as usize);
    lines.drain(..skip);
    Ok(json!({"log": log, "lines": lines, "searched_last": span, "total_lines": end}))
}

async fn maintenance(ctx: &Ctx<'_>, c: &Client, a: &Map<String, Value>) -> Result<Value, Fail> {
    let enter = a.get("enter") == Some(&Value::Bool(true));
    let h = c.get(&c.place.host, &["runtime.inMaintenanceMode"]).await?;
    if h.flag("runtime.inMaintenanceMode") == Some(enter) {
        return Ok(json!({"maintenance": enter, "changed": false}));
    }
    if enter {
        let on: Vec<String> =
            super::machines::rows(c).await?.iter().filter(|m| m["state"] == "on").filter_map(|m| m["name"].as_str().map(String::from)).collect();
        if !on.is_empty() {
            return Err(Fail::new("wrong_state", format!("These machines still run: {}. Stop them first.", on.join(", "))));
        }
    }
    let name = if enter { "EnterMaintenanceMode_Task" } else { "ExitMaintenanceMode_Task" };
    c.task(
        name,
        &c.place.host,
        &W::new(|w| {
            w.t("timeout", 120);
        }),
        ctx.ct,
        Duration::from_secs(150),
        |_| {},
    )
    .await?;
    Ok(json!({"maintenance": enter, "changed": true}))
}

async fn host_power(ctx: &Ctx<'_>, c: &Client, op: &str, a: &Map<String, Value>) -> Result<Value, Fail> {
    let force = a.get("force") == Some(&Value::Bool(true));
    let h = c.get(&c.place.host, &["runtime.inMaintenanceMode"]).await?;
    if !force && h.flag("runtime.inMaintenanceMode") != Some(true) {
        return Err(Fail::new("wrong_state", "The host is not in maintenance mode. Stop its machines and enter maintenance mode first, or use force."));
    }
    let name = if op == "host_reboot" { "RebootHost_Task" } else { "ShutdownHost_Task" };
    let body = W::new(|w| {
        w.t("force", force);
    });
    match c.task(name, &c.place.host, &body, ctx.ct, Duration::from_secs(20), |_| {}).await {
        // The host goes away before it can say that it is done.
        Ok(_) => {}
        Err(f) if matches!(f.code, "still_running" | "closed" | "timeout" | "refused" | "network" | "unreachable") => {}
        Err(f) => return Err(f),
    }
    Ok(
        json!({"accepted": true, "note": if op == "host_reboot" { "The host restarts. It can take several minutes until it answers again." } else { "The host turns itself off." }}),
    )
}

pub(super) async fn networks(c: &Client) -> Result<Vec<Value>, Fail> {
    let h = c.get(&c.place.host, &["config.network.portgroup"]).await?;
    let groups = h.at("config.network.portgroup");
    let nets = c.every("Network", &["name", "vm"]).await?;
    let mut out: Vec<Value> = nets
        .iter()
        .map(|n| {
            let g = groups.kids.iter().find(|g| g.str("spec.name") == n.str("name"));
            json!({"id": n.mor.id, "name": n.str("name"), "switch": g.map(|g| g.str("spec.vswitchName")), "vlan": g.and_then(|g| g.int("spec.vlanId")), "machines": n.at("vm").kids.len()})
        })
        .collect();
    // Port groups of the host's own services are no networks for machines.
    for g in &groups.kids {
        if !nets.iter().any(|n| n.str("name") == g.str("spec.name")) {
            out.push(json!({"name": g.str("spec.name"), "switch": g.str("spec.vswitchName"), "vlan": g.int("spec.vlanId"), "for_host": true}));
        }
    }
    Ok(out)
}
pub(super) async fn network_objects(c: &Client) -> Result<Vec<Obj>, Fail> {
    c.every("Network", &["name"]).await
}
async fn switches(c: &Client) -> Result<Value, Fail> {
    let h = c.get(&c.place.host, &["config.network.vswitch", "config.network.portgroup", "config.network.vnic"]).await?;
    let all: Vec<Value> = h
        .at("config.network.vswitch")
        .kids
        .iter()
        .map(|s| {
            let short = |v: &str| v.rsplit('-').next().unwrap_or("").to_string();
            let groups: Vec<&str> = h.at("config.network.portgroup").kids.iter().filter(|g| g.str("spec.vswitchName") == s.str("name")).map(|g| g.str("spec.name")).collect();
            json!({"name": s.str("name"), "ports": s.int("numPorts"), "free_ports": s.int("numPortsAvailable"), "mtu": s.int("mtu"), "network_cards": s.all("pnic").map(|p| short(&p.text)).collect::<Vec<_>>(), "portgroups": groups})
        })
        .collect();
    let vnic: Vec<Value> = h.at("config.network.vnic").kids.iter().map(|v| json!({"name": v.str("device"), "portgroup": v.str("portgroup"), "ip": v.str("spec.ip.ipAddress"), "mask": v.str("spec.ip.subnetMask"), "mac": v.str("spec.mac")})).collect();
    Ok(json!({"switches": all, "host_interfaces": vnic}))
}

async fn network_system(c: &Client) -> Result<Mor, Fail> {
    let h = c.get(&c.place.host, &["configManager.networkSystem"]).await?;
    Mor::of(h.at("configManager.networkSystem")).ok_or_else(|| Fail::new("unsupported", "The host's networks cannot be changed by this account."))
}
/// Adds a port group for machines. The switch keeps its own rules.
pub(super) async fn add_portgroup(c: &Client, name: &str, switch: &str, vlan: i64) -> Result<(), Fail> {
    let ns = network_system(c).await?;
    let body = W::new(|w| {
        w.el("portgrp", |w| {
            w.t("name", name).t("vlanId", vlan).t("vswitchName", switch).el("policy", |_| {});
        });
    });
    c.call("AddPortGroup", &ns, &body).await?;
    Ok(())
}
async fn portgroup(c: &Client, a: &Map<String, Value>) -> Result<Value, Fail> {
    let (name, action) = (text(a, "name"), text(a, "action"));
    let h = c.get(&c.place.host, &["config.network.portgroup", "config.network.vswitch", "config.network.vnic"]).await?;
    let old = h.at("config.network.portgroup").kids.iter().find(|g| g.str("spec.name") == name);
    let switches: Vec<&str> = h.at("config.network.vswitch").kids.iter().map(|s| s.str("name")).collect();
    let switch = Some(text(a, "switch")).filter(|s| !s.is_empty()).or(old.map(|o| o.str("spec.vswitchName"))).or(switches.first().copied()).unwrap_or("");
    if !switches.contains(&switch) {
        return Err(Fail::new("not_found", format!("There is no switch {switch}. This host has: {}", switches.join(", "))));
    }
    if action == "add" {
        if old.is_some() {
            return Err(Fail::new("exists", format!("There is a port group {name} already.")));
        }
        add_portgroup(c, name, switch, a.get("vlan").and_then(Value::as_i64).unwrap_or(0)).await?;
        return Ok(json!({"name": name, "switch": switch, "added": true}));
    }
    let old = old.ok_or_else(|| Fail::new("not_found", format!("There is no port group {name}.")))?;
    // Losing the host's own network would end this connection for good.
    if h.at("config.network.vnic").kids.iter().any(|v| v.str("portgroup") == name) {
        return Err(Fail::new(
            "refused_critical",
            format!("{name} carries the host's own network. Changing it could cut the host off, so the hub does not do it."),
        ));
    }
    let ns = network_system(c).await?;
    if action == "remove" {
        c.call(
            "RemovePortGroup",
            &ns,
            &W::new(|w| {
                w.t("pgName", name);
            }),
        )
        .await?;
        return Ok(json!({"name": name, "removed": true}));
    }
    let vlan = a.get("vlan").and_then(Value::as_i64).or(old.int("spec.vlanId")).unwrap_or(0);
    let body = W::new(|w| {
        w.t("pgName", name).el("portgrp", |w| {
            w.t("name", name).t("vlanId", vlan).t("vswitchName", switch);
            old.at("spec.policy").write(w);
        });
    });
    c.call("UpdatePortGroup", &ns, &body).await?;
    Ok(json!({"name": name, "switch": switch, "vlan": vlan, "changed": true}))
}

async fn tasks(c: &Client, id: &str) -> Result<Value, Fail> {
    let show = |o: &Obj| {
        let i = o.at("info");
        json!({"task_id": o.mor.id, "what": i.str("descriptionId"), "on": i.opt("entityName"), "state": i.str("state"), "percent": i.int("progress"), "error": i.at("error").opt("localizedMessage"),
            "started_at": i.opt("startTime").and_then(time), "ended_at": i.opt("completeTime").and_then(time)})
    };
    if !id.is_empty() {
        return Ok(show(&c.get(&Mor::new("Task", id), &["info"]).await?));
    }
    let m = c.get(&c.manager("taskManager")?, &["recentTask"]).await?;
    let list: Vec<Mor> = m.at("recentTask").kids.iter().filter_map(Mor::of).collect();
    // A task can be forgotten while it is looked at.
    let mut out = vec![];
    for t in list.iter().rev().take(30) {
        if let Ok(o) = c.get(t, &["info"]).await {
            out.push(show(&o));
        }
    }
    Ok(page("tasks", out, &Map::new(), 30))
}
