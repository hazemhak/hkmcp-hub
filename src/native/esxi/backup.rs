//! Copies of whole machines on a Synology NAS, made with VMware's own export.
//!
//! A backup is a folder with `machine.json` and the disks in VMware's compressed format, cut into pieces. The pieces keep
//! the hub's memory small and have a checksum each. `machine.json` is written last, so a folder without it is no backup.
use super::super::{
    Seat, synology,
    tasks::{Plan, Progress},
    text,
    transfer::Source,
};
use super::{
    Client, Ctx, DsPath, Fail, Mor, Obj, client,
    disks::{self, copied_spec},
    machines::{self, free_name, pick_network, pick_store, valid_name},
    nfc::Lease,
    power,
    xml::W,
};
use bytes::{Bytes, BytesMut};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::Digest;
use std::{sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

const PIECE: usize = 64 << 20;

#[derive(Serialize, Deserialize)]
pub(super) struct Manifest {
    format: u32,
    name: String,
    host: String,
    created_at: i64,
    /// How the disks were brought to rest: `off` or `snapshot`.
    state: String,
    guest: String,
    memory_mb: i64,
    cpus: i64,
    /// The machine's settings in VMware's own words, without addresses of network cards.
    spec: String,
    disks: Vec<BackupDisk>,
}
#[derive(Serialize, Deserialize)]
struct BackupDisk {
    label: String,
    capacity_kb: i64,
    size: u64,
    pieces: Vec<Piece>,
}
#[derive(Serialize, Deserialize, Clone)]
struct Piece {
    name: String,
    size: u64,
    sha256: String,
}

const SETTINGS: &[&str] = &[
    "config.hardware",
    "config.guestId",
    "config.guestFullName",
    "config.firmware",
    "config.annotation",
    "runtime.powerState",
    "guest.toolsRunningStatus",
    "snapshot",
];

pub(super) async fn start(ctx: &Ctx<'_>, c: &Arc<Client>, a: &Map<String, Value>) -> Result<Value, Fail> {
    let o = c.vm(text(a, "vm"), SETTINGS).await?;
    let state = power(o.str("runtime.powerState"));
    if state == "suspended" {
        return Err(Fail::new("wrong_state", "A suspended machine cannot be copied. Resume it or turn it off first."));
    }
    if state == "on" && o.str("guest.toolsRunningStatus") != "guestToolsRunning" {
        return Err(Fail::new(
            "no_tools",
            "The machine runs without VMware Tools, so its files cannot be brought to rest. Install VMware Tools, or turn it off for the backup.",
        ));
    }
    let root = text(a, "folder").trim_end_matches('/').to_string();
    let nas = ctx.n.seat(ctx.caller, "synology_upload_file", text(a, "nas"), &root, ctx.ct).await?;
    let sc = synology::client(&nas.ctx()).await?;
    synology::files::must_be_folder(&nas.ctx(), &sc, &root).await?;
    let safe: String = o.str("name").chars().map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | '.') { c } else { '_' }).collect();
    let folder = format!("{root}/{safe}-{}", chrono::Utc::now().format("%Y%m%d-%H%M%S"));
    let plan = Plan {
        kind: "esxi_backup",
        title: format!("Back up {} to {}", o.str("name"), nas.h.target.load().name),
        hosts: &[ctx.h.clone(), nas.h.clone()],
        input: json!({"vm": o.str("name"), "folder": folder}),
    };
    let me = Seat::of(ctx);
    ctx.n.begin(ctx.caller, plan, move |p| back_up(p, me, nas, o, folder)).await
}

async fn back_up(p: Progress, me: Seat, nas: Seat, o: Obj, folder: String) -> Result<Value, Fail> {
    let (me, nas) = (me.with(&p.task.ct), nas.with(&p.task.ct));
    let (ctx, nctx) = (me.ctx(), nas.ctx());
    let c = client(&ctx).await?;
    let running = o.str("runtime.powerState") == "poweredOn";
    let mut snap = None;
    let work = async {
        let lease = if running {
            p.step("Taking a snapshot", 1).await?;
            let s = machines::snapshot(&c, &o.mor, "HKMCP Hub backup", "Made for a backup and removed after it", false, true, ctx.ct).await?;
            snap = Some(s.clone());
            Lease::open(&c, "ExportSnapshot", &s, "", ctx.ct).await?
        } else {
            Lease::open(&c, "ExportVm", &o.mor, "", ctx.ct).await?
        };
        let r = copy_out(&p, &nctx, &c, &lease, &o, &folder, running).await;
        match r {
            Ok(v) => lease.complete().await.map(|()| v),
            Err(f) => {
                lease.abort().await;
                Err(f)
            }
        }
    }
    .await;
    // The snapshot goes away whatever happened, also after a cancellation.
    let mut left = None;
    if let Some(s) = snap
        && let Err(f) = machines::remove_snapshot(&c, &s, false, &CancellationToken::new()).await
    {
        left = Some(format!("The snapshot \"HKMCP Hub backup\" could not be removed: {}", f.message));
    }
    let mut v = work?;
    if let Some(l) = left {
        v["warning"] = json!(l);
    }
    Ok(v)
}

async fn copy_out(p: &Progress, nas: &Ctx<'_>, c: &Client, lease: &Lease, o: &Obj, folder: &str, running: bool) -> Result<Value, Fail> {
    let sc = synology::client(nas).await?;
    let info = disks::of(o);
    if info.is_empty() || lease.disks.len() != info.len() {
        return Err(Fail::new(
            "unsupported",
            format!("The host offers {} of the machine's {} disks. Independent and raw disks cannot be copied this way.", lease.disks.len(), info.len()),
        ));
    }
    synology::files::make_folder(nas, &sc, folder).await?;
    let all: i64 = info.iter().map(|d| d.kb).sum::<i64>().max(1);
    let mut before = 0;
    let mut out = vec![];
    for (i, (d, part)) in info.iter().zip(&lease.disks).enumerate() {
        p.step(&format!("Copying {}", d.label), 5 + before * 90 / all).await?;
        let mut s = lease.download(part).await?;
        let (mut buf, mut pieces, mut size) = (BytesMut::with_capacity(PIECE), vec![], 0u64);
        loop {
            let next = tokio::select! {
                b = s.next() => b,
                () = nas.ct.cancelled() => return Err(Fail::new("cancelled", "The backup was cancelled.")),
            };
            let end = match next {
                Some(Ok(b)) => {
                    buf.extend_from_slice(&b);
                    false
                }
                Some(Err(e)) => return Err(Fail::new("closed", format!("The host stopped sending {}: {e}", d.label))),
                None => true,
            };
            while buf.len() >= PIECE || (end && !buf.is_empty()) {
                let data: Bytes = buf.split_to(buf.len().min(PIECE)).freeze();
                let piece =
                    Piece { name: format!("disk{i}.vmdk.{:04}", pieces.len()), size: data.len() as u64, sha256: hex::encode(sha2::Sha256::digest(&data)) };
                size += piece.size;
                synology::files::store(nas, &sc, &format!("{folder}/{}", piece.name), false, Source::bytes(data)).await?;
                pieces.push(piece);
                // The compressed size is not known before, so this is a guess that never goes backwards.
                let part = (size as i64 >> 10).min(d.kb) / 2;
                p.percent(5 + (before + part) * 90 / all);
                lease.percent(5 + (before + part) * 90 / all);
            }
            if end {
                break;
            }
        }
        if size == 0 {
            return Err(Fail::new("vmware", format!("The host sent nothing for {}.", d.label)));
        }
        before += d.kb;
        out.push(BackupDisk { label: d.label.into(), capacity_kb: d.kb, size, pieces });
    }
    p.step("Checking the copy", 96).await?;
    let there = synology::files::sizes(nas, &sc, folder).await?;
    for x in out.iter().flat_map(|d| &d.pieces) {
        if there.get(&x.name) != Some(&x.size) {
            return Err(Fail::new("incomplete", format!("{} did not arrive completely.", x.name)));
        }
    }
    let files: Vec<DsPath> = (0..info.len()).map(|i| DsPath { store: "STORE".into(), path: format!("disk{i}") }).collect();
    let m = Manifest {
        format: 1,
        name: o.str("name").into(),
        host: c.http.name.clone(),
        created_at: crate::settings::now_ms(),
        state: if running { "snapshot" } else { "off" }.into(),
        guest: o.str("config.guestFullName").into(),
        memory_mb: o.int("config.hardware.memoryMB").unwrap_or(0),
        cpus: o.int("config.hardware.numCPU").unwrap_or(0),
        spec: copied_spec(o, "NAME", &DsPath { store: "STORE".into(), path: "NAME".into() }, &files),
        disks: out,
    };
    let data = serde_json::to_vec_pretty(&m).map_err(Fail::internal)?;
    synology::files::store(nas, &sc, &format!("{folder}/machine.json"), false, Source::bytes(data)).await?;
    Ok(
        json!({"folder": folder, "machine": m.name, "disks": m.disks.len(), "size_gb": super::host::gb(m.disks.iter().map(|d| d.size as i64).sum()), "taken_from": m.state}),
    )
}

async fn manifest(nas: &Ctx<'_>, sc: &synology::Client, folder: &str) -> Result<Manifest, Fail> {
    let data = synology::files::open(nas, sc, &format!("{folder}/machine.json")).await?.collect(8 << 20).await?;
    let m: Manifest = serde_json::from_slice(&data).map_err(|_| Fail::new("bad_backup", "machine.json cannot be read."))?;
    let name = |n: &str| n.starts_with("disk") && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '.');
    if m.format != 1 || m.disks.is_empty() || !m.disks.iter().flat_map(|d| &d.pieces).all(|p| name(&p.name)) {
        return Err(Fail::new("bad_backup", "This backup was not made by the hub, or is damaged."));
    }
    Ok(m)
}
pub(super) async fn list(ctx: &Ctx<'_>, a: &Map<String, Value>) -> Result<Value, Fail> {
    let root = text(a, "folder").trim_end_matches('/').to_string();
    let nas = ctx.n.seat(ctx.caller, "synology_list_files", text(a, "nas"), &root, ctx.ct).await?;
    let sc = synology::client(&nas.ctx()).await?;
    let mut out = vec![];
    for f in synology::files::folders(&nas.ctx(), &sc, &root).await?.into_iter().take(200) {
        // A folder without the last file is something else, or a backup that did not end.
        if let Ok(m) = manifest(&nas.ctx(), &sc, &format!("{root}/{f}")).await {
            out.push(json!({"folder": format!("{root}/{f}"), "machine": m.name, "host": m.host, "created_at": m.created_at, "guest": m.guest, "disks": m.disks.len(), "size_gb": super::host::gb(m.disks.iter().map(|d| d.size as i64).sum()), "taken_from": m.state}));
        }
    }
    out.sort_by_key(|b| std::cmp::Reverse(b["created_at"].as_i64()));
    Ok(json!({"backups": out}))
}

pub(super) async fn restore(ctx: &Ctx<'_>, c: &Arc<Client>, a: &Map<String, Value>) -> Result<Value, Fail> {
    let name = valid_name(text(a, "new_name"))?.to_string();
    free_name(c, &name).await?;
    let folder = text(a, "folder").trim_end_matches('/').to_string();
    let nas = ctx.n.seat(ctx.caller, "synology_download_file", text(a, "nas"), &folder, ctx.ct).await?;
    let sc = synology::client(&nas.ctx()).await?;
    let m = manifest(&nas.ctx(), &sc, &folder).await?;
    let there = synology::files::sizes(&nas.ctx(), &sc, &folder).await?;
    if let Some(x) = m.disks.iter().flat_map(|d| &d.pieces).find(|x| there.get(&x.name) != Some(&x.size)) {
        return Err(Fail::new("bad_backup", format!("{} is missing or has another size.", x.name)));
    }
    let store = pick_store(c, text(a, "datastore"), (m.disks.iter().map(|d| d.size).sum::<u64>() >> 30) as i64 + 1).await?;
    let net = pick_network(c, text(a, "network")).await?;
    let plan = Plan {
        kind: "esxi_restore",
        title: format!("Restore {} as {name}", m.name),
        hosts: &[ctx.h.clone(), nas.h.clone()],
        input: json!({"folder": folder, "name": name}),
    };
    let me = Seat::of(ctx);
    ctx.n.begin(ctx.caller, plan, move |p| bring_back(p, me, nas, m, name, folder, store, net)).await
}
async fn bring_back(p: Progress, me: Seat, nas: Seat, m: Manifest, name: String, folder: String, store: String, net: (Mor, String)) -> Result<Value, Fail> {
    let (me, nas) = (me.with(&p.task.ct), nas.with(&p.task.ct));
    let (ctx, nctx) = (me.ctx(), nas.ctx());
    let (c, sc) = (client(&ctx).await?, synology::client(&nctx).await?);
    p.step("Creating the machine", 2).await?;
    let spec = restored_spec(&m, &name, &store, &net)?;
    let body = W::new(|w| {
        w.typed("spec", "VirtualMachineImportSpec", |w| {
            w.el("configSpec", |w| w.0.push_str(&spec));
            w.mor("resPoolEntity", &c.place.pool);
        });
        w.mor("folder", &c.place.vm_folder).mor("host", &c.place.host);
    });
    let lease = Lease::open(&c, "ImportVApp", &c.place.pool, &body, ctx.ct).await?;
    let vm = lease.entity.clone();
    let work = async {
        if lease.disks.len() != m.disks.len() {
            return Err(Fail::new("vmware", "The host waits for another number of disks than the backup has."));
        }
        let all = m.disks.iter().map(|d| d.size).sum::<u64>().max(1);
        let mut before = 0;
        for (d, part) in m.disks.iter().zip(&lease.disks) {
            let (from, to) = (5 + (before * 90 / all) as i64, 5 + ((before + d.size) * 90 / all) as i64);
            p.step(&format!("Copying {}", d.label), from).await?;
            lease.percent(from);
            let (s, meter) = Source { size: d.size, stream: joined(&nas, sc.clone(), folder.clone(), d.pieces.clone()) }.watched(p.task.ct.clone());
            let _shown = p.follow(meter, d.size, from, to);
            lease.upload(part, s).await?;
            before += d.size;
        }
        Ok(())
    };
    let r = work.await;
    match r {
        Ok(()) => lease.complete().await?,
        Err(f) => {
            lease.abort().await;
            // The machine was made a moment ago for this, and has no data of its own.
            if !vm.id.is_empty() {
                let _ = c.task("Destroy_Task", &vm, "", &CancellationToken::new(), Duration::from_secs(120), |_| {}).await;
            }
            return Err(f);
        }
    }
    Ok(
        json!({"id": vm.id, "name": name, "state": "off", "network": net.1, "note": "Start it when the original machine is off, because both have the same addresses inside."}),
    )
}
/// The pieces of a disk as one stream. Each is checked before it goes on.
fn joined(nas: &Seat, sc: Arc<synology::Client>, folder: String, pieces: Vec<Piece>) -> futures::stream::BoxStream<'static, std::io::Result<Bytes>> {
    let nas = nas.clone();
    futures::stream::iter(pieces)
        .then(move |x| {
            let (nas, sc, folder) = (nas.clone(), sc.clone(), folder.clone());
            async move {
                let read = async { synology::files::open(&nas.ctx(), &sc, &format!("{folder}/{}", x.name)).await?.collect(PIECE + 1).await };
                let data = read.await.map_err(|f| std::io::Error::other(f.message))?;
                if hex::encode(sha2::Sha256::digest(&data)) != x.sha256 {
                    return Err(std::io::Error::other(format!("{} is damaged", x.name)));
                }
                Ok(Bytes::from(data))
            }
        })
        .boxed()
}
/// The stored settings for a new machine. They come from a file on the NAS, so only known kinds of devices are taken.
fn restored_spec(m: &Manifest, name: &str, store: &str, net: &(Mor, String)) -> Result<String, Fail> {
    let n = super::xml::parse(format!("<config xmlns:xsi=\"i\">{}</config>", m.spec).as_bytes())
        .map_err(|_| Fail::new("bad_backup", "The machine's settings cannot be read."))?;
    let mut sizes = m.disks.iter().map(|d| d.capacity_kb);
    Ok(W::new(|w| {
        w.t("name", name).t("guestId", n.str("guestId")).maybe("annotation", n.opt("annotation"));
        w.el("files", |w| {
            w.t("vmPathName", format!("[{store}]"));
        });
        w.maybe("numCPUs", n.int("numCPUs")).maybe("numCoresPerSocket", n.int("numCoresPerSocket")).maybe("memoryMB", n.int("memoryMB"));
        for d in n.all("deviceChange").map(|d| d.at("device")) {
            let ty = d.ty.as_str();
            let ctrl = ty.starts_with("VirtualLsiLogic")
                || matches!(ty, "ParaVirtualSCSIController" | "VirtualBusLogicController" | "VirtualAHCIController" | "VirtualNVMEController");
            let nic = machines::is_nic(d);
            if !(ctrl || nic || ty == "VirtualDisk") {
                continue;
            }
            w.el("deviceChange", |w| {
                w.t("operation", "add");
                if ty == "VirtualDisk" {
                    w.t("fileOperation", "create");
                }
                w.typed("device", ty, |w| {
                    // Negative keys, so that new devices find each other without clashing with what the host adds.
                    // The two IDE controllers are there from the start.
                    let key = |k: &str| d.int(k).map(|k| if k > 0 && !(200..=201).contains(&k) { -k } else { k });
                    w.maybe("key", key("key"));
                    if ty == "VirtualDisk" {
                        w.typed("backing", "VirtualDiskFlatVer2BackingInfo", |w| {
                            w.t("fileName", format!("[{store}]")).t("diskMode", "persistent").t("thinProvisioned", true);
                        });
                        w.maybe("controllerKey", key("controllerKey")).maybe("unitNumber", d.int("unitNumber")).t("capacityInKB", sizes.next().unwrap_or(0));
                    } else if nic {
                        w.typed("backing", "VirtualEthernetCardNetworkBackingInfo", |w| {
                            w.t("deviceName", &net.1).mor("network", &net.0);
                        });
                        w.el("connectable", |w| {
                            w.t("startConnected", true).t("allowGuestControl", true).t("connected", true);
                        });
                        w.t("addressType", "generated");
                    } else {
                        w.t("busNumber", d.int("busNumber").unwrap_or(0));
                        if ty != "VirtualAHCIController" && ty != "VirtualNVMEController" {
                            w.t("sharedBus", "noSharing");
                        }
                    }
                });
            });
        }
        if n.str("firmware") == "efi" {
            w.t("firmware", "efi");
        }
    }))
}
