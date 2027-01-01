//! Virtual machines: list, details, changes, power and snapshots.
use super::super::{page, text};
use super::{
    Client, Ctx, DsPath, Fail, Mor, Obj, allowed,
    disks::{self, Disk},
    host::{self, gb},
    power,
    xml::{Node, W},
};
use serde_json::{Map, Value, json};
use std::{sync::Arc, time::Duration};

pub(super) const MINUTES: Duration = Duration::from_secs(300);

pub(super) fn on(a: &Map<String, Value>, k: &str) -> bool {
    a.get(k) == Some(&Value::Bool(true))
}
pub(super) fn int(a: &Map<String, Value>, k: &str) -> Option<i64> {
    a.get(k).and_then(Value::as_i64)
}

/// Every machine with what the lists show.
pub(super) async fn rows(c: &Client) -> Result<Vec<Value>, Fail> {
    let paths = [
        "name",
        "summary.config",
        "summary.quickStats",
        "summary.runtime.powerState",
        "summary.runtime.question",
        "summary.guest",
        "summary.storage",
        "summary.overallStatus",
    ];
    let all = c.every("VirtualMachine", &paths).await?;
    let mut v: Vec<Value> = all
        .iter()
        .map(|o| {
            let n = |p: &str| o.int(p);
            let mut v = json!({
                "id": o.mor.id, "name": o.str("name"), "state": power(o.str("summary.runtime.powerState")), "guest": o.str("summary.config.guestFullName"),
                "cpus": n("summary.config.numCpu"), "memory_mb": n("summary.config.memorySizeMB"), "cpu_mhz": n("summary.quickStats.overallCpuUsage"),
                "memory_used_mb": n("summary.quickStats.hostMemoryUsage"), "memory_active_mb": n("summary.quickStats.guestMemoryUsage"),
                "storage_gb": n("summary.storage.committed").map(gb), "ip": o.opt("summary.guest.ipAddress"), "uptime_secs": n("summary.quickStats.uptimeSeconds"),
                "tools": o.opt("summary.guest.toolsRunningStatus").map(|t| t == "guestToolsRunning"),
            });
            if let Some(q) = o.opt("summary.runtime.question.text") {
                v["waits_for_answer"] = json!(q);
            }
            v
        })
        .collect();
    v.sort_by_key(|m| m["name"].as_str().unwrap_or("").to_lowercase());
    Ok(v)
}

async fn list(c: &Client, a: &Map<String, Value>) -> Result<Value, Fail> {
    let mut all = rows(c).await?;
    if let Some(s) = Some(text(a, "state")).filter(|s| !s.is_empty()) {
        all.retain(|m| m["state"] == s);
    }
    let by = match text(a, "sort") {
        "cpu" => "cpu_mhz",
        "memory" => "memory_used_mb",
        "storage" => "storage_gb",
        _ => "",
    };
    if !by.is_empty() {
        all.sort_by(|x, y| y[by].as_f64().unwrap_or(0.0).total_cmp(&x[by].as_f64().unwrap_or(0.0)));
    }
    Ok(page("machines", all, a, 50))
}

pub(super) fn devices(o: &Obj) -> Vec<&Node> {
    o.at("config.hardware").all("device").collect()
}
pub(super) fn label(d: &Node) -> &str {
    d.str("deviceInfo.label")
}
/// Whether a device is a network card, whatever its kind.
pub(super) fn is_nic(d: &Node) -> bool {
    matches!(
        d.ty.as_str(),
        "VirtualE1000"
            | "VirtualE1000e"
            | "VirtualVmxnet3"
            | "VirtualVmxnet2"
            | "VirtualVmxnet"
            | "VirtualPCNet32"
            | "VirtualSriovEthernetCard"
            | "VirtualVmxnet3Vrdma"
    )
}

async fn info(c: &Client, a: &Map<String, Value>) -> Result<Value, Fail> {
    let o = c
        .vm(
            text(a, "vm"),
            &[
                "config.guestFullName",
                "config.guestId",
                "config.version",
                "config.firmware",
                "config.annotation",
                "config.files.vmPathName",
                "config.hardware",
                "config.bootOptions",
                "config.uuid",
                "runtime.powerState",
                "runtime.bootTime",
                "runtime.question",
                "guest",
                "summary.quickStats",
                "summary.storage",
                "snapshot",
                "runtime.consolidationNeeded",
            ],
        )
        .await?;
    let dev = devices(&o);
    let nics: Vec<Value> = dev
        .iter()
        .filter(|d| is_nic(d))
        .map(|d| json!({"label": label(d), "kind": d.ty.trim_start_matches("Virtual").to_lowercase(), "mac": d.str("macAddress"), "network": d.opt("backing.deviceName").or(d.opt("deviceInfo.summary")), "connected": d.flag("connectable.connected"), "at_start": d.flag("connectable.startConnected")}))
        .collect();
    let cds: Vec<Value> = dev
        .iter()
        .filter(|d| d.ty == "VirtualCdrom")
        .map(|d| json!({"label": label(d), "image": d.opt("backing.fileName"), "connected": d.flag("connectable.connected")}))
        .collect();
    let mut v = json!({
        "id": o.mor.id, "name": o.str("name"), "state": power(o.str("runtime.powerState")), "guest": o.str("config.guestFullName"), "guest_id": o.str("config.guestId"),
        "cpus": o.int("config.hardware.numCPU"), "cores_per_socket": o.int("config.hardware.numCoresPerSocket"), "memory_mb": o.int("config.hardware.memoryMB"),
        "firmware": o.opt("config.firmware").unwrap_or("bios"), "hardware_version": o.str("config.version"), "uuid": o.str("config.uuid"), "file": o.str("config.files.vmPathName"), "notes": o.opt("config.annotation"),
        "disks": disks::of(&o).iter().map(Disk::view).collect::<Vec<_>>(), "network_cards": nics, "cd_drives": cds,
        "ip": o.opt("guest.ipAddress"), "hostname": o.opt("guest.hostName"), "tools": o.opt("guest.toolsRunningStatus").map(|t| t == "guestToolsRunning"),
        "cpu_mhz": o.int("summary.quickStats.overallCpuUsage"), "memory_used_mb": o.int("summary.quickStats.hostMemoryUsage"), "uptime_secs": o.int("summary.quickStats.uptimeSeconds"),
        "storage_gb": o.int("summary.storage.committed").map(gb), "snapshots": count(o.at("snapshot")), "disks_need_merging": o.flag("runtime.consolidationNeeded"),
    });
    if let Some(q) = o.opt("runtime.question.text") {
        v["waits_for_answer"] = json!(q);
    }
    Ok(v)
}

async fn guest(c: &Client, a: &Map<String, Value>) -> Result<Value, Fail> {
    let o = c.vm(text(a, "vm"), &["guest", "runtime.powerState"]).await?;
    let g = o.at("guest");
    let nets: Vec<Value> = g.all("net").map(|n| json!({"network": n.str("network"), "mac": n.str("macAddress"), "connected": n.flag("connected"), "addresses": n.all("ipAddress").map(|i| i.text.as_str()).collect::<Vec<_>>()})).collect();
    let disks: Vec<Value> =
        g.all("disk").map(|d| json!({"path": d.str("diskPath"), "size_gb": d.int("capacity").map(gb), "free_gb": d.int("freeSpace").map(gb)})).collect();
    let mut v = json!({"name": o.str("name"), "state": power(o.str("runtime.powerState")), "hostname": g.opt("hostName"), "system": g.opt("guestFullName"), "ip": g.opt("ipAddress"), "networks": nets, "disks": disks, "tools": g.opt("toolsRunningStatus").map(|t| t == "guestToolsRunning")});
    if v["tools"] != true {
        v["note"] = json!("VMware Tools do not run in this machine, so this may be old or empty.");
    }
    Ok(v)
}
async fn tools(c: &Client, a: &Map<String, Value>) -> Result<Value, Fail> {
    let o = c.vm(text(a, "vm"), &["guest", "config.tools"]).await?;
    Ok(
        json!({"name": o.str("name"), "running": o.str("guest.toolsRunningStatus") == "guestToolsRunning", "version": o.opt("guest.toolsVersion"), "version_state": o.opt("guest.toolsVersionStatus2").map(|s| s.trim_start_matches("guestTools")), "kind": o.opt("guest.toolsInstallType").or(o.opt("config.tools.toolsInstallType"))}),
    )
}

const COUNTERS: &[(&str, &str, f64)] = &[
    ("cpu.usage.average", "cpu_percent", 0.01),
    ("cpu.ready.summation", "cpu_wait_ms", 1.0),
    ("mem.usage.average", "memory_percent", 0.01),
    ("disk.usage.average", "disk_kbps", 1.0),
    ("net.usage.average", "network_kbps", 1.0),
];
async fn stats(c: &Client, a: &Map<String, Value>) -> Result<Value, Fail> {
    let o = c.vm(text(a, "vm"), &["runtime.powerState", "summary.quickStats"]).await?;
    if o.str("runtime.powerState") != "poweredOn" {
        return Ok(json!({"name": o.str("name"), "state": power(o.str("runtime.powerState")), "note": "Only running machines have numbers."}));
    }
    let pm = c.manager("perfManager")?;
    let ids = c
        .counters
        .get_or_try_init(|| async {
            let all = c.get(&pm, &["perfCounter"]).await?;
            Ok::<_, Fail>(
                all.at("perfCounter")
                    .kids
                    .iter()
                    .filter_map(|k| Some((format!("{}.{}.{}", k.str("groupInfo.key"), k.str("nameInfo.key"), k.str("rollupType")), k.int("key")?)))
                    .collect(),
            )
        })
        .await?;
    let want: Vec<(&str, f64, i64)> = COUNTERS.iter().filter_map(|k| Some((k.1, k.2, *ids.get(k.0)?))).collect();
    // 20 second samples of the last five minutes, which the host always keeps.
    let body = W::new(|w| {
        w.el("querySpec", |w| {
            w.mor("entity", &o.mor).t("maxSample", 15);
            want.iter().for_each(|k| {
                w.el("metricId", |w| {
                    w.t("counterId", k.2).t("instance", "");
                });
            });
            w.t("intervalId", 20).t("format", "normal");
        });
    });
    let r = c.call("QueryPerf", &pm, &body).await?;
    let series = r.at("returnval");
    let mut v = json!({"name": o.str("name"), "state": "on", "cpu_mhz": o.int("summary.quickStats.overallCpuUsage"), "memory_used_mb": o.int("summary.quickStats.hostMemoryUsage"), "memory_active_mb": o.int("summary.quickStats.guestMemoryUsage"), "uptime_secs": o.int("summary.quickStats.uptimeSeconds"), "seconds_between": 20});
    for (name, scale, id) in want {
        if let Some(s) = series.all("value").find(|s| s.int("id.counterId") == Some(id) && s.str("id.instance").is_empty()) {
            let n: Vec<f64> =
                s.all("value").filter_map(|x| x.text.parse::<f64>().ok()).filter(|x| *x >= 0.0).map(|x| (x * scale * 10.0).round() / 10.0).collect();
            let avg = if n.is_empty() { None } else { Some((n.iter().sum::<f64>() / n.len() as f64 * 10.0).round() / 10.0) };
            v[name] = json!({"now": n.last(), "average": avg, "highest": n.iter().copied().reduce(f64::max), "samples": n});
        }
    }
    Ok(v)
}

/// A new machine, before its disks have files.
pub(super) struct New<'a> {
    pub name: &'a str,
    pub guest: &'a str,
    pub cpus: i64,
    pub memory_mb: i64,
    pub disk_gb: i64,
    pub provisioning: &'a str,
    /// An existing disk to use in place of a new one.
    pub disk_file: Option<&'a DsPath>,
    pub store: &'a str,
    pub network: (&'a Mor, &'a str),
    pub efi: bool,
    pub notes: &'a str,
    pub images: &'a [DsPath],
    /// What the machine can read about itself, such as `guestinfo.userdata`.
    pub extra: &'a [(String, String)],
}
/// Windows brings drivers for these, and not for VMware's own.
fn hardware_for(guest: &str) -> (&'static str, &'static str) {
    if guest.to_lowercase().starts_with("win") { ("VirtualLsiLogicSASController", "VirtualE1000e") } else { ("ParaVirtualSCSIController", "VirtualVmxnet3") }
}
pub(super) fn create_spec(n: &New<'_>) -> String {
    let (scsi, nic) = hardware_for(n.guest);
    W::new(|w| {
        w.t("name", n.name).t("guestId", n.guest);
        if !n.notes.is_empty() {
            w.t("annotation", n.notes);
        }
        w.el("files", |w| {
            w.t("vmPathName", format!("[{}]", n.store));
        });
        w.el("tools", |w| {
            w.t("syncTimeWithHost", false);
        });
        w.t("numCPUs", n.cpus).t("numCoresPerSocket", if n.cpus <= 64 { n.cpus } else { 1 }).t("memoryMB", n.memory_mb);
        let mut add = |file: bool, ty: &str, f: &dyn Fn(&mut W)| {
            w.el("deviceChange", |w| {
                w.t("operation", "add");
                if file {
                    w.t("fileOperation", "create");
                }
                w.typed("device", ty, f);
            });
        };
        add(false, scsi, &|w| {
            w.t("key", 1000).t("busNumber", 0).t("sharedBus", "noSharing");
        });
        if n.disk_file.is_some() || n.disk_gb > 0 {
            add(n.disk_file.is_none(), "VirtualDisk", &|w| {
                disks::write_disk(w, -101, 1000, 0, n.disk_file.map_or_else(|| format!("[{}]", n.store), ToString::to_string), n.provisioning, n.disk_gb)
            });
        }
        // SATA for the CD drives: every system and both kinds of firmware start from it.
        add(false, "VirtualAHCIController", &|w| {
            w.t("key", 15000).t("busNumber", 0);
        });
        for (i, image) in n.images.iter().enumerate() {
            add(false, "VirtualCdrom", &|w| disks::write_cd(w, -200 - i as i64, 15000, i as i64, Some(image)));
        }
        if n.images.is_empty() {
            add(false, "VirtualCdrom", &|w| disks::write_cd(w, -200, 15000, 0, None));
        }
        add(false, nic, &|w| write_nic(w, n.network));
        for (k, v) in n.extra {
            w.el("extraConfig", |w| {
                w.t("key", k);
                w.typed("value", "xsd:string", |w| w.0.push_str(&quick_xml::escape::escape(v.as_str())));
            });
        }
        if n.efi {
            w.el("bootOptions", |w| {
                w.t("efiSecureBootEnabled", false);
            });
        }
        w.t("firmware", if n.efi { "efi" } else { "bios" });
    })
}
fn write_nic(w: &mut W, (net, name): (&Mor, &str)) {
    w.t("key", -300);
    w.typed("backing", "VirtualEthernetCardNetworkBackingInfo", |w| {
        w.t("deviceName", name).mor("network", net);
    });
    w.el("connectable", |w| {
        w.t("startConnected", true).t("allowGuestControl", true).t("connected", true);
    });
    w.t("addressType", "generated");
}

/// The network to use: the named one, `VM Network`, or the only one.
pub(super) async fn pick_network(c: &Client, asked: &str) -> Result<(Mor, String), Fail> {
    let all = host::network_objects(c).await?;
    let names = || all.iter().map(|n| n.str("name")).collect::<Vec<_>>().join(", ");
    let fit = match asked {
        "" => all.iter().find(|n| n.str("name") == "VM Network").or(all.first().filter(|_| all.len() == 1)),
        n => all.iter().find(|o| o.str("name") == n),
    };
    fit.map(|n| (n.mor.clone(), n.str("name").to_string())).ok_or_else(|| Fail::new("not_found", format!("Choose one of these networks: {}", names())))
}
/// The datastore to use: the named one, or the one with the most free space, and what is free there in bytes.
pub(super) async fn pick_store(c: &Client, asked: &str, need_gb: i64) -> Result<String, Fail> {
    let all = host::stores(c).await?;
    let usable = all.iter().filter(|s| s["accessible"] == true);
    let fit = match asked {
        "" => usable.max_by_key(|s| s["free"].as_i64()),
        n => usable.into_iter().find(|s| s["name"] == n),
    };
    let s = fit.ok_or_else(|| {
        Fail::new("not_found", format!("Choose one of these datastores: {}", all.iter().filter_map(|s| s["name"].as_str()).collect::<Vec<_>>().join(", ")))
    })?;
    let free = s["free"].as_i64().unwrap_or(0) >> 30;
    if need_gb > 0 && free < need_gb {
        return Err(Fail::new("no_space", format!("{} has {free} GB free, and this needs about {need_gb} GB.", s["name"].as_str().unwrap_or(""))));
    }
    Ok(s["name"].as_str().unwrap_or("").to_string())
}

pub(super) fn valid_name(n: &str) -> Result<&str, Fail> {
    let n = n.trim();
    if n.is_empty()
        || n.chars().count() > 80
        || n.starts_with('.')
        || n.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | '[' | ']' | '%' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
    {
        return Err(Fail::invalid("A machine's name has 1 to 80 characters and none of / \\ [ ] % : * ? \" < > |"));
    }
    Ok(n)
}
pub(super) async fn free_name(c: &Client, n: &str) -> Result<(), Fail> {
    if c.every("VirtualMachine", &["name"]).await?.iter().any(|o| o.str("name").eq_ignore_ascii_case(n)) {
        return Err(Fail::new("exists", format!("There is a machine called {n} already.")));
    }
    Ok(())
}
pub(super) async fn create(c: &Client, n: &New<'_>, ct: &tokio_util::sync::CancellationToken) -> Result<Mor, Fail> {
    let body = W::new(|w| {
        w.el("config", |w| w.0.push_str(&create_spec(n)));
        w.mor("pool", &c.place.pool).mor("host", &c.place.host);
    });
    let r = c.task("CreateVM_Task", &c.place.vm_folder, &body, ct, MINUTES, |_| {}).await?;
    Mor::of(&r).ok_or_else(|| Fail::new("vmware", "The host did not say which machine it made."))
}
async fn create_empty(ctx: &Ctx<'_>, c: &Client, a: &Map<String, Value>) -> Result<Value, Fail> {
    let name = valid_name(text(a, "name"))?;
    free_name(c, name).await?;
    let disk = int(a, "disk_gb").unwrap_or(20);
    let thin = Some(text(a, "provisioning")).filter(|p| !p.is_empty()).unwrap_or("thin");
    let store = pick_store(c, text(a, "datastore"), if thin == "thin" { 1 } else { disk }).await?;
    let (net, net_name) = pick_network(c, text(a, "network")).await?;
    let images = match text(a, "iso") {
        "" => vec![],
        p => vec![allowed(ctx, p)?],
    };
    let guest = text(a, "guest");
    if !guest.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(Fail::invalid("guest must be one of VMware's names, such as ubuntu64Guest"));
    }
    let new = New {
        name,
        guest,
        cpus: int(a, "cpus").unwrap_or(2),
        memory_mb: int(a, "memory_mb").unwrap_or(2048) / 4 * 4,
        disk_gb: disk,
        provisioning: thin,
        disk_file: None,
        store: &store,
        network: (&net, &net_name),
        efi: text(a, "firmware") == "efi",
        notes: text(a, "notes"),
        images: &images,
        extra: &[],
    };
    let vm = create(c, &new, ctx.ct).await?;
    Ok(json!({"id": vm.id, "name": name, "datastore": store, "network": net_name, "state": "off"}))
}

/// Changes a machine's settings. `body` holds the changed parts in the order of `VirtualMachineConfigSpec`.
pub(super) async fn reconfigure(ctx: &Ctx<'_>, c: &Client, vm: &Mor, body: &str) -> Result<(), Fail> {
    let b = W::new(|w| {
        w.el("spec", |w| w.0.push_str(body));
    });
    c.task("ReconfigVM_Task", vm, &b, ctx.ct, MINUTES, |_| {}).await?;
    Ok(())
}

async fn change_power(ctx: &Ctx<'_>, c: &Client, op: &str, a: &Map<String, Value>) -> Result<Value, Fail> {
    let o = c.vm(text(a, "vm"), &["runtime.powerState", "guest.toolsRunningStatus"]).await?;
    let (state, force) = (power(o.str("runtime.powerState")), on(a, "force"));
    let (method, goal, guest) = match op {
        "start_vm" if state == "on" => return Ok(json!({"name": o.str("name"), "state": "on", "changed": false})),
        "resume_vm" if state != "suspended" => return Err(Fail::new("wrong_state", format!("{} is {state}, not suspended.", o.str("name")))),
        "start_vm" | "resume_vm" => ("PowerOnVM_Task", "on", false),
        "stop_vm" if state == "off" => return Ok(json!({"name": o.str("name"), "state": "off", "changed": false})),
        "stop_vm" if force => ("PowerOffVM_Task", "off", false),
        "stop_vm" => ("ShutdownGuest", "off", true),
        "restart_vm" if force => ("ResetVM_Task", "on", false),
        "restart_vm" => ("RebootGuest", "on", true),
        _ => ("SuspendVM_Task", "suspended", false),
    };
    if !guest {
        // ESXi without vCenter takes the host from where the machine is.
        c.task(method, &o.mor, "", ctx.ct, MINUTES, |_| {}).await?;
        return Ok(json!({"name": o.str("name"), "state": goal, "changed": true}));
    }
    if state != "on" {
        return Err(Fail::new("wrong_state", format!("{} is {state}.", o.str("name"))));
    }
    c.call(method, &o.mor, "").await?;
    if goal == "on" {
        return Ok(json!({"name": o.str("name"), "accepted": true, "note": "Its system restarts."}));
    }
    // The system takes its time. The answer says what was reached, not what was hoped for.
    let until = tokio::time::Instant::now() + ctx.timeout.min(Duration::from_secs(90));
    while tokio::time::Instant::now() < until {
        if power(c.get(&o.mor, &["runtime.powerState"]).await?.str("runtime.powerState")) == "off" {
            return Ok(json!({"name": o.str("name"), "state": "off", "changed": true}));
        }
        tokio::select! {
            () = tokio::time::sleep(Duration::from_secs(1)) => {}
            () = ctx.ct.cancelled() => break,
        }
    }
    Ok(
        json!({"name": o.str("name"), "state": "on", "accepted": true, "note": "Its system was asked to shut down and is still working on it. Look again in a minute."}),
    )
}

/// Starts a machine with the host, or stops doing that.
pub(super) async fn autostart(c: &Client, vm: &Mor, enabled: bool, delay: i64) -> Result<(), Fail> {
    let h = c.get(&c.place.host, &["configManager.autoStartManager"]).await?;
    let m = Mor::of(h.at("configManager.autoStartManager")).ok_or_else(|| Fail::new("unsupported", "The account cannot change what starts with the host."))?;
    let body = W::new(|w| {
        w.el("spec", |w| {
            if enabled {
                // Without the host's own switch nothing starts, whatever the machines say.
                w.el("defaults", |w| {
                    w.t("enabled", true);
                });
            }
            w.el("powerInfo", |w| {
                w.mor("key", vm).t("startOrder", -1).t("startDelay", if delay > 0 { delay } else { -1 }).t("waitForHeartbeat", "systemDefault");
                w.t("startAction", if enabled { "powerOn" } else { "none" }).t("stopDelay", -1).t("stopAction", "systemDefault");
            });
        });
    });
    c.call("ReconfigureAutostart", &m, &body).await?;
    Ok(())
}

// ---- snapshots ----

fn count(n: &Node) -> usize {
    fn all(n: &Node, k: &str) -> usize {
        n.all(k).map(|s| 1 + all(s, "childSnapshotList")).sum()
    }
    all(n, "rootSnapshotList")
}
fn tree(n: &Node, k: &str, current: &str) -> Vec<Value> {
    n.all(k)
        .map(|s| {
            let mut v = json!({"id": s.str("snapshot"), "name": s.str("name"), "notes": s.opt("description"), "created_at": s.str("createTime"), "machine_was": power(s.str("state")), "current": s.str("snapshot") == current});
            let below = tree(s, "childSnapshotList", current);
            if !below.is_empty() {
                v["below"] = json!(below);
            }
            v
        })
        .collect()
}
fn find_snapshot(o: &Obj, asked: &str) -> Result<Mor, Fail> {
    fn walk<'a>(n: &'a Node, k: &str, out: &mut Vec<&'a Node>) {
        for s in n.all(if k == "root" { "rootSnapshotList" } else { "childSnapshotList" }) {
            out.push(s);
            walk(s, "child", out);
        }
    }
    let mut all = vec![];
    walk(o.at("snapshot"), "root", &mut all);
    let fit: Vec<&&Node> = match all.iter().find(|s| s.str("snapshot") == asked) {
        Some(s) => vec![s],
        None => all.iter().filter(|s| s.str("name") == asked).collect(),
    };
    match fit[..] {
        [one] => Ok(Mor::new("VirtualMachineSnapshot", one.str("snapshot"))),
        [] => Err(Fail::new("not_found", format!("{} has no snapshot \"{asked}\".", o.str("name")))),
        _ => Err(Fail::new(
            "ambiguous",
            format!("Several snapshots are called \"{asked}\". Use an id: {}", fit.iter().map(|s| s.str("snapshot")).collect::<Vec<_>>().join(", ")),
        )),
    }
}
async fn snapshots(ctx: &Ctx<'_>, c: &Client, op: &str, a: &Map<String, Value>) -> Result<Value, Fail> {
    if op == "list_snapshots" && text(a, "vm").is_empty() {
        let all = c.every("VirtualMachine", &["name", "snapshot"]).await?;
        let with: Vec<Value> = all
            .iter()
            .filter(|o| count(o.at("snapshot")) > 0)
            .map(|o| json!({"id": o.mor.id, "name": o.str("name"), "count": count(o.at("snapshot")), "snapshots": tree(o.at("snapshot"), "rootSnapshotList", o.str("snapshot.currentSnapshot"))}))
            .collect();
        return Ok(json!({"machines": with}));
    }
    let o = c.vm(text(a, "vm"), &["snapshot", "runtime.powerState"]).await?;
    let name = o.str("name");
    let long = Duration::from_secs(1800).min(ctx.timeout.max(MINUTES));
    match op {
        "list_snapshots" => Ok(
            json!({"name": name, "count": count(o.at("snapshot")), "snapshots": tree(o.at("snapshot"), "rootSnapshotList", o.str("snapshot.currentSnapshot"))}),
        ),
        "create_snapshot" => {
            let id = snapshot(c, &o.mor, text(a, "name"), text(a, "notes"), on(a, "memory"), on(a, "quiesce"), ctx.ct).await?;
            Ok(json!({"name": name, "snapshot_id": id.id, "created": true}))
        }
        "restore_snapshot" => {
            let s = find_snapshot(&o, text(a, "snapshot"))?;
            c.task("RevertToSnapshot_Task", &s, "", ctx.ct, long, |_| {}).await?;
            let now = c.get(&o.mor, &["runtime.powerState"]).await?;
            Ok(json!({"name": name, "restored": true, "state": power(now.str("runtime.powerState"))}))
        }
        "delete_snapshot" => {
            let s = find_snapshot(&o, text(a, "snapshot"))?;
            remove_snapshot(c, &s, on(a, "children"), ctx.ct).await?;
            Ok(json!({"name": name, "removed": true}))
        }
        _ => {
            c.task("ConsolidateVMDisks_Task", &o.mor, "", ctx.ct, long, |_| {}).await?;
            Ok(json!({"name": name, "consolidated": true}))
        }
    }
}
pub(super) async fn snapshot(
    c: &Client,
    vm: &Mor,
    name: &str,
    notes: &str,
    memory: bool,
    quiesce: bool,
    ct: &tokio_util::sync::CancellationToken,
) -> Result<Mor, Fail> {
    let body = W::new(|w| {
        w.t("name", name).t("description", notes).t("memory", memory).t("quiesce", quiesce);
    });
    let r = c.task("CreateSnapshot_Task", vm, &body, ct, Duration::from_secs(1800), |_| {}).await?;
    Mor::of(&r).ok_or_else(|| Fail::new("vmware", "The host did not say which snapshot it made."))
}
pub(super) async fn remove_snapshot(c: &Client, s: &Mor, children: bool, ct: &tokio_util::sync::CancellationToken) -> Result<(), Fail> {
    let body = W::new(|w| {
        w.t("removeChildren", children).t("consolidate", true);
    });
    c.task("RemoveSnapshot_Task", s, &body, ct, Duration::from_secs(4 * 3600), |_| {}).await?;
    Ok(())
}

async fn nic(ctx: &Ctx<'_>, c: &Client, a: &Map<String, Value>) -> Result<Value, Fail> {
    let o = c.vm(text(a, "vm"), &["config.hardware", "config.guestId"]).await?;
    let (action, name) = (text(a, "action"), o.str("name"));
    if action == "add" {
        let (net, net_name) = pick_network(c, text(a, "network")).await?;
        let body = W::new(|w| {
            w.el("deviceChange", |w| {
                w.t("operation", "add").typed("device", hardware_for(o.str("config.guestId")).1, |w| write_nic(w, (&net, &net_name)));
            });
        });
        reconfigure(ctx, c, &o.mor, &body).await?;
        return Ok(json!({"name": name, "added": true, "network": net_name}));
    }
    let all: Vec<&Node> = devices(&o).into_iter().filter(|d| is_nic(d)).collect();
    let asked = text(a, "nic");
    let card = match (asked, &all[..]) {
        ("", [one]) => *one,
        (l, _) => *all.iter().find(|d| label(d).eq_ignore_ascii_case(l)).ok_or_else(|| {
            Fail::new("not_found", format!("Choose a network card of {name}: {}", all.iter().map(|d| label(d)).collect::<Vec<_>>().join(", ")))
        })?,
    };
    let mut d = card.clone();
    d.name = "device".into();
    let mut network = None;
    match action {
        "move" => {
            if text(a, "network").is_empty() {
                return Err(Fail::invalid("network is missing"));
            }
            let (net, net_name) = pick_network(c, text(a, "network")).await?;
            let t = |name: &str, ty: &str, text: &str| Node { name: name.into(), ty: ty.into(), text: text.into(), kids: vec![] };
            let b = Node {
                name: "backing".into(),
                ty: "VirtualEthernetCardNetworkBackingInfo".into(),
                text: String::new(),
                kids: vec![t("deviceName", "", &net_name), t("network", &net.ty, &net.id)],
            };
            if let Some(old) = d.kids.iter_mut().find(|k| k.name == "backing") {
                *old = b;
            }
            network = Some(net_name);
        }
        "connect" | "disconnect" => set_connected(&mut d, action == "connect"),
        _ => {}
    }
    let body = W::new(|w| {
        w.el("deviceChange", |w| {
            w.t("operation", if action == "remove" { "remove" } else { "edit" });
            d.write(w);
        });
    });
    reconfigure(ctx, c, &o.mor, &body).await?;
    Ok(json!({"name": name, "nic": label(card), "done": action, "network": network}))
}
pub(super) fn set_connected(d: &mut Node, yes: bool) {
    if let Some(con) = d.kids.iter_mut().find(|k| k.name == "connectable") {
        for k in con.kids.iter_mut().filter(|k| matches!(k.name.as_str(), "connected" | "startConnected")) {
            k.text = yes.to_string();
        }
    }
}

pub(super) async fn must_be_off(c: &Client, asked: &str, paths: &[&str]) -> Result<Obj, Fail> {
    let mut p = vec!["runtime.powerState"];
    p.extend(paths);
    let o = c.vm(asked, &p).await?;
    if o.str("runtime.powerState") != "poweredOff" {
        return Err(Fail::new("wrong_state", format!("{} is {}. Turn it off first.", o.str("name"), power(o.str("runtime.powerState")))));
    }
    Ok(o)
}

pub(super) async fn run(ctx: &Ctx<'_>, c: &Arc<Client>, op: &str, a: &Map<String, Value>) -> Option<Result<Value, Fail>> {
    let vm = text(a, "vm");
    Some(match op {
        "list_vms" => list(c, a).await,
        "vm_info" => info(c, a).await,
        "vm_guest_info" => guest(c, a).await,
        "vm_tools_status" => tools(c, a).await,
        "vm_stats" => stats(c, a).await,
        "create_vm" => create_empty(ctx, c, a).await,
        "start_vm" | "stop_vm" | "restart_vm" | "suspend_vm" | "resume_vm" => change_power(ctx, c, op, a).await,
        "list_snapshots" | "create_snapshot" | "restore_snapshot" | "delete_snapshot" | "consolidate_disks" => snapshots(ctx, c, op, a).await,
        "manage_nic" => nic(ctx, c, a).await,
        "set_autostart" => {
            async {
                let o = c.vm(vm, &[]).await?;
                autostart(c, &o.mor, on(a, "enabled"), int(a, "delay_secs").unwrap_or(0)).await?;
                Ok(json!({"name": o.str("name"), "starts_with_host": on(a, "enabled")}))
            }
            .await
        }
        "set_cpu" => {
            async {
                let o = c.vm(vm, &[]).await?;
                let n = int(a, "cpus").unwrap_or(1);
                let per = int(a, "cores_per_socket");
                if per.is_some_and(|p| n % p != 0) {
                    return Err(Fail::invalid("cpus must be a multiple of cores_per_socket"));
                }
                reconfigure(
                    ctx,
                    c,
                    &o.mor,
                    &W::new(|w| {
                        w.t("numCPUs", n).maybe("numCoresPerSocket", per);
                    }),
                )
                .await?;
                Ok(json!({"name": o.str("name"), "cpus": n}))
            }
            .await
        }
        "set_ram" => {
            async {
                let o = c.vm(vm, &[]).await?;
                let n = int(a, "memory_mb").unwrap_or(0) / 4 * 4;
                reconfigure(
                    ctx,
                    c,
                    &o.mor,
                    &W::new(|w| {
                        w.t("memoryMB", n);
                    }),
                )
                .await?;
                Ok(json!({"name": o.str("name"), "memory_mb": n}))
            }
            .await
        }
        "update_vm" => {
            async {
                let o = c.vm(vm, &[]).await?;
                let new = match text(a, "new_name") {
                    "" => None,
                    n => Some(valid_name(n)?),
                };
                let notes = a.get("notes").and_then(Value::as_str);
                if new.is_none() && notes.is_none() {
                    return Err(Fail::invalid("new_name or notes is missing"));
                }
                if let Some(n) = new.filter(|n| !n.eq_ignore_ascii_case(o.str("name"))) {
                    free_name(c, n).await?;
                }
                reconfigure(
                    ctx,
                    c,
                    &o.mor,
                    &W::new(|w| {
                        w.maybe("name", new).maybe("annotation", notes);
                    }),
                )
                .await?;
                Ok(json!({"id": o.mor.id, "name": new.unwrap_or(o.str("name")), "changed": true}))
            }
            .await
        }
        "register_vm" => {
            async {
                let p = allowed(ctx, text(a, "path"))?;
                if !p.path.to_lowercase().ends_with(".vmx") {
                    return Err(Fail::invalid("path must be a .vmx file"));
                }
                let name = Some(text(a, "new_name")).filter(|n| !n.is_empty()).map(valid_name).transpose()?;
                let body = W::new(|w| {
                    w.t("path", &p).maybe("name", name).t("asTemplate", false).mor("pool", &c.place.pool).mor("host", &c.place.host);
                });
                let r = c.task("RegisterVM_Task", &c.place.vm_folder, &body, ctx.ct, MINUTES, |_| {}).await?;
                Ok(json!({"id": r.text, "path": p.to_string(), "registered": true}))
            }
            .await
        }
        "unregister_vm" => {
            async {
                let o = must_be_off(c, vm, &["config.files.vmPathName"]).await?;
                c.call("UnregisterVM", &o.mor, "").await?;
                Ok(json!({"name": o.str("name"), "unregistered": true, "files_stay_at": o.str("config.files.vmPathName")}))
            }
            .await
        }
        "delete_vm" => {
            async {
                let o = must_be_off(c, vm, &[]).await?;
                c.task("Destroy_Task", &o.mor, "", ctx.ct, MINUTES, |_| {}).await?;
                Ok(json!({"name": o.str("name"), "deleted": true}))
            }
            .await
        }
        _ => return None,
    })
}
