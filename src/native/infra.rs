//! Work that several devices take part in. Every part goes through the same rules as a call on that device alone, so a
//! device that is closed for AI apps stays out of everything here.
use super::{
    Caller, Ctx, Fail, From, JsonObject, Manager, Native, Seat, esxi, files,
    ops::{self, Op, Param, Ty, opt, req},
    synology,
    tasks::{Plan, Progress},
    text, texts,
    transfer::Source,
};
use crate::crypto;
use futures::{StreamExt, future::BoxFuture, stream};
use serde_json::{Map, Value, json};
use std::{collections::BTreeSet, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

pub const GROUPS: &[(&str, &str)] = &[
    ("infrastructure_status", "All servers, hosts and NAS devices at once: load, problems, backups and background work."),
    ("infrastructure_work", "Work between devices: copy files, build servers, back up servers. Runs in the background."),
];

const KINDS: &[&str] = &["ssh", "windows", "esxi", "synology"];
const SERVICE: Param = opt("service", Ty::One(KINDS), "Only devices of this service");
const DEVICES: Param = opt("devices", Ty::List(50), "Only these devices, by id or name");

#[rustfmt::skip]
pub const OPS: &[Op] = super::ops::ops![
    Infrastructure "infrastructure_overview" Workflows Monitoring true No Low None "Load of every device you may use: processor, memory and storage side by side." &[SERVICE, DEVICES], [("infrastructure_status", "overview", &[])];
    Infrastructure "infrastructure_health_check" Workflows Monitoring true No Low None "Looks for problems on every device you may use: unreachable, full, failing disks, failed backups, certificates that run out." &[SERVICE, DEVICES], [("infrastructure_status", "health", &[])];
    Infrastructure "infrastructure_backup_status" Workflows Monitoring true No Low None "Backup tasks of every NAS and backups made by the hub, with their last result." &[DEVICES], [("infrastructure_status", "backups", &[])];
    Infrastructure "infrastructure_job_status" Workflows Monitoring true No Low None "Progress and report of background work on any device. Without an id, lists it." &[opt("job_id", Ty::Text(80), "Id of the background work")], [("infrastructure_status", "jobs", &[])];
    Infrastructure "infrastructure_transfer_file" Workflows Operator false Overwrite Medium None "Copy a file from one device to another, whatever their services are. Checks the free space first and the copy afterwards."
        &[req("from", Ty::Text(100), "Device that has the file, by id or name"), req("from_path", Ty::Text(4096), "Path there. ESXi: [datastore] folder/file. NAS: /share/folder/file"),
          req("to", Ty::Text(100), "Device that gets the file"), req("to_path", Ty::Text(4096), "Path there. With a / at the end the name stays the same"),
          opt("overwrite", Ty::Bool, "Replace an existing file. Needs approval"), opt("verify", Ty::Bool, "Read the copy again and compare. On when missing")], [("infrastructure_work", "transfer_file", &[])];
    Infrastructure "infrastructure_provision_vm" Workflows Administrator false No High None "Build a server from nothing on the given ESXi host, or on the one with the most free memory. The host's own rules ask for approval."
        esxi::tools::PROVISION, [("infrastructure_work", "provision_vm", &[])];
    Infrastructure "infrastructure_backup_server" Workflows Operator false No Medium None "Pack folders of a Linux server, or the Compose files of its containers, and keep them on a Synology NAS."
        &[req("server", Ty::Text(100), "Linux server of the SSH Manager, by id or name"), req("nas", Ty::Text(100), "Synology NAS, by id or name"), req("folder", Ty::Text(1024), "Folder there, such as /backup/servers"),
          opt("paths", Ty::List(50), "Full paths of files and folders to keep"), opt("docker", Ty::Bool, "Also the Compose files and .env files of every project")], [("infrastructure_work", "backup_server", &[])];
    Infrastructure "infrastructure_cancel_job" Workflows Operator false No Medium None "Cancel background work that you started." &[req("job_id", Ty::Text(80), "Id of the background work")], [("infrastructure_work", "cancel_job", &[])];
];

#[derive(Clone)]
struct Device {
    id: String,
    name: String,
    manager: Manager,
    state: Value,
}

impl Native {
    /// The devices a caller may know about, over all services.
    fn devices(&self, caller: &Caller) -> Vec<Device> {
        let mut all: Vec<Device> = Manager::ALL
            .iter()
            .filter(|m| **m != Manager::Infrastructure && self.on(**m))
            .flat_map(|m| self.hosts(*m))
            .filter_map(|h| {
                let t = h.target.load();
                let state = json!(h.status.lock().unwrap().state);
                self.visible(caller, &t.id).then(|| Device { id: t.id.clone(), name: t.name.clone(), manager: t.manager, state })
            })
            .collect();
        all.sort_by(|a, b| a.manager.as_str().cmp(b.manager.as_str()).then(a.name.cmp(&b.name)));
        all
    }
    fn device(&self, caller: &Caller, asked: &str) -> Result<Device, Fail> {
        let mut fit: Vec<Device> = self.devices(caller).into_iter().filter(|d| d.id == asked || d.name.eq_ignore_ascii_case(asked)).collect();
        if let Some(i) = fit.iter().position(|d| d.id == asked) {
            return Ok(fit.swap_remove(i));
        }
        match fit.len() {
            0 => Err(Fail::new("not_found", format!("There is no device \"{asked}\", or it is turned off. Ask for the overview first."))),
            1 => Ok(fit.remove(0)),
            _ => Err(Fail::invalid(format!(
                "Several devices are called {asked}. Use the id: {}.",
                fit.iter().map(|d| format!("{} ({})", d.id, d.manager.as_str())).collect::<Vec<_>>().join(", ")
            ))),
        }
    }
    fn chosen(&self, caller: &Caller, a: &Map<String, Value>) -> Result<Vec<Device>, Fail> {
        let names = texts(a, "devices");
        let mut all = self.devices(caller);
        for n in &names {
            self.device(caller, n)?;
        }
        let service = text(a, "service");
        all.retain(|d| {
            (service.is_empty() || d.manager.as_str() == service) && (names.is_empty() || names.iter().any(|n| d.id == *n || d.name.eq_ignore_ascii_case(n)))
        });
        Ok(all)
    }
    /// One reading operation on a device, by the device's own rules.
    async fn look(self: &Arc<Self>, caller: &Caller, op: &str, d: &Device, ct: &CancellationToken) -> Result<Value, Fail> {
        let op = ops::find(op).ok_or_else(|| Fail::internal(format!("no operation {op}")))?;
        let mut args = JsonObject::new();
        args.insert(op.target_param().map_or("device_id", |p| p.name).into(), json!(d.id));
        match tokio::time::timeout(Duration::from_secs(30), self.call_within(caller, op, args, ct)).await {
            Ok(r) => r,
            Err(_) => Err(Fail::new("timeout", "No answer within 30 seconds.")),
        }
    }
}

fn load_op(m: Manager) -> &'static str {
    match m {
        Manager::Ssh => "ssh_system_status",
        Manager::Windows => "windows_system_status",
        Manager::Esxi => "esxi_resource_usage",
        _ => "synology_system_status",
    }
}
fn head(d: &Device) -> Value {
    json!({"id": d.id, "name": d.name, "service": d.manager.as_str()})
}

async fn overview(n: &Arc<Native>, caller: &Caller, a: &Map<String, Value>, ct: &CancellationToken) -> Result<Value, Fail> {
    let all = n.chosen(caller, a)?;
    let rows: Vec<Value> = stream::iter(all.into_iter().map(|d| async move {
        let mut v = head(&d);
        match n.look(caller, load_op(d.manager), &d, ct).await {
            Ok(s) => {
                v["state"] = json!("online");
                v["cpu_percent"] = s["cpu"]["percent"].clone();
                v["memory"] = json!({"total": s["memory"]["total"], "percent": s["memory"]["percent"]});
                v["storage"] = json!(
                    s["disks"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|x| json!({"name": x["mount"], "total": x["total"], "free": x["available"], "percent": x["percent"]}))
                        .collect::<Vec<_>>()
                );
                v["uptime_seconds"] = s["uptime"]["seconds"].clone();
                if let Some(m) = s["machines"].as_object() {
                    v["machines"] = json!({"total": m.get("total"), "on": m.get("on")});
                }
            }
            Err(f) => {
                v["state"] = if f.code == "not_allowed" { d.state.clone() } else { json!("no answer") };
                v["error"] = json!(f.message);
            }
        }
        v
    }))
    .buffered(8)
    .collect()
    .await;
    let sum = |k: &str| rows.iter().flat_map(|r| r["storage"].as_array().into_iter().flatten()).filter_map(|s| s[k].as_i64()).sum::<i64>();
    Ok(
        json!({"total": rows.len(), "online": rows.iter().filter(|r| r["state"] == "online").count(), "storage": {"total": sum("total"), "free": sum("free")}, "devices": rows}),
    )
}

/// What is wrong in the load of a device, in words.
fn judge(s: &Value) -> Vec<(bool, String)> {
    let mut out = vec![];
    for d in s["disks"].as_array().into_iter().flatten() {
        if let Some(p) = d["percent"].as_f64().filter(|p| *p >= 85.0) {
            out.push((p >= 95.0, format!("{} is {p}% full", d["mount"].as_str().unwrap_or("A disk"))));
        }
    }
    if let Some(p) = s["memory"]["percent"].as_f64().filter(|p| *p >= 92.0) {
        out.push((p >= 98.0, format!("Memory is {p}% used")));
    }
    if let Some(p) = s["cpu"]["percent"].as_f64().filter(|p| *p >= 95.0) {
        out.push((false, format!("The processor is {p}% busy right now")));
    }
    if s["reboot_required"] == true {
        out.push((false, "A restart is needed to finish updates".into()));
    }
    out
}

async fn check_up(n: &Arc<Native>, caller: &Caller, d: Device, ct: &CancellationToken) -> Value {
    let d = &d;
    let mut v = head(d);
    let (mut bad, mut unknown): (Vec<(bool, String)>, Vec<String>) = (vec![], vec![]);
    match n.look(caller, load_op(d.manager), d, ct).await {
        Ok(s) => {
            bad.extend(judge(&s));
            for x in s["alerts"].as_array().into_iter().flatten() {
                let what = x["text"].as_str().or(x["message"].as_str()).map_or_else(|| x.to_string(), str::to_string);
                if !bad.iter().any(|b| b.1 == what) {
                    bad.push((true, what));
                }
            }
        }
        Err(f) if f.code == "not_allowed" => unknown.push(f.message),
        Err(f) => {
            v["status"] = json!("critical");
            v["problems"] = json!([format!("No answer: {}", f.message)]);
            return v;
        }
    }
    let mut more = |what: &str, r: Result<Value, Fail>, read: &dyn Fn(&Value, &mut Vec<(bool, String)>)| match r {
        Ok(s) => read(&s, &mut bad),
        Err(f) => unknown.push(format!("{what}: {}", f.message)),
    };
    match d.manager {
        Manager::Esxi => more("Sensors", n.look(caller, "esxi_host_status", d, ct).await, &|s, bad| {
            match s["status"].as_str() {
                Some("red") => bad.push((true, "The host itself reports a serious problem".into())),
                Some("yellow") => bad.push((false, "The host itself reports a warning".into())),
                _ => {}
            }
            if s["maintenance"] == true {
                bad.push((false, "The host is in maintenance mode".into()));
            }
            for x in s["sensor_problems"].as_array().into_iter().flatten() {
                bad.push((true, format!("Sensor: {}", x["name"].as_str().map_or_else(|| x.to_string(), str::to_string))));
            }
            bad.extend(s["messages"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|m| (false, m.to_string())));
        }),
        Manager::Synology => {
            let (b, c) = tokio::join!(n.look(caller, "synology_list_backup_tasks", d, ct), n.look(caller, "synology_certificate_expiry", d, ct));
            more("Backups", b, &|s, bad| {
                bad.extend(
                    s["tasks"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|t| failed_backup(t))
                        .map(|t| (true, format!("The backup {} failed the last time", t["name"].as_str().unwrap_or("?")))),
                )
            });
            more("Certificates", c, &|s, bad| {
                for x in s["certificates"].as_array().into_iter().flatten() {
                    let days = x["days_left"].as_i64().unwrap_or(0);
                    let name = x["name"].as_str().or(x["common_name"].as_str()).unwrap_or("?");
                    bad.push((
                        days < 7,
                        if days < 0 { format!("The certificate {name} has run out") } else { format!("The certificate {name} runs out in {days} days") },
                    ));
                }
            });
        }
        _ => {}
    }
    v["status"] = json!(if bad.iter().any(|b| b.0) {
        "critical"
    } else if !bad.is_empty() {
        "warning"
    } else if unknown.is_empty() {
        "ok"
    } else {
        "partly checked"
    });
    v["problems"] = json!(bad.into_iter().map(|b| b.1).collect::<Vec<_>>());
    if !unknown.is_empty() {
        v["not_checked"] = json!(unknown);
    }
    v
}
/// DSM says "done" or "none" when all is well, and has many words for the rest.
fn failed_backup(t: &Value) -> bool {
    t["last_result"].as_str().is_some_and(|r| !matches!(r, "" | "done" | "none" | "success" | "backingup" | "waiting" | "resuming" | "preparing"))
}

async fn backups(n: &Arc<Native>, caller: &Caller, a: &Map<String, Value>, ct: &CancellationToken) -> Result<Value, Fail> {
    let all = n.chosen(caller, a)?;
    let boxes: Vec<Device> = all.iter().filter(|d| d.manager == Manager::Synology).cloned().collect();
    let nas: Vec<Value> = stream::iter(boxes.into_iter().map(|d| async move {
        let mut v = head(&d);
        match n.look(caller, "synology_list_backup_tasks", &d, ct).await {
            Ok(s) => {
                v["failed"] = json!(s["tasks"].as_array().into_iter().flatten().filter(|t| failed_backup(t)).count());
                v["tasks"] = s["tasks"].clone();
            }
            Err(f) => v["error"] = json!(f.message),
        }
        v
    }))
    .buffered(8)
    .collect()
    .await;
    let mut made = vec![];
    for kind in ["esxi_backup", "infra_backup"] {
        let v = n.show_tasks(caller, kind, "", "").await?;
        made.extend(
            v["jobs"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|j| a.get("devices").is_none() || all.iter().any(|d| j["devices"].as_array().is_some_and(|l| l.iter().any(|x| *x == json!(d.name)))))
                .cloned(),
        );
    }
    made.sort_by_key(|j| -j["started_at"].as_i64().unwrap_or(0));
    made.truncate(20);
    Ok(json!({"nas": nas, "made_by_the_hub": made}))
}

// ---- files ----

pub fn base(p: &str) -> &str {
    p.rsplit(['/', '\\', ']']).next().unwrap_or("").trim()
}
/// Opens a file on any device. The reader checks the folders that are allowed there.
pub async fn open(ctx: &Ctx<'_>, path: &str) -> Result<Source, Fail> {
    match ctx.h.target.load().manager {
        Manager::Esxi => esxi::read_file(ctx, &*esxi::client(ctx).await?, path).await,
        Manager::Synology => synology::files::open(ctx, &*synology::client(ctx).await?, path).await,
        _ => {
            let (_, size, r) = ctx.files().reader(path, 0).await?;
            Ok(Source { size, stream: tokio_util::io::ReaderStream::with_capacity(r, 256 << 10).boxed() })
        }
    }
}
/// Free bytes where a file is about to go. Nothing when the device does not say.
async fn room(ctx: &Ctx<'_>, path: &str) -> Option<i64> {
    match ctx.h.target.load().manager {
        Manager::Ssh => {
            const FREE: &str =
                "d=$(dirname -- \"$P\")\nwhile [ ! -e \"$d\" ] && [ \"$d\" != / ]; do d=$(dirname -- \"$d\"); done\ndf -Pk -- \"$d\" | awk 'NR==2{print $4}'";
            let o = ctx.n.sh(ctx.h, FREE, &[("P", path)], Duration::from_secs(20), ctx.ct).await.ok()?;
            String::from_utf8_lossy(&o.stdout).trim().parse::<i64>().ok().map(|k| k * 1024)
        }
        Manager::Windows => {
            let v = super::windows::run(ctx, "disk_usage", &Map::new()).await.ok()?;
            let drive = path.get(..2)?.to_uppercase();
            v["disks"].as_array()?.iter().find(|d| d["mount"].as_str().is_some_and(|m| m.to_uppercase().starts_with(&drive)))?["available"].as_i64()
        }
        Manager::Synology => synology::free(&*synology::client(ctx).await.ok()?, path).await,
        // The ESXi part checks it itself.
        _ => None,
    }
}
pub async fn store(ctx: &Ctx<'_>, path: &str, overwrite: bool, data: Source) -> Result<Value, Fail> {
    if let Some(free) = room(ctx, path).await
        && data.size as i64 > free
    {
        return Err(Fail::new(
            "no_space",
            format!("{} has only {} MB free there, and the file has {} MB.", ctx.h.target.load().name, free >> 20, data.size >> 20),
        ));
    }
    match ctx.h.target.load().manager {
        Manager::Esxi => esxi::write_file(ctx, &*esxi::client(ctx).await?, path, overwrite, data).await,
        Manager::Synology => synology::files::store(ctx, &*synology::client(ctx).await?, path, overwrite, data).await,
        _ => {
            let size = data.size;
            ctx.files().write(path, overwrite, false, Box::new(tokio_util::io::StreamReader::new(data.stream)), size).await
        }
    }
}
/// Reads a file from the device again and returns its checksum.
async fn sum_of(s: &Seat, path: &str, p: &Progress, from: i64, to: i64) -> Result<String, Fail> {
    let data = open(&s.ctx(), path).await?;
    let size = data.size;
    if size == 0 {
        return Ok(crypto::sha256_hex(""));
    }
    let (mut data, m) = data.watched(p.task.ct.clone());
    let _follow = p.follow(m.clone(), size, from, to);
    while let Some(b) = data.stream.next().await {
        b.map_err(|e| Fail::new("closed", format!("The copy could not be read again: {e}")))?;
    }
    m.sha256().ok_or_else(|| Fail::new("incomplete", "The copy is shorter than it should be."))
}
/// Copies one file, and compares it afterwards.
async fn copy(p: &Progress, data: Source, to: &Seat, path: &str, overwrite: bool, verify: bool, (a, b): (i64, i64)) -> Result<Value, Fail> {
    let size = data.size;
    let middle = if verify { a + (b - a) * 6 / 10 } else { b };
    let (data, m) = data.watched(p.task.ct.clone());
    let done = {
        let _follow = p.follow(m.clone(), size, a, middle);
        store(&to.ctx(), path, overwrite, data).await
    };
    if let Err(f) = done {
        // A cancelled transfer shows as a broken connection on some devices.
        p.check()?;
        return Err(f);
    }
    let sum = if size == 0 { Some(crypto::sha256_hex("")) } else { m.sha256() };
    let mut v = json!({"path": path, "size": size, "sha256": sum});
    if verify {
        p.step("Comparing the copy", middle).await?;
        if Some(sum_of(to, path, p, middle, b).await?) != sum {
            return Err(Fail::new("incomplete", format!("The copy {path} is not the same as the original. Delete it and try again.")));
        }
        v["verified"] = json!(true);
    }
    Ok(v)
}

fn read_op(m: Manager) -> String {
    format!("{}_download{}", m.as_str(), if m.api() { "_file" } else { "" })
}
fn write_op(m: Manager) -> String {
    format!("{}_upload{}", m.as_str(), if m.api() { "_file" } else { "" })
}

async fn transfer(n: &Arc<Native>, caller: &Caller, a: &Map<String, Value>, ct: &CancellationToken) -> Result<Value, Fail> {
    let (from, to) = (n.device(caller, text(a, "from"))?, n.device(caller, text(a, "to"))?);
    let fp = files::parse(from.manager, text(a, "from_path"))?;
    let name = base(&fp).to_string();
    if name.is_empty() {
        return Err(Fail::invalid("from_path needs a file name"));
    }
    let mut tp = text(a, "to_path").to_string();
    if tp.ends_with(['/', '\\', ']']) {
        tp = format!("{tp}{}{name}", if tp.ends_with(']') { " " } else { "" });
    }
    let tp = files::parse(to.manager, &tp)?;
    if from.id == to.id && fp == tp {
        return Err(Fail::invalid("Both are the same file"));
    }
    let overwrite = a.get("overwrite") == Some(&Value::Bool(true));
    let verify = a.get("verify") != Some(&Value::Bool(false));
    let src = n.seat(caller, &read_op(from.manager), &from.id, &fp, ct).await?;
    let dst = n.seat_for(caller, &write_op(to.manager), &to.id, json!({"path": tp, "overwrite": overwrite}), ct).await?;
    // Mistakes in the path show at once and not in the background.
    drop(open(&src.ctx(), &fp).await?);
    let plan = Plan {
        kind: "infra_transfer",
        title: format!("Copy {name} from {} to {}", from.name, to.name),
        hosts: &[src.h.clone(), dst.h.clone()],
        input: json!({"from_path": fp, "to_path": tp}),
    };
    n.begin(caller, plan, move |p| async move {
        let (src, dst) = (src.with(&p.task.ct), dst.with(&p.task.ct));
        p.step("Copying", 1).await?;
        copy(&p, open(&src.ctx(), &fp).await?, &dst, &tp, overwrite, verify, (1, 99)).await
    })
    .await
}

// ---- copies of servers ----

/// Compose files of every project, and the .env next to each.
const COMPOSE: &str = r#"command -v docker >/dev/null 2>&1 || { echo "Docker is not installed" >&2; exit 3; }
docker compose ls -a --format json"#;
const PRESENT: &str = "printf '%s\\n' \"$L\" | while IFS= read -r f; do [ -f \"$f\" ] && printf '%s\\n' \"$f\"; done; exit 0";
/// Packs the list into a folder of its own that only this account can read. Says where, and how large it is.
const PACK: &str = r#"umask 077
need=$(printf '%s\n' "$L" | while IFS= read -r f; do du -sk -- "$f" 2>/dev/null; done | awk '{s+=$1} END {print s+0}')
free=$(df -Pk "${TMPDIR:-/tmp}" | awk 'NR==2{print $4}')
[ "$need" -lt "$free" ] || { echo "The temporary folder has too little space: $need KB are needed and $free KB are free" >&2; exit 4; }
d=$(mktemp -d "${TMPDIR:-/tmp}/hkmcp-backup.XXXXXX") || exit 5
printf '%s\n' "$L" > "$d/list"
tar -czf "$d/data.tar.gz" -T "$d/list" 2> "$d/said"
r=$?
if [ "$r" -gt 1 ]; then grep -v 'Removing leading' "$d/said" | head -n 3 >&2; rm -rf -- "$d"; exit 6; fi
echo "$d"
wc -c < "$d/data.tar.gz"
tar -tzf "$d/data.tar.gz" | wc -l
echo "$r""#;
/// Only ever removes what [`PACK`] made.
const CLEAN: &str = "case \"$D\" in */hkmcp-backup.??????) rm -rf -- \"$D\" ;; esac";

async fn lines(s: &Seat, script: &str, vars: &[(&str, &str)], secs: u64, what: &str) -> Result<Vec<String>, Fail> {
    let ctx = s.ctx();
    let o = ctx.n.sh(ctx.h, script, vars, Duration::from_secs(secs), ctx.ct).await?;
    if o.timed_out {
        return Err(Fail::new("timeout", format!("The server did not {what} in time.")));
    }
    if o.exit != Some(0) {
        return Err(Fail::new("failed", format!("The server could not {what}: {}", crate::logs::redact(String::from_utf8_lossy(&o.stderr).trim()))));
    }
    Ok(String::from_utf8_lossy(&o.stdout).lines().map(str::to_string).collect())
}
fn compose_files(out: &str) -> BTreeSet<String> {
    let v: Value = serde_json::from_str(out).unwrap_or_default();
    let mut all = BTreeSet::new();
    for p in v.as_array().into_iter().flatten() {
        for f in p["ConfigFiles"].as_str().unwrap_or("").split(',').filter(|f| f.starts_with('/')) {
            all.insert(f.to_string());
            if let Some((dir, _)) = f.rsplit_once('/') {
                all.insert(format!("{dir}/.env"));
            }
        }
    }
    all
}

async fn backup_server(n: &Arc<Native>, caller: &Caller, a: &Map<String, Value>, ct: &CancellationToken) -> Result<Value, Fail> {
    let (d, nas) = (n.device(caller, text(a, "server"))?, n.device(caller, text(a, "nas"))?);
    if d.manager != Manager::Ssh {
        return Err(Fail::invalid(
            "Only servers of the SSH Manager can be packed. Machines of ESXi have their own backup, and single files of Windows can be copied with transfer_file.",
        ));
    }
    if nas.manager != Manager::Synology {
        return Err(Fail::invalid(format!("{} is not a Synology NAS", nas.name)));
    }
    let asked = texts(a, "paths");
    let docker = a.get("docker") == Some(&Value::Bool(true));
    if asked.is_empty() && !docker {
        return Err(Fail::invalid("Say what to keep: paths, docker, or both"));
    }
    // Each path by the server's own rules.
    let op = read_op(Manager::Ssh);
    let mut src = None;
    for p in asked.iter().copied().chain(docker.then_some("")) {
        src = Some(n.seat(caller, &op, &d.id, p, ct).await?);
    }
    let src = src.ok_or_else(|| Fail::internal("no path"))?;
    let mut list = BTreeSet::new();
    for p in &asked {
        list.insert(src.ctx().files().existing(p).await?);
    }
    let mut left_out = vec![];
    if docker {
        let found = compose_files(&lines(&src, COMPOSE, &[], 60, "list its Compose projects").await?.join("\n"));
        let found = found.into_iter().filter(|f| !f.contains('\n')).collect::<Vec<_>>().join("\n");
        for f in lines(&src, PRESENT, &[("L", &found)], 60, "look for the Compose files").await? {
            match src.ctx().files().existing(&f).await {
                Ok(r) => drop(list.insert(r)),
                Err(e) => left_out.push(format!("{f}: {}", e.message)),
            }
        }
    }
    if list.is_empty() {
        return Err(Fail::new(
            "not_found",
            if left_out.is_empty() {
                "There are no Compose projects on this server.".into()
            } else {
                format!("None of the Compose files may be read. {}", left_out.join(" "))
            },
        ));
    }
    if list.iter().any(|p| p.contains('\n') || p == "/") {
        return Err(Fail::invalid("Name the folders to keep, not the whole server"));
    }
    let folder = text(a, "folder").trim_end_matches('/').to_string();
    let safe: String = d.name.chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '_' }).collect();
    let target = format!("{folder}/{safe}-{}.tar.gz", chrono::Utc::now().format("%Y%m%d-%H%M%S"));
    let dst = n.seat(caller, &write_op(Manager::Synology), &nas.id, &target, ct).await?;
    synology::files::must_be_folder(&dst.ctx(), &*synology::client(&dst.ctx()).await?, &folder).await?;
    let plan = Plan {
        kind: "infra_backup",
        title: format!("Back up {} to {}", d.name, nas.name),
        hosts: &[src.h.clone(), dst.h.clone()],
        input: json!({"paths": list, "file": target}),
    };
    n.begin(caller, plan, move |p| async move {
        let (src, dst) = (src.with(&p.task.ct), dst.with(&p.task.ct));
        p.step("Packing", 2).await?;
        let list: Vec<String> = list.into_iter().collect();
        let out = lines(&src, PACK, &[("L", &list.join("\n"))], 3600, "pack the files").await?;
        let [dir, size, entries, said] = out.as_slice() else { return Err(Fail::internal("the packing script answered something else")) };
        let work = async {
            let size: u64 = size.trim().parse().map_err(Fail::internal)?;
            p.step("Copying to the NAS", 30).await?;
            let f =
                p.n.sftp(&src.h)
                    .await?
                    .open(format!("{dir}/data.tar.gz"))
                    .await
                    .map_err(|e| Fail::new("closed", format!("The packed file could not be read: {e}")))?;
            let data = Source { size, stream: tokio_util::io::ReaderStream::with_capacity(f, 256 << 10).boxed() };
            let mut v = copy(&p, data, &dst, &target, false, true, (30, 98)).await?;
            let sum = format!("{}  {}\n", v["sha256"].as_str().unwrap_or(""), base(&target));
            store(&dst.ctx(), &format!("{target}.sha256"), false, Source::bytes(sum)).await?;
            v["entries"] = json!(entries.trim().parse::<u64>().ok());
            v["paths"] = json!(list);
            if said.trim() == "1" {
                v["warning"] = json!("Some files changed while they were packed. Stop the programs that write to them for an exact copy.");
            }
            if !left_out.is_empty() {
                v["left_out"] = json!(left_out);
            }
            Ok(v)
        };
        let r = work.await;
        // Also after a cancellation, so with its own token.
        let _ = lines(&src.clone().with(&CancellationToken::new()), CLEAN, &[("D", dir)], 60, "clean up").await;
        r
    })
    .await
}

async fn provision(n: &Arc<Native>, caller: &Caller, a: &Map<String, Value>, ct: &CancellationToken) -> Result<Value, Fail> {
    let op = ops::find("esxi_provision_vm").ok_or_else(|| Fail::internal("no operation"))?;
    let mut args = a.clone();
    let host = match args.remove("host").and_then(|v| v.as_str().map(str::to_string)) {
        Some(h) => n.device(caller, &h)?,
        None => {
            let mut best: Option<(i64, Device)> = None;
            for d in n.devices(caller).into_iter().filter(|d| d.manager == Manager::Esxi) {
                let free = n.look(caller, "esxi_resource_usage", &d, ct).await.ok().and_then(|v| v["memory"]["available"].as_i64()).unwrap_or(-1);
                if free >= 0 && best.as_ref().is_none_or(|b| free > b.0) {
                    best = Some((free, d));
                }
            }
            best.ok_or_else(|| Fail::new("not_found", "There is no ESXi host that answers and that you may use."))?.1
        }
    };
    if host.manager != Manager::Esxi {
        return Err(Fail::invalid(format!("{} is not an ESXi host", host.name)));
    }
    args.insert("device_id".into(), json!(host.id));
    let mut v = n.call_within(caller, op, args, ct).await?;
    v["host"] = json!(host.name);
    Ok(v)
}

/// Boxed, because a part of this work is a call of its own.
pub fn run<'a>(
    n: &'a Arc<Native>,
    caller: &'a Caller,
    op: &'a str,
    a: &'a Map<String, Value>,
    ct: &'a CancellationToken,
) -> BoxFuture<'a, Result<Value, Fail>> {
    Box::pin(run_inner(n, caller, op, a, ct))
}
async fn run_inner(n: &Arc<Native>, caller: &Caller, op: &str, a: &Map<String, Value>, ct: &CancellationToken) -> Result<Value, Fail> {
    match op {
        "overview" => overview(n, caller, a, ct).await,
        "health_check" => {
            let all = n.chosen(caller, a)?;
            let rows: Vec<Value> = stream::iter(all.into_iter().map(|d| check_up(n, caller, d, ct))).buffered(8).collect().await;
            let count = |s: &str| rows.iter().filter(|r| r["status"] == s).count();
            Ok(
                json!({"checked": rows.len(), "ok": count("ok"), "warning": count("warning"), "critical": count("critical"), "partly_checked": count("partly checked"), "devices": rows}),
            )
        }
        "backup_status" => backups(n, caller, a, ct).await,
        "job_status" => n.show_tasks(caller, "", text(a, "job_id"), "").await,
        "cancel_job" => n.cancel_task(caller, "", text(a, "job_id")).await,
        "transfer_file" => transfer(n, caller, a, ct).await,
        "provision_vm" => provision(n, caller, a, ct).await,
        "backup_server" if caller.from == From::Viewer => Err(Fail::new("not_allowed", "Viewers cannot start backups.")),
        "backup_server" => backup_server(n, caller, a, ct).await,
        _ => Err(Fail::invalid("unknown operation")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn problems() {
        let s = json!({"disks": [{"mount": "/", "percent": 97.0}, {"mount": "/d", "percent": 86}, {"mount": "/e", "percent": 20}], "memory": {"percent": 50}, "cpu": {"percent": 99.0}});
        let j = judge(&s);
        assert_eq!(j.iter().map(|x| x.0).collect::<Vec<_>>(), [true, false, false]);
        assert!(judge(&json!({})).is_empty());
        assert!(failed_backup(&json!({"last_result": "failed"})) && !failed_backup(&json!({"last_result": "done"})) && !failed_backup(&json!({})));
    }

    #[test]
    fn names_and_compose() {
        assert_eq!(
            (base("/a/b.iso"), base("[store] x/b.iso"), base("[store] b.iso"), base("C:\\x\\b.iso"), base("/a/")),
            ("b.iso", "b.iso", "b.iso", "b.iso", "")
        );
        let f = compose_files(
            r#"[{"Name":"a","Status":"running(1)","ConfigFiles":"/srv/a/compose.yml,/srv/a/more.yml"},{"Name":"b","ConfigFiles":"relative.yml"}]"#,
        );
        assert_eq!(f.into_iter().collect::<Vec<_>>(), ["/srv/a/.env", "/srv/a/compose.yml", "/srv/a/more.yml"]);
    }
}
