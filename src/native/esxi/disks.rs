//! Disks, CD drives and the files on datastores.
use super::super::{
    page,
    tasks::{Plan, Progress},
    text,
    transfer::Source,
};
use super::{
    Client, Ctx, DsPath, Fail, Mor, Obj, allowed,
    host::{self, gb},
    machines::{devices, free_name, int, is_nic, label, must_be_off, on, pick_store, reconfigure, set_connected, valid_name},
    nfc,
    xml::{Node, W},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Map, Value, json};
use std::{sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

pub(super) struct Disk<'a> {
    pub node: &'a Node,
    pub label: &'a str,
    pub file: &'a str,
    pub kb: i64,
    /// It is the difference to an older state.
    pub child: bool,
}
impl Disk<'_> {
    pub fn view(&self) -> Value {
        let b = self.node.at("backing");
        json!({"label": self.label, "size_gb": gb(self.kb * 1024), "file": self.file, "thin": b.flag("thinProvisioned"), "mode": b.opt("diskMode"), "has_snapshot": self.child})
    }
}
pub(super) fn of(o: &Obj) -> Vec<Disk<'_>> {
    devices(o)
        .into_iter()
        .filter(|d| d.ty == "VirtualDisk")
        .map(|d| Disk {
            node: d,
            label: label(d),
            file: d.str("backing.fileName"),
            kb: d.int("capacityInKB").unwrap_or(0),
            child: !d.at("backing.parent").is_none(),
        })
        .collect()
}

pub(super) fn write_disk(w: &mut W, key: i64, controller: i64, unit: i64, file: String, provisioning: &str, disk_gb: i64) {
    w.t("key", key);
    w.typed("backing", "VirtualDiskFlatVer2BackingInfo", |w| {
        w.t("fileName", file).t("diskMode", "persistent").t("thinProvisioned", provisioning == "thin");
        if provisioning == "thick_eager" {
            w.t("eagerlyScrub", true);
        }
    });
    w.t("controllerKey", controller).t("unitNumber", unit).t("capacityInKB", disk_gb << 20);
}
pub(super) fn write_cd(w: &mut W, key: i64, controller: i64, unit: i64, image: Option<&DsPath>) {
    w.t("key", key);
    match image {
        Some(p) => w.typed("backing", "VirtualCdromIsoBackingInfo", |w| {
            w.t("fileName", p);
        }),
        None => w.typed("backing", "VirtualCdromRemotePassthroughBackingInfo", |w| {
            w.t("deviceName", "").t("exclusive", false);
        }),
    };
    w.el("connectable", |w| {
        w.t("startConnected", image.is_some()).t("allowGuestControl", true).t("connected", image.is_some());
    });
    w.t("controllerKey", controller).t("unitNumber", unit);
}

/// A free place on a SCSI controller. 7 belongs to the controller itself.
fn free_slot(o: &Obj) -> Result<(i64, i64), Fail> {
    let all = devices(o);
    for c in all.iter().filter(|d| {
        matches!(d.ty.as_str(), "ParaVirtualSCSIController" | "VirtualLsiLogicController" | "VirtualLsiLogicSASController" | "VirtualBusLogicController")
    }) {
        let key = c.int("key").unwrap_or(0);
        let used: Vec<i64> = all.iter().filter(|d| d.int("controllerKey") == Some(key)).filter_map(|d| d.int("unitNumber")).collect();
        if let Some(u) = (0..16).find(|u| *u != 7 && !used.contains(u)) {
            return Ok((key, u));
        }
    }
    Err(Fail::new("unsupported", format!("{} has no free place on a SCSI controller.", o.str("name"))))
}
fn find<'a>(o: &'a Obj, asked: &str) -> Result<Disk<'a>, Fail> {
    let all = of(o);
    let names = all.iter().map(|d| d.label).collect::<Vec<_>>().join(", ");
    all.into_iter()
        .find(|d| d.label.eq_ignore_ascii_case(asked))
        .ok_or_else(|| Fail::new("not_found", format!("{} has no disk \"{asked}\". It has: {names}", o.str("name"))))
}

async fn add(ctx: &Ctx<'_>, c: &Client, a: &Map<String, Value>) -> Result<Value, Fail> {
    let o = c.vm(text(a, "vm"), &["config.hardware", "config.files.vmPathName"]).await?;
    let (ctrl, unit) = free_slot(&o)?;
    let store = DsPath::parse(o.str("config.files.vmPathName"))?.store;
    let thin = Some(text(a, "provisioning")).filter(|p| !p.is_empty()).unwrap_or("thin");
    let size = int(a, "disk_gb").unwrap_or(0);
    pick_store(c, &store, if thin == "thin" { 1 } else { size }).await?;
    let body = W::new(|w| {
        w.el("deviceChange", |w| {
            w.t("operation", "add")
                .t("fileOperation", "create")
                .typed("device", "VirtualDisk", |w| write_disk(w, -101, ctrl, unit, format!("[{store}]"), thin, size));
        });
    });
    reconfigure(ctx, c, &o.mor, &body).await?;
    shown(c, &o).await
}
async fn shown(c: &Client, o: &Obj) -> Result<Value, Fail> {
    let now = c.get(&o.mor, &["config.hardware"]).await?;
    Ok(json!({"name": o.str("name"), "disks": of(&now).iter().map(Disk::view).collect::<Vec<_>>()}))
}
async fn resize(ctx: &Ctx<'_>, c: &Client, a: &Map<String, Value>) -> Result<Value, Fail> {
    let o = c.vm(text(a, "vm"), &["config.hardware"]).await?;
    let d = find(&o, text(a, "disk"))?;
    let kb = int(a, "disk_gb").unwrap_or(0) << 20;
    if d.child {
        return Err(Fail::new("wrong_state", "A disk with snapshots cannot grow. Remove the snapshots first."));
    }
    if kb <= d.kb {
        return Err(Fail::invalid(format!("The disk has {} GB already. It can only grow.", gb(d.kb * 1024))));
    }
    let mut n = d.node.clone();
    n.name = "device".into();
    for k in &mut n.kids {
        match k.name.as_str() {
            "capacityInKB" => k.text = kb.to_string(),
            "capacityInBytes" => k.text = (kb * 1024).to_string(),
            _ => {}
        }
    }
    let body = W::new(|w| {
        w.el("deviceChange", |w| {
            w.t("operation", "edit");
            n.write(w);
        });
    });
    reconfigure(ctx, c, &o.mor, &body).await?;
    shown(c, &o).await
}
/// Connects a disk that is a file already.
pub(super) async fn attach_to(ctx: &Ctx<'_>, c: &Client, vm: &Mor, p: &DsPath) -> Result<(), Fail> {
    let o = c.get(vm, &["name", "config.hardware"]).await?;
    let (ctrl, unit) = free_slot(&o)?;
    let body = W::new(|w| {
        w.el("deviceChange", |w| {
            w.t("operation", "add").typed("device", "VirtualDisk", |w| {
                w.t("key", -101).typed("backing", "VirtualDiskFlatVer2BackingInfo", |w| {
                    w.t("fileName", p).t("diskMode", "persistent");
                });
                w.t("controllerKey", ctrl).t("unitNumber", unit).t("capacityInKB", 0);
            });
        });
    });
    reconfigure(ctx, c, vm, &body).await
}
pub(super) async fn copy(
    c: &Client,
    from: impl std::fmt::Display,
    to: &DsPath,
    provisioning: &str,
    ct: &CancellationToken,
    seen: impl FnMut(i64),
) -> Result<(), Fail> {
    let body = W::new(|w| {
        w.t("sourceName", from).mor("sourceDatacenter", &c.place.datacenter).t("destName", to).mor("destDatacenter", &c.place.datacenter);
        w.typed("destSpec", "VirtualDiskSpec", |w| {
            w.t(
                "diskType",
                match provisioning {
                    "thin" => "thin",
                    "thick" => "preallocated",
                    _ => "eagerZeroedThick",
                },
            )
            .t("adapterType", "lsiLogic");
        });
        w.t("force", false);
    });
    c.task("CopyVirtualDisk_Task", &c.manager("virtualDiskManager")?, &body, ct, Duration::from_secs(12 * 3600), seen).await?;
    Ok(())
}
pub(super) async fn extend(c: &Client, p: &DsPath, disk_gb: i64, ct: &CancellationToken) -> Result<(), Fail> {
    let body = W::new(|w| {
        w.t("name", p).mor("datacenter", &c.place.datacenter).t("newCapacityKb", disk_gb << 20).t("eagerZero", false);
    });
    match c.task("ExtendVirtualDisk_Task", &c.manager("virtualDiskManager")?, &body, ct, Duration::from_secs(3600), |_| {}).await {
        Err(f) if f.code == "invalid_request" => {
            Err(Fail::invalid(format!("The prepared disk cannot be made {disk_gb} GB large. It never gets smaller: {}", f.message)))
        }
        r => r.map(drop),
    }
}
async fn attach(ctx: &Ctx<'_>, c: &Client, a: &Map<String, Value>) -> Result<Value, Fail> {
    let p = allowed(ctx, text(a, "path"))?;
    if !p.path.to_lowercase().ends_with(".vmdk") {
        return Err(Fail::invalid("path must be a .vmdk file"));
    }
    // Two machines that write to one disk destroy it.
    let users = c.every("VirtualMachine", &["name", "config.hardware"]).await?;
    if let Some(u) = users.iter().find(|o| of(o).iter().any(|d| DsPath::parse(d.file).is_ok_and(|f| f == p))) {
        return Err(Fail::new("busy", format!("{p} belongs to {} already.", u.str("name"))));
    }
    let o = c.vm(text(a, "vm"), &["config.hardware"]).await?;
    attach_to(ctx, c, &o.mor, &p).await?;
    shown(c, &o).await
}
async fn detach(ctx: &Ctx<'_>, c: &Client, a: &Map<String, Value>) -> Result<Value, Fail> {
    let o = c.vm(text(a, "vm"), &["config.hardware"]).await?;
    let d = find(&o, text(a, "disk"))?;
    let file = d.file.to_string();
    // Without a file operation the file stays.
    let body = W::new(|w| {
        w.el("deviceChange", |w| {
            w.t("operation", "remove").typed("device", "VirtualDisk", |w| {
                w.t("key", d.node.int("key").unwrap_or(0))
                    .t("controllerKey", d.node.int("controllerKey").unwrap_or(0))
                    .maybe("unitNumber", d.node.int("unitNumber"))
                    .t("capacityInKB", d.kb);
            });
        });
    });
    reconfigure(ctx, c, &o.mor, &body).await?;
    let mut v = shown(c, &o).await?;
    v["file_stays_at"] = json!(file);
    Ok(v)
}

/// Puts an image into the CD drive, or takes what is in there out.
pub(super) async fn set_cd(ctx: &Ctx<'_>, c: &Client, vm: &Mor, image: Option<&DsPath>) -> Result<usize, Fail> {
    let o = c.get(vm, &["name", "config.hardware", "runtime.powerState"]).await?;
    let all = devices(&o);
    let cds: Vec<&&Node> = all.iter().filter(|d| d.ty == "VirtualCdrom").collect();
    let mut changes = vec![];
    match image {
        Some(p) => {
            let (key, op, ctrl, unit) = match cds.first() {
                Some(d) => (d.int("key").unwrap_or(0), "edit", d.int("controllerKey").unwrap_or(0), d.int("unitNumber").unwrap_or(0)),
                None => {
                    let ide = all.iter().find(|d| matches!(d.ty.as_str(), "VirtualAHCIController" | "VirtualIDEController")).and_then(|d| d.int("key"));
                    let ctrl = ide.ok_or_else(|| Fail::new("unsupported", format!("{} has no CD drive and no controller for one.", o.str("name"))))?;
                    let used: Vec<i64> = all.iter().filter(|d| d.int("controllerKey") == Some(ctrl)).filter_map(|d| d.int("unitNumber")).collect();
                    (-200, "add", ctrl, (0..30).find(|u| !used.contains(u)).unwrap_or(0))
                }
            };
            changes.push(W::new(|w| {
                w.t("operation", op).typed("device", "VirtualCdrom", |w| write_cd(w, key, ctrl, unit, Some(p)));
            }));
        }
        None => {
            for d in cds.iter().filter(|d| d.opt("backing.fileName").is_some()) {
                changes.push(W::new(|w| {
                    w.t("operation", "edit").typed("device", "VirtualCdrom", |w| {
                        write_cd(w, d.int("key").unwrap_or(0), d.int("controllerKey").unwrap_or(0), d.int("unitNumber").unwrap_or(0), None)
                    });
                }));
            }
        }
    }
    if !changes.is_empty() {
        let body = W::new(|w| {
            changes.iter().for_each(|x| {
                w.el("deviceChange", |w| w.0.push_str(x));
            })
        });
        reconfigure(ctx, c, vm, &body).await?;
    }
    Ok(changes.len())
}

// ---- files ----

/// What a datastore holds in a folder, or also below it.
pub(super) async fn search(c: &Client, p: &DsPath, pattern: &[&str], deep: bool, ct: &CancellationToken) -> Result<Vec<Value>, Fail> {
    let store = c.every("Datastore", &["summary.name", "browser"]).await?.into_iter().find(|d| d.str("summary.name") == p.store);
    let browser = store.as_ref().and_then(|d| Mor::of(d.at("browser"))).ok_or_else(|| Fail::new("not_found", format!("There is no datastore {}.", p.store)))?;
    let body = W::new(|w| {
        w.t("datastorePath", p).el("searchSpec", |w| {
            w.el("details", |w| {
                w.t("fileType", true).t("fileSize", true).t("modification", true).t("fileOwner", false);
            });
            w.t("searchCaseInsensitive", true);
            // Without any pattern some versions find nothing.
            (if pattern.is_empty() { &["*"] } else { pattern }).iter().for_each(|m| {
                w.t("matchPattern", m);
            });
            w.t("sortFoldersFirst", true);
        });
    });
    let r = c.task(if deep { "SearchDatastoreSubFolders_Task" } else { "SearchDatastore_Task" }, &browser, &body, ct, Duration::from_secs(120), |_| {}).await?;
    let folders: Vec<&Node> = if deep { r.kids.iter().collect() } else { vec![&r] };
    let mut out = vec![];
    for f in folders {
        let Ok(at) = DsPath::parse(f.str("folderPath")) else { continue };
        for x in f.all("file") {
            out.push(json!({"name": x.str("path"), "path": at.join(x.str("path")).to_string(), "folder": x.ty == "FolderFileInfo", "size": x.int("fileSize"), "changed_at": x.opt("modification")}));
        }
    }
    Ok(out)
}
pub(super) async fn isos(c: &Client, ct: &CancellationToken) -> Result<Vec<Value>, Fail> {
    let mut out = vec![];
    for s in host::stores(c).await?.iter().filter(|s| s["accessible"] == true) {
        let p = DsPath { store: s["name"].as_str().unwrap_or("").into(), path: String::new() };
        // One datastore that cannot be searched hides no others.
        match search(c, &p, &["*.iso"], true, ct).await {
            Ok(l) => out.extend(l.into_iter().filter(|f| f["folder"] == false)),
            Err(f) if f.code == "cancelled" => return Err(f),
            Err(f) => tracing::warn!(target: "native", "{}: {}", p.store, f.message),
        }
    }
    Ok(out)
}
pub(super) async fn exists(c: &Client, p: &DsPath, ct: &CancellationToken) -> Result<bool, Fail> {
    match search(c, &p.parent(), &[p.name()], false, ct).await {
        Ok(l) => Ok(l.iter().any(|f| f["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(p.name())))),
        Err(f) if f.code == "not_found" && !p.parent().path.is_empty() => Ok(false),
        Err(f) => Err(f),
    }
}
pub(super) async fn make_folder(c: &Client, p: &DsPath) -> Result<(), Fail> {
    if p.path.is_empty() {
        return Ok(());
    }
    let body = W::new(|w| {
        w.t("name", p).mor("datacenter", &c.place.datacenter).t("createParentDirectories", true);
    });
    match c.call("MakeDirectory", &c.manager("fileManager")?, &body).await {
        Err(f) if f.code != "exists" => Err(f),
        _ => Ok(()),
    }
}
pub(super) async fn delete(c: &Client, p: &DsPath, ct: &CancellationToken) -> Result<(), Fail> {
    if p.path.is_empty() {
        return Err(Fail::invalid("a datastore itself is never deleted"));
    }
    let body = W::new(|w| {
        w.t("name", p).mor("datacenter", &c.place.datacenter);
    });
    c.task("DeleteDatastoreFile_Task", &c.manager("fileManager")?, &body, ct, Duration::from_secs(120), |_| {}).await?;
    Ok(())
}

async fn usage(c: &Client, a: &Map<String, Value>) -> Result<Value, Fail> {
    let name = text(a, "datastore");
    let mut s =
        host::stores(c).await?.into_iter().find(|s| s["name"] == name).ok_or_else(|| Fail::new("not_found", format!("There is no datastore {name}.")))?;
    let id = s["id"].as_str().unwrap_or("").to_string();
    let mut all: Vec<Value> = c
        .every("VirtualMachine", &["name", "storage.perDatastoreUsage"])
        .await?
        .iter()
        .filter_map(|o| {
            let u = o.at("storage.perDatastoreUsage").kids.iter().find(|u| u.str("datastore") == id)?;
            Some(json!({"name": o.str("name"), "used_gb": u.int("committed").map(gb), "could_grow_gb": u.int("uncommitted").map(gb)}))
        })
        .collect();
    all.sort_by(|a, b| b["used_gb"].as_f64().unwrap_or(0.0).total_cmp(&a["used_gb"].as_f64().unwrap_or(0.0)));
    let (size, free, grow) = (s["size_gb"].as_f64().unwrap_or(0.0), s["free_gb"].as_f64().unwrap_or(0.0), s["could_grow_gb"].as_f64().unwrap_or(0.0));
    s["machines"] = json!(all);
    s["promised_too_much"] = json!(grow > free && size > 0.0);
    Ok(s)
}

/// Files that take machines with them when they change under them.
fn sensitive(p: &DsPath) -> bool {
    let n = p.path.to_lowercase();
    [".vmdk", ".vmx", ".vmxf", ".vmsd", ".vmsn", ".nvram", ".vswp", ".vmtx", ".vmem"].iter().any(|e| n.ends_with(e))
}
/// Writes a file of any size. Used by the tools, the dashboard and transfers between devices.
pub async fn write_file(ctx: &Ctx<'_>, c: &Client, path: &str, overwrite: bool, s: Source) -> Result<Value, Fail> {
    let p = allowed(ctx, path)?;
    if p.path.is_empty() {
        return Err(Fail::invalid("path needs a file name"));
    }
    if sensitive(&p) {
        return Err(Fail::new("refused_critical", "Files that belong to virtual machines are not written over this way."));
    }
    if !overwrite && exists(c, &p, ctx.ct).await? {
        return Err(Fail::new("exists", format!("{p} exists already.")));
    }
    let size = s.size;
    let free = host::stores(c).await?.iter().find(|x| x["name"] == p.store.as_str()).and_then(|x| x["free"].as_i64()).unwrap_or(0);
    if (size as i64) > free {
        return Err(Fail::new("no_space", format!("{} has only {} GB free.", p.store, gb(free))));
    }
    make_folder(c, &p.parent()).await?;
    nfc::put(c, &p, s).await?;
    Ok(json!({"path": p.to_string(), "size": size, "written": true}))
}
pub async fn read_file(ctx: &Ctx<'_>, c: &Client, path: &str) -> Result<Source, Fail> {
    let p = allowed(ctx, path)?;
    // The disk of a running machine would be torn, and its memory holds everything it knows.
    if sensitive(&p) && !p.path.to_lowercase().ends_with(".vmx") && !ctx.admin() {
        return Err(Fail::new(
            "refused_critical",
            "Disks and memory of virtual machines are not copied as files. Use the backup, which makes sure that the copy is whole.",
        ));
    }
    nfc::get(c, &p).await
}

// ---- copies of whole machines ----

async fn clone(ctx: &Ctx<'_>, c: &Arc<Client>, a: &Map<String, Value>) -> Result<Value, Fail> {
    let new = valid_name(text(a, "new_name"))?.to_string();
    let o = must_be_off(c, text(a, "vm"), &["config.hardware", "config.guestId", "config.firmware", "config.annotation", "summary.storage.committed"]).await?;
    free_name(c, &new).await?;
    let thin = Some(text(a, "provisioning")).filter(|p| !p.is_empty()).unwrap_or("thin").to_string();
    let store = pick_store(c, text(a, "datastore"), (o.int("summary.storage.committed").unwrap_or(0) >> 30) + 1).await?;
    let folder = DsPath { store, path: new.clone() };
    if exists(c, &folder, ctx.ct).await? {
        return Err(Fail::new("exists", format!("There is a folder {folder} already.")));
    }
    let plan = Plan {
        kind: "esxi_clone",
        title: format!("Copy {} to {new}", o.str("name")),
        hosts: std::slice::from_ref(ctx.h),
        input: json!({"from": o.str("name"), "to": new}),
    };
    let c = c.clone();
    ctx.n.begin(ctx.caller, plan, move |p| copy_machine(p, c, o, new, folder, thin)).await
}
async fn copy_machine(p: Progress, c: Arc<Client>, o: Obj, new: String, folder: DsPath, thin: String) -> Result<Value, Fail> {
    let ct = p.task.ct.clone();
    make_folder(&c, &folder).await?;
    let work = async {
        let disks = of(&o);
        let mut files = vec![];
        for (i, d) in disks.iter().enumerate() {
            let (from, to) = (i as i64 * 90 / disks.len() as i64, (i as i64 + 1) * 90 / disks.len() as i64);
            p.step(&format!("Copying {}", d.label), from).await?;
            let file = folder.join(&format!("{new}{}.vmdk", if i == 0 { String::new() } else { format!("_{i}") }));
            copy(&c, d.file, &file, &thin, &ct, |x| p.percent(from + x * (to - from) / 100)).await?;
            files.push(file);
        }
        p.step("Creating the machine", 92).await?;
        let body = W::new(|w| {
            w.el("config", |w| w.0.push_str(&copied_spec(&o, &new, &folder, &files)));
            w.mor("pool", &c.place.pool).mor("host", &c.place.host);
        });
        c.task("CreateVM_Task", &c.place.vm_folder, &body, &ct, Duration::from_secs(300), |_| {}).await
    };
    match work.await {
        Ok(r) => Ok(
            json!({"id": r.text, "name": new, "state": "off", "note": "The copy has the same host name and addresses inside. Change them before both run in one network."}),
        ),
        Err(f) => {
            // Nothing else uses this folder: it did not exist before.
            let _ = delete(&c, &folder, &CancellationToken::new()).await;
            Err(f)
        }
    }
}
/// The settings of a machine for a second one, with other disk files and new hardware addresses.
pub(super) fn copied_spec(o: &Obj, name: &str, folder: &DsPath, files: &[DsPath]) -> String {
    W::new(|w| {
        w.t("name", name).t("guestId", o.str("config.guestId")).maybe("annotation", o.opt("config.annotation"));
        w.el("files", |w| {
            w.t("vmPathName", format!("[{}] {}/{}.vmx", folder.store, folder.path, name));
        });
        w.maybe("numCPUs", o.int("config.hardware.numCPU"))
            .maybe("numCoresPerSocket", o.int("config.hardware.numCoresPerSocket"))
            .maybe("memoryMB", o.int("config.hardware.memoryMB"));
        let mut files = files.iter();
        for d in devices(o) {
            let file = (d.ty == "VirtualDisk").then(|| files.next()).flatten();
            if let Some(n) = copied_device(d, file) {
                w.el("deviceChange", |w| {
                    w.t("operation", "add");
                    n.write(w);
                });
            }
        }
        if o.str("config.firmware") == "efi" {
            w.t("firmware", "efi");
        }
    })
}
/// One device for the copy, or nothing for what every machine has anyway.
fn copied_device(d: &Node, file: Option<&DsPath>) -> Option<Node> {
    let controller = d.ty.ends_with("Controller")
        && !matches!(d.ty.as_str(), "VirtualIDEController" | "VirtualPS2Controller" | "VirtualPCIController" | "VirtualSIOController");
    if !(controller || is_nic(d) || matches!(d.ty.as_str(), "VirtualDisk" | "VirtualCdrom")) {
        return None;
    }
    let mut n = d.clone();
    n.name = "device".into();
    n.kids.retain(|k| {
        !matches!(
            k.name.as_str(),
            "deviceInfo"
                | "macAddress"
                | "device"
                | "slotInfo"
                | "externalId"
                | "diskObjectId"
                | "shares"
                | "storageIOAllocation"
                | "vDiskId"
                | "numaNode"
                | "iofilter"
        )
    });
    let leaf = |name: &str, text: String| Node { name: name.into(), text, ..Default::default() };
    for k in &mut n.kids {
        match k.name.as_str() {
            "addressType" => k.text = "generated".into(),
            "connectable" => k.kids.retain(|x| x.name != "status"),
            "backing" if d.ty == "VirtualDisk" => {
                k.ty = "VirtualDiskFlatVer2BackingInfo".into();
                k.kids = vec![leaf("fileName", file.map(ToString::to_string).unwrap_or_default()), leaf("diskMode", "persistent".into())];
            }
            "backing" if d.ty == "VirtualCdrom" => {
                k.ty = "VirtualCdromRemotePassthroughBackingInfo".into();
                k.kids = vec![leaf("deviceName", String::new()), leaf("exclusive", "false".into())];
            }
            _ => {}
        }
    }
    if d.ty == "VirtualCdrom" {
        set_connected(&mut n, false);
    }
    Some(n)
}

pub(super) async fn run(ctx: &Ctx<'_>, c: &Arc<Client>, op: &str, a: &Map<String, Value>) -> Option<Result<Value, Fail>> {
    Some(match op {
        "add_disk" => add(ctx, c, a).await,
        "resize_disk" => resize(ctx, c, a).await,
        "attach_disk" => attach(ctx, c, a).await,
        "detach_disk" => detach(ctx, c, a).await,
        "clone_vm" => clone(ctx, c, a).await,
        "datastore_usage" => usage(c, a).await,
        "datastore_files" => {
            async {
                let p = allowed(ctx, text(a, "path"))?;
                let all = search(c, &p, &[], false, ctx.ct).await?;
                let mut v = page("entries", all, a, 100);
                v["path"] = json!(p.to_string());
                Ok(v)
            }
            .await
        }
        "list_isos" => isos(c, ctx.ct).await.map(|l| page("images", l, a, 100)),
        "upload_file" => {
            async {
                let data = STANDARD.decode(text(a, "content_base64").trim()).map_err(|_| Fail::invalid("content_base64 is not valid Base64"))?;
                write_file(ctx, c, text(a, "path"), on(a, "overwrite"), Source::bytes(data)).await
            }
            .await
        }
        "download_file" => {
            async {
                let cap = (ctx.n.settings.load().native.max_output_kb as usize * 1024).min(16 << 20);
                let s = read_file(ctx, c, text(a, "path")).await?;
                if s.size > cap as u64 {
                    return Err(Fail::new(
                        "too_large",
                        format!("The file has {} MB. Copy it to another device with infrastructure_transfer_file instead.", s.size >> 20),
                    ));
                }
                let data = s.collect(cap).await?;
                Ok(json!({"path": text(a, "path"), "size": data.len(), "content_base64": STANDARD.encode(data)}))
            }
            .await
        }
        "mount_iso" => {
            async {
                let p = allowed(ctx, text(a, "path"))?;
                if !exists(c, &p, ctx.ct).await? {
                    return Err(Fail::new("not_found", format!("{p} does not exist.")));
                }
                let o = c.vm(text(a, "vm"), &[]).await?;
                set_cd(ctx, c, &o.mor, Some(&p)).await?;
                Ok(json!({"name": o.str("name"), "image": p.to_string(), "inserted": true}))
            }
            .await
        }
        "unmount_iso" => {
            async {
                let o = c.vm(text(a, "vm"), &[]).await?;
                let n = set_cd(ctx, c, &o.mor, None).await?;
                Ok(json!({"name": o.str("name"), "taken_out": n}))
            }
            .await
        }
        _ => return None,
    })
}
