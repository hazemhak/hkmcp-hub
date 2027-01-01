//! Machines that install themselves. Runs in the background, and goes on after the hub was restarted.
use super::super::{
    Caller, From, Manager, Native, Reach, Seat, synology,
    target::Secret,
    tasks::{Plan, Progress},
    text, texts,
    transfer::Source,
};
use super::{
    Client, Ctx, DsPath, Fail, Mor, allowed,
    answers::{self, Setup},
    client, disks, host,
    images::{self, Family, System},
    machines::{self, New, free_name, int, on, pick_network, pick_store, valid_name},
    nfc, power,
};
use crate::{crypto, settings::now_ms};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

/// Values an administrator saved under a name. The script and the product key can only come from here.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Profile {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpus: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_mb: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk_gb: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provisioning: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub datastore: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub network: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub firmware: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credential: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ssh_keys: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gateway: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dns: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keyboard: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub packages: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edition: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub autostart: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub register: Option<bool>,
    /// Runs once as administrator in the new system. Bash on Linux, PowerShell on Windows.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub script: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub product_key: String,
}
/// Checks what can be checked without a machine.
pub fn valid_profile(p: &Profile) -> Result<(), Fail> {
    if p.script.len() > 64 << 10 {
        return Err(Fail::invalid("The script may have up to 64 KB"));
    }
    for (v, lo, hi, what) in
        [(p.cpus, 1, 128, "Processors"), (p.memory_mb, 128, 6_291_456, "Memory"), (p.disk_gb, 1, 63_488, "Disk"), (p.edition, 1, 20, "Edition")]
    {
        if v.is_some_and(|v| v < lo || v > hi) {
            return Err(Fail::invalid(format!("{what} must be between {lo} and {hi}")));
        }
    }
    let s = Setup {
        hostname: "example".into(),
        username: p.username.clone().unwrap_or_else(|| "hub".into()),
        ssh_keys: p.ssh_keys.clone(),
        dns: p.dns.clone(),
        timezone: p.timezone.clone().unwrap_or_else(|| "UTC".into()),
        keyboard: p.keyboard.clone().unwrap_or_else(|| "us".into()),
        packages: p.packages.clone(),
        product_key: p.product_key.clone(),
        ..Default::default()
    };
    s.check(None)
}

pub struct Saved {
    pub id: String,
    pub name: String,
    pub profile: Profile,
}
pub async fn profiles(n: &Native) -> Result<Vec<Saved>, Fail> {
    let rows: Vec<(String, String, Vec<u8>)> =
        sqlx::query_as("SELECT id,name,config FROM esxi_profiles ORDER BY name").fetch_all(&n.db).await.map_err(Fail::internal)?;
    let mut out = vec![];
    for (id, name, sealed) in rows {
        let plain = n.key.open(&format!("profile:{id}"), &sealed).map_err(Fail::internal)?;
        out.push(Saved { id, name, profile: serde_json::from_slice(&plain).map_err(Fail::internal)? });
    }
    Ok(out)
}

/// Operations without a host, for ESXi and, where the work is shared, for the other services.
pub async fn shared(n: &Arc<Native>, who: &Caller, m: Manager, op: &str, a: &Map<String, Value>) -> Result<Value, Fail> {
    let id = text(a, "job_id");
    let kinds = match m {
        Manager::Esxi => "esxi_",
        Manager::Synology => "synology_",
        _ => "",
    };
    match op {
        "list_os_images" => n.library_view().await,
        "download_iso" => n.start_image_download(who, text(a, "image")).await,
        "manage_deployment_profiles" => {
            let all: Vec<Value> = profiles(n)
                .await?
                .into_iter()
                .map(|Saved { name, profile: p, .. }| {
                    let (script, key) = (!p.script.is_empty(), !p.product_key.is_empty());
                    let mut v = json!(p);
                    v["name"] = json!(name);
                    // What a script holds may be private. That there is one is not.
                    v["script"] = json!(script);
                    v["product_key"] = json!(key);
                    v
                })
                .collect();
            Ok(json!({"profiles": all}))
        }
        "deployment_status" => n.show_tasks(who, "esxi_deployment", id, "").await,
        "cancel_deployment" => n.cancel_task(who, "esxi_deployment", id).await,
        "job_status" => n.show_tasks(who, kinds, id, "").await,
        "job_cancel" => n.cancel_task(who, kinds, id).await,
        _ => Err(Fail::invalid(format!("unknown operation {op}"))),
    }
}

/// What a deployment needs to know to go on after a restart.
#[derive(Clone, Serialize, Deserialize)]
struct Running {
    vm: String,
    name: String,
    /// Holds the answers, with the hash of the password. Deleted as soon as the system is there.
    folder: String,
    setup: Setup,
    windows: bool,
    /// Prepared disks start at once and never turn themselves off.
    prepared: bool,
    autostart: bool,
    credential_id: String,
    credential: String,
    since: i64,
    warnings: Vec<String>,
}

struct Spec {
    system: Option<&'static System>,
    image: Image,
    name: String,
    guest: String,
    cpus: i64,
    memory_mb: i64,
    disk_gb: i64,
    provisioning: String,
    store: String,
    network: (Mor, String),
    efi: bool,
    password: String,
    run: Running,
}
enum Image {
    /// From the library, or to be downloaded first.
    Library(String),
    /// On a datastore of this host, used as it is.
    Store(DsPath),
    /// On a datastore, but the hub has to change something in it.
    Import(DsPath),
    Nas(Box<Seat>, String),
    Disk(DsPath),
}

/// The label at a fixed place near the start of every image.
async fn label(c: &Client, p: &DsPath) -> Result<String, Fail> {
    let mut s = nfc::get(c, p).await?.stream;
    let mut head = vec![];
    while head.len() < 34 << 10 {
        match s.next().await {
            Some(Ok(b)) => head.extend_from_slice(&b),
            _ => return Err(Fail::new("bad_image", format!("{p} is not an installation image."))),
        }
    }
    if &head[32769..32774] != b"CD001" {
        return Err(Fail::new("bad_image", format!("{p} is not an installation image.")));
    }
    Ok(String::from_utf8_lossy(&head[32808..32840]).trim().to_string())
}

async fn guests(c: &Client) -> Result<Vec<String>, Fail> {
    let o = c.get(&c.place.compute, &["environmentBrowser"]).await?;
    let b = Mor::of(o.at("environmentBrowser")).ok_or_else(|| Fail::new("permission_denied", "The account cannot see what the host supports."))?;
    let r = c.call("QueryConfigOption", &b, "").await?;
    Ok(r.at("returnval").all("guestOSDescriptor").map(|g| g.str("id").to_string()).filter(|g| !g.is_empty()).collect())
}

/// Checks everything that can be known before, and starts the work.
pub async fn start(ctx: &Ctx<'_>, c: &Arc<Client>, asked: &Map<String, Value>) -> Result<Value, Fail> {
    let n = ctx.n;
    // What was asked for goes over the profile.
    let (mut a, mut script, mut product_key) = (Map::new(), String::new(), String::new());
    let pname = text(asked, "profile");
    if !pname.is_empty() {
        let Saved { profile: p, .. } = profiles(n)
            .await?
            .into_iter()
            .find(|p| p.name.eq_ignore_ascii_case(pname))
            .ok_or_else(|| Fail::new("not_found", format!("There is no deployment profile {pname}.")))?;
        (script, product_key) = (p.script.clone(), p.product_key.clone());
        a = json!(p).as_object().cloned().unwrap_or_default();
    }
    a.extend(asked.clone());
    let a = &a;
    let or = |k: &str, d: &str| Some(text(a, k)).filter(|t| !t.is_empty()).unwrap_or(d).to_string();

    let name = valid_name(text(a, "name"))?.to_string();
    free_name(c, &name).await?;
    // Which image, and which system is in it.
    let (raw, nas, disk) = (text(a, "image"), text(a, "nas"), text(a, "path"));
    let mut system = match text(a, "os") {
        "" => None,
        s => {
            Some(images::system(s).ok_or_else(|| Fail::new("not_found", format!("The hub cannot install {s}. Ask for the library list to see what it can.")))?)
        }
    };
    let image = if !disk.is_empty() {
        let p = allowed(ctx, disk)?;
        if !p.path.to_lowercase().ends_with(".vmdk") || !disks::exists(c, &p, ctx.ct).await? {
            return Err(Fail::new("not_found", format!("There is no disk {p}.")));
        }
        Image::Disk(p)
    } else if !nas.is_empty() {
        let seat = n.seat(ctx.caller, "synology_download_file", nas, raw, ctx.ct).await?;
        let sc = synology::client(&seat.ctx()).await?;
        drop(synology::files::open(&seat.ctx(), &sc, raw).await?);
        Image::Nas(Box::new(seat), raw.into())
    } else if raw.starts_with('[') {
        let p = allowed(ctx, raw)?;
        let l = label(c, &p).await?;
        system = system.or(images::recognize(&l));
        match system.map(|s| s.family) {
            Some(Family::Ubuntu | Family::Debian) => Image::Import(p),
            _ => Image::Store(p),
        }
    } else {
        match n.image(raw).await? {
            Some(e) => {
                system = system.or(e.system.as_deref().and_then(images::system));
                Image::Library(e.id)
            }
            None => {
                let s = images::system(raw)
                    .ok_or_else(|| Fail::new("not_found", format!("There is no image or system \"{raw}\". Ask for the library list first.")))?;
                system = Some(s);
                Image::Library(s.id.into())
            }
        }
    };
    let prepared = matches!(image, Image::Disk(_));
    if system.is_none() && !prepared && !matches!(image, Image::Nas(..)) {
        return Err(Fail::invalid("The hub cannot tell which system is in this image. Say it with os, such as windows-server-2022."));
    }
    let family = system.map(|s| s.family);
    if prepared && family == Some(Family::Windows) {
        return Err(Fail::new("unsupported", "Prepared Windows disks cannot be set up this way. Install from an image instead."));
    }

    // Whether the host can carry it.
    let known = guests(c).await.unwrap_or_default();
    let (guest, near) = match system {
        Some(s) => s.guest(&known).ok_or_else(|| Fail::new("unsupported", format!("This version of ESXi does not support {}.", s.name)))?,
        None => ("otherLinux64Guest".into(), false),
    };
    let mut warnings = vec![];
    if near {
        warnings.push(format!(
            "This version of ESXi does not know {}. It runs as {guest}, which VMware does not promise to support.",
            system.map_or("", |s| s.name)
        ));
    }
    if family == Some(Family::Windows) {
        warnings.push("Installing Windows needs a licence of your own. Without a key in the profile it starts as an evaluation or asks for one later.".into());
    }
    let (min_mem, min_disk) = system.map_or((512, 1), |s| (s.min_memory_mb, s.min_disk_gb));
    let (cpus, memory_mb) = (int(a, "cpus").unwrap_or(2), int(a, "memory_mb").unwrap_or(min_mem.max(2048)) / 4 * 4);
    let disk_gb = int(a, "disk_gb").unwrap_or(if prepared { 0 } else { min_disk.max(20) });
    if memory_mb < min_mem || (!prepared && disk_gb < min_disk) {
        return Err(Fail::invalid(format!("{} needs at least {min_mem} MB of memory and {min_disk} GB of disk.", system.map_or("It", |s| s.name))));
    }
    let hw = c.get(&c.place.host, &["summary.hardware", "runtime.inMaintenanceMode"]).await?;
    if hw.flag("runtime.inMaintenanceMode") == Some(true) {
        return Err(Fail::new("wrong_state", "The host is in maintenance mode, where no machine can start."));
    }
    let threads = hw.int("summary.hardware.numCpuThreads").unwrap_or(i64::MAX);
    let memory = hw.int("summary.hardware.memorySize").unwrap_or(i64::MAX) >> 20;
    if cpus > threads || memory_mb > memory {
        return Err(Fail::new("no_resources", format!("The host has {threads} threads and {memory} MB of memory, which is less than asked for.")));
    }
    let provisioning = or("provisioning", "thin");
    // The image lies on the datastore for a while, too.
    let need = 5 + if provisioning == "thin" { min_disk.min(disk_gb.max(1)) } else { disk_gb };
    let store = pick_store(c, text(a, "datastore"), need).await?;
    let network = match (int(a, "vlan"), text(a, "network")) {
        (Some(v), "") => {
            let all = host::networks(c).await?;
            let fit = all.iter().find(|x| x["vlan"] == v && x["for_host"] != true).and_then(|x| x["name"].as_str());
            pick_network(c, fit.ok_or_else(|| Fail::new("not_found", format!("No port group has the VLAN {v}. Add one first.")))?).await?
        }
        (_, n) => pick_network(c, n).await?,
    };
    let efi = match (text(a, "firmware"), family) {
        ("bios", Some(Family::Debian)) => return Err(Fail::new("unsupported", "Debian is only installed with EFI firmware from here.")),
        ("efi", Some(Family::Windows)) => {
            return Err(Fail::new("unsupported", "With EFI firmware Windows waits for a key press before it installs. Use BIOS."));
        }
        (_, Some(Family::Debian)) | ("efi", _) => true,
        _ => false,
    };
    let setup = Setup {
        hostname: or("hostname", &hostname(&name, family == Some(Family::Windows))),
        username: or("username", "hub"),
        ssh_keys: texts(a, "ssh_keys").into_iter().map(|k| k.trim().to_string()).collect(),
        ip: Some(text(a, "ip").to_string()).filter(|t| !t.is_empty()),
        gateway: Some(text(a, "gateway").to_string()).filter(|t| !t.is_empty() && !text(a, "ip").is_empty()),
        dns: texts(a, "dns").into_iter().map(Into::into).collect(),
        timezone: or("timezone", "UTC"),
        keyboard: or("keyboard", "us"),
        packages: texts(a, "packages").into_iter().map(Into::into).collect(),
        script,
        product_key,
        edition: int(a, "edition").unwrap_or(2),
        register: on(a, "register"),
    };
    setup.check(family)?;
    let (credential_id, credential, password) = credential(n, text(a, "credential"), &name).await?;
    let folder = DsPath { store: store.clone(), path: format!("hkmcp-hub/{}", crypto::new_id()) };
    let run = Running {
        vm: String::new(),
        name: name.clone(),
        folder: folder.to_string(),
        setup,
        windows: family == Some(Family::Windows),
        prepared,
        autostart: on(a, "autostart"),
        credential_id,
        credential,
        since: now_ms(),
        warnings,
    };
    let title = format!("Install {} as {name}", system.map_or_else(|| raw.rsplit('/').next().unwrap_or(disk).to_string(), |s| s.name.into()));
    let mut hosts = vec![ctx.h.clone()];
    if let Image::Nas(s, _) = &image {
        hosts.push(s.h.clone());
    }
    let input = asked.clone();
    let spec = Spec { system, image, name, guest, cpus, memory_mb, disk_gb, provisioning, store, network, efi, password, run };
    let me = Seat::of(ctx);
    let plan = Plan { kind: "esxi_deployment", title, hosts: &hosts, input: json!({"asked": input}) };
    n.begin(ctx.caller, plan, move |p| deploy(p, me, spec)).await
}
fn hostname(name: &str, windows: bool) -> String {
    let s: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).take(if windows { 15 } else { 63 }).collect();
    s.trim_matches('-').to_string()
}

/// The password of the account: a stored one, or a new one that only the vault knows.
pub(crate) async fn credential(n: &Native, asked: &str, machine: &str) -> Result<(String, String, String), Fail> {
    if !asked.is_empty() {
        let row: Option<(String, String, Vec<u8>)> =
            sqlx::query_as("SELECT id,name,secret FROM native_credentials WHERE name=? COLLATE NOCASE AND kind='password' AND shared=1")
                .bind(asked)
                .fetch_optional(&n.db)
                .await
                .map_err(Fail::internal)?;
        let (id, name, sealed) =
            row.ok_or_else(|| Fail::new("not_found", format!("There is no stored password \"{asked}\" that may be used for other machines.")))?;
        let s = Secret::open(&n.key, &id, &sealed).map_err(Fail::internal)?;
        return Ok((id, name, s.password.unwrap_or_default()));
    }
    // Letters that nobody mixes up, because people may have to type it into a console.
    let r: [u8; 20] = crypto::random_bytes();
    let password: String =
        r.iter().map(|b| b"abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789-_+=%.,@"[(b & 63) as usize] as char).chain("a7-K".chars()).collect();
    let (id, name) = (crypto::new_id(), format!("{machine} (made by the hub)"));
    let s = Secret { password: Some(password.clone()), ..Default::default() };
    sqlx::query("INSERT INTO native_credentials(id,name,kind,secret,shared,created_at,updated_at) VALUES(?,?,'password',?,1,?,?)")
        .bind(&id)
        .bind(&name)
        .bind(s.seal(&n.key, &id).map_err(Fail::internal)?)
        .bind(now_ms())
        .bind(now_ms())
        .execute(&n.db)
        .await
        .map_err(Fail::internal)?;
    crate::logs::add_secrets(s.known());
    Ok((id, name, password))
}

async fn deploy(p: Progress, me: Seat, mut s: Spec) -> Result<Value, Fail> {
    let me = me.with(&p.task.ct);
    let ctx = me.ctx();
    let c = client(&ctx).await?;
    let folder = DsPath::parse(&s.run.folder)?;
    let r = prepare(&p, &ctx, &c, &mut s, &folder).await;
    if let Err(f) = r {
        // Nothing was installed yet, so nothing of it is worth keeping.
        let ct = CancellationToken::new();
        if !s.run.vm.is_empty() {
            let vm = Mor::new("VirtualMachine", &s.run.vm);
            let _ = c.task("PowerOffVM_Task", &vm, "", &ct, Duration::from_secs(60), |_| {}).await;
            if let Err(e) = c.task("Destroy_Task", &vm, "", &ct, Duration::from_secs(120), |_| {}).await {
                tracing::warn!(target: "native", "{} could not be removed: {}", s.name, e.message);
            }
        }
        let _ = disks::delete(&c, &folder, &ct).await;
        return Err(f);
    }
    finish(p, &ctx, s.run).await
}

/// Everything until the machine runs.
async fn prepare(p: &Progress, ctx: &Ctx<'_>, c: &Arc<Client>, s: &mut Spec, folder: &DsPath) -> Result<(), Fail> {
    let hash = answers::hashed(&s.password)?;
    // The image.
    let entry = match &s.image {
        Image::Library(id) => match p.n.image(id).await? {
            Some(e) => Some(e),
            None => Some(p.n.fetch_image(images::system(id).ok_or_else(|| Fail::new("not_found", "The image is gone from the library."))?, p, 1, 25).await?),
        },
        Image::Import(path) => Some(import(p, &path.to_string(), path.name(), nfc::get(c, path).await?).await?),
        Image::Nas(seat, path) => {
            let seat = seat.as_ref().clone().with(&p.task.ct);
            let sc = synology::client(&seat.ctx()).await?;
            let name = path.rsplit('/').next().unwrap_or("image").to_string();
            let e = import(p, &format!("{}:{path}", seat.h.target.load().name), &name, synology::files::open(&seat.ctx(), &sc, path).await?).await?;
            if s.system.is_none() {
                s.system = e.system.as_deref().and_then(images::system);
                let sys =
                    s.system.ok_or_else(|| Fail::invalid("The hub cannot tell which system is in this image. Say it with os, such as windows-server-2022."))?;
                s.run.setup.check(Some(sys.family))?;
                s.run.windows = sys.family == Family::Windows;
                s.guest = sys
                    .guest(&guests(c).await.unwrap_or_default())
                    .ok_or_else(|| Fail::new("unsupported", format!("This version of ESXi does not support {}.", sys.name)))?
                    .0;
                s.efi = s.efi || sys.family == Family::Debian;
            }
            Some(e)
        }
        _ => None,
    };
    let family = s.system.map_or(Family::Ubuntu, |x| x.family);

    p.step("Preparing the answers for the installer", 27).await?;
    disks::make_folder(c, folder).await?;
    let setup = &s.run.setup;
    let (label, files) = match (s.run.prepared, family) {
        (true, _) => ("CIDATA", answers::cloud(setup, &hash, folder.name())),
        (_, Family::Ubuntu) => ("CIDATA", answers::autoinstall(setup, &hash)),
        (_, Family::RedHat) => ("OEMDRV", vec![("ks.cfg", answers::kickstart(setup, &hash))]),
        (_, Family::Windows) => ("OEMSETUP", answers::autounattend(setup, &s.password)),
        (_, Family::Debian) => ("", vec![]),
    };
    let mut cds = vec![];
    match (&s.image, entry) {
        (Image::Store(path), _) => cds.push(path.clone()),
        (_, Some(e)) => {
            let path = p.n.image_path(&e.id)?;
            let (file, preseed) = (path.clone(), (family == Family::Debian).then(|| answers::preseed(setup, &hash)));
            let own = preseed.is_some();
            let patches = tokio::task::spawn_blocking(move || images::start_alone(&file, family, preseed.as_deref())).await.map_err(Fail::internal)??;
            // Images without secrets in them stay on the datastore for the next time.
            let to = if own {
                folder.join("install.iso")
            } else {
                DsPath { store: folder.store.clone(), path: format!("hkmcp-hub/images/{}{}.iso", e.id, if patches.is_empty() { "" } else { "-auto" }) }
            };
            if own || !there(c, &to, e.size, ctx.ct).await? {
                p.step("Copying the image to the host", 30).await?;
                disks::make_folder(c, &to.parent()).await?;
                let (src, meter) = Source::file(&path).await?.patched(patches).watched(p.task.ct.clone());
                let _shown = p.follow(meter, e.size, 30, 50);
                nfc::put(c, &to, src).await?;
                if !there(c, &to, e.size, ctx.ct).await? {
                    return Err(Fail::new("incomplete", "The image did not arrive completely."));
                }
            }
            cds.push(to);
        }
        _ => {}
    }
    if !files.is_empty() {
        let f: Vec<(&str, &[u8])> = files.iter().map(|f| (f.0, f.1.as_slice())).collect();
        let to = folder.join("answers.iso");
        nfc::put(c, &to, images::seed(label, &f)).await?;
        cds.push(to);
    }
    if s.run.windows {
        // Every host brings this one along.
        cds.push(DsPath { store: String::new(), path: "/vmimages/tools-isoimages/windows.iso".into() });
    }

    p.step("Creating the machine", 52).await?;
    // Someone may have taken the name while the image was on its way.
    free_name(c, &s.name).await?;
    let notes = format!("Installed by HKMCP Hub on {}", chrono::Utc::now().format("%Y-%m-%d"));
    let new = New {
        name: &s.name,
        guest: &s.guest,
        cpus: s.cpus,
        memory_mb: s.memory_mb,
        disk_gb: if s.run.prepared { 0 } else { s.disk_gb },
        provisioning: &s.provisioning,
        disk_file: None,
        store: &s.store,
        network: (&s.network.0, &s.network.1),
        efi: s.efi,
        notes: &notes,
        images: &cds,
        extra: &[],
    };
    let vm = machines::create(c, &new, ctx.ct).await?;
    s.run.vm = vm.id.clone();
    if let Image::Disk(from) = &s.image {
        p.step("Copying the prepared disk", 55).await?;
        let o = c.get(&vm, &["config.files.vmPathName"]).await?;
        let to = DsPath::parse(o.str("config.files.vmPathName"))?.parent().join(&format!("{}.vmdk", s.name));
        disks::copy(c, from, &to, &s.provisioning, ctx.ct, |x| p.percent(55 + x * 15 / 100)).await?;
        if s.disk_gb > 0 {
            disks::extend(c, &to, s.disk_gb, ctx.ct).await?;
        }
        disks::attach_to(ctx, c, &vm, &to).await?;
    }

    p.step("Starting the machine", 70).await?;
    c.task("PowerOnVM_Task", &vm, "", ctx.ct, Duration::from_secs(120), |_| {}).await?;
    s.run.since = now_ms();
    p.remember("installing", json!(s.run)).await;
    Ok(())
}
async fn import(p: &Progress, source: &str, name: &str, s: Source) -> Result<images::Entry, Fail> {
    let id = images::id_for(name);
    if let Some(e) = p.n.image(&id).await?.filter(|e| e.size == s.size && e.source == source) {
        return Ok(e);
    }
    p.step("Copying the image into the library", 2).await?;
    let size = s.size;
    let (s, meter) = s.watched(p.task.ct.clone());
    let _shown = p.follow(meter, size, 2, 25);
    p.n.add_image(&id, name, source, None, s).await
}
async fn there(c: &Client, f: &DsPath, size: u64, ct: &CancellationToken) -> Result<bool, Fail> {
    match disks::search(c, &f.parent(), &[f.name()], false, ct).await {
        Ok(l) => Ok(l.iter().any(|x| x["size"].as_u64() == Some(size))),
        Err(f) if f.code == "not_found" => Ok(false),
        Err(f) => Err(f),
    }
}

/// Goes on with an installation that ran when the hub was stopped.
pub async fn recover(p: Progress, input: Value) -> Result<Value, Fail> {
    let run: Running = serde_json::from_value(input["installing"].clone()).map_err(Fail::internal)?;
    let h = p.n.host(p.task.targets.first().map_or("", String::as_str)).ok_or_else(|| Fail::new("not_found", "The host is no longer set up in the hub."))?;
    let caller = Caller { from: From::Admin, user_id: String::new(), user: "Hub".into(), client_id: String::new(), client: "Hub".into(), confirmed: true };
    let me = Seat { n: p.n.clone(), h, caller, reach: Reach::Unlisted, ct: p.task.ct.clone() };
    finish(p, &me.ctx(), run).await
}

/// Everything after the start. Runs again after a restart of the hub, so each step can be done twice.
async fn finish(p: Progress, ctx: &Ctx<'_>, mut r: Running) -> Result<Value, Fail> {
    let c = client(ctx).await?;
    let vm = Mor::new("VirtualMachine", &r.vm);
    let folder = DsPath::parse(&r.folder)?;
    let pause = Duration::from_millis(if cfg!(feature = "test-tools") { 200 } else { 10_000 });
    let mut lost = 0;
    if !r.prepared {
        p.step("Installing the system", 72).await?;
        loop {
            p.check()?;
            match c.get(&vm, &["runtime.powerState", "runtime.question"]).await {
                Ok(o) => {
                    lost = 0;
                    if power(o.str("runtime.powerState")) == "off" {
                        break;
                    }
                    if let Some(q) = o.opt("runtime.question.text") {
                        return Err(Fail::new("question", format!("The host waits for an answer in the machine's console: {q}")));
                    }
                }
                Err(f) if f.code == "not_found" => return Err(Fail::new("not_found", "The machine was deleted while it installed.")),
                // The host may be away for a moment. The installation does not need it to be asked.
                Err(f) if lost < 30 && f.code != "auth_failed" => {
                    lost += 1;
                    tracing::warn!(target: "native", "{}: {}", r.name, f.message);
                }
                Err(f) => return Err(f),
            }
            let mins = (now_ms() - r.since) / 60_000;
            if mins > 180 {
                return Err(Fail::new(
                    "timeout",
                    "The installation did not end within three hours. Look at the machine's console in the host's own interface. The machine was kept.",
                ));
            }
            p.percent(72 + mins.min(15));
            tokio::select! {
                () = tokio::time::sleep(pause) => {}
                () = p.task.ct.cancelled() => {}
            }
        }
        p.step("Taking the installation discs out", 88).await?;
        disks::set_cd(ctx, &c, &vm, None).await?;
        if let Err(f) = disks::delete(&c, &folder, &p.task.ct).await
            && f.code != "not_found"
        {
            r.warnings.push(format!("The folder {folder} with the installation answers could not be deleted: {}", f.message));
        }
        p.step("Starting the new system", 90).await?;
        c.task("PowerOnVM_Task", &vm, "", &p.task.ct, Duration::from_secs(120), |_| {}).await?;
    }
    if r.autostart {
        machines::autostart(&c, &vm, true, 0).await.unwrap_or_else(|f| r.warnings.push(format!("It does not start with the host yet: {}", f.message)));
    }

    p.step("Waiting for the new system", 92).await?;
    let until = now_ms() + if cfg!(feature = "test-tools") { 5_000 } else { (if r.prepared { 30 } else { 15 }) * 60_000 };
    let (mut ip, mut tools, mut ssh) = (r.setup.fixed(), false, false);
    let wants_ssh = !r.windows || r.setup.register;
    while now_ms() < until {
        p.check()?;
        if let Ok(o) = c.get(&vm, &["guest.toolsRunningStatus", "guest.ipAddress", "guest.hostName"]).await {
            tools = o.str("guest.toolsRunningStatus") == "guestToolsRunning";
            if let Some(a) = o.opt("guest.ipAddress").filter(|a| a.parse::<std::net::Ipv4Addr>().is_ok_and(|a| !a.is_link_local())) {
                ip = ip.or(Some(a.to_string()));
            }
        }
        if let (true, Some(a)) = (wants_ssh, &ip) {
            ssh = tokio::time::timeout(Duration::from_secs(3), tokio::net::TcpStream::connect((a.as_str(), 22))).await.is_ok_and(|r| r.is_ok());
        }
        if ssh || (!wants_ssh && tools && ip.is_some()) {
            break;
        }
        tokio::select! {
            () = tokio::time::sleep(pause) => {}
            () = p.task.ct.cancelled() => {}
        }
    }
    if !tools {
        r.warnings.push("VMware Tools did not report from the new system.".into());
    }
    if wants_ssh && !ssh {
        r.warnings.push(format!("SSH did not answer{} yet. The hub may be in another network.", ip.as_ref().map(|i| format!(" at {i}")).unwrap_or_default()));
    }
    if r.prepared {
        // Cloud images read the disc only at the first start.
        disks::set_cd(ctx, &c, &vm, None).await.map(drop).unwrap_or_else(|f| r.warnings.push(f.message));
        let _ = disks::delete(&c, &folder, &p.task.ct).await;
    }
    let registered = match (&ip, r.setup.register) {
        (Some(a), true) => {
            p.step("Adding it to the hub", 98).await?;
            match register(&p.n, &r, a).await {
                Ok(v) => v,
                Err(f) => {
                    r.warnings.push(format!("It could not be added to the hub: {}", f.message));
                    Value::Null
                }
            }
        }
        (None, true) => {
            r.warnings.push("Its address is not known, so it was not added to the hub.".into());
            Value::Null
        }
        _ => Value::Null,
    };
    if let Some(l) = registered["note"].as_str() {
        r.warnings.push(l.into());
    }
    Ok(json!({
        "vm": r.vm, "name": r.name, "hostname": r.setup.hostname, "ip": ip, "username": r.setup.username, "password_stored_as": r.credential,
        "tools_running": tools, "ssh_answers": ssh, "starts_with_host": r.autostart, "packages": r.setup.packages, "registered": registered["name"],
        "minutes": (now_ms() - r.since) / 60_000, "verified": tools || ssh, "warnings": r.warnings,
    }))
}

/// The new machine as a device of the hub, closed to AI apps.
async fn register(n: &Arc<Native>, r: &Running, ip: &str) -> Result<Value, Fail> {
    let m = if r.windows { Manager::Windows } else { Manager::Ssh };
    let used: Vec<(String, String)> =
        sqlx::query_as("SELECT name,host FROM native_targets WHERE manager=?").bind(m.as_str()).fetch_all(&n.db).await.map_err(Fail::internal)?;
    if let Some(u) = used.iter().find(|u| u.1 == ip) {
        return Ok(json!({"name": u.0, "note": format!("The hub has a device with the address {ip} already: {}. It was left as it is.", u.0)}));
    }
    let name = (1..)
        .map(|i| if i == 1 { r.name.clone() } else { format!("{} {i}", r.name) })
        .find(|x| !used.iter().any(|u| u.0.eq_ignore_ascii_case(x)))
        .unwrap_or_default();
    let now = now_ms();
    sqlx::query("INSERT INTO native_targets(id,manager,name,description,connection,host,port,username,auth,credential_id,enabled,created_at,updated_at,mcp_enabled) VALUES(?,?,?,?,'ssh',?,22,?,'password',?,1,?,?,0)")
        .bind(crypto::new_id())
        .bind(m.as_str())
        .bind(&name)
        .bind("Installed by the hub")
        .bind(ip)
        .bind(&r.setup.username)
        .bind(&r.credential_id)
        .bind(now)
        .bind(now)
        .execute(&n.db)
        .await
        .map_err(Fail::internal)?;
    n.reload().await.map_err(Fail::internal)?;
    Ok(
        json!({"name": name, "note": format!("{name} was added to the {} Manager. An administrator has to confirm its host key, and to allow AI access if that is wanted.", if r.windows { "Windows" } else { "SSH" })}),
    )
}

/// Copies an image of the library to a datastore.
async fn upload_iso(ctx: &Ctx<'_>, c: &Arc<Client>, a: &Map<String, Value>) -> Result<Value, Fail> {
    let e = ctx.n.image(text(a, "image")).await?.ok_or_else(|| Fail::new("not_found", "There is no such image in the library."))?;
    let to = allowed(ctx, text(a, "path"))?;
    if !to.path.to_lowercase().ends_with(".iso") {
        return Err(Fail::invalid("path must end with .iso"));
    }
    if disks::exists(c, &to, ctx.ct).await? {
        return Err(Fail::new("exists", format!("{to} exists already.")));
    }
    pick_store(c, &to.store, (e.size >> 30) as i64 + 1).await?;
    let plan = Plan {
        kind: "esxi_upload",
        title: format!("Copy {} to {to}", e.name),
        hosts: std::slice::from_ref(ctx.h),
        input: json!({"image": e.id, "path": to.to_string()}),
    };
    let c = c.clone();
    ctx.n
        .begin(ctx.caller, plan, move |p| async move {
            p.step("Copying the image", 1).await?;
            disks::make_folder(&c, &to.parent()).await?;
            let (s, meter) = Source::file(&p.n.image_path(&e.id)?).await?.watched(p.task.ct.clone());
            let shown = p.follow(meter.clone(), e.size, 1, 98);
            let r = nfc::put(&c, &to, s).await;
            drop(shown);
            let ok = r.is_ok() && there(&c, &to, e.size, &p.task.ct).await? && meter.sha256().as_deref() == Some(e.sha256.as_str());
            if !ok {
                let _ = disks::delete(&c, &to, &CancellationToken::new()).await;
                return Err(r.err().unwrap_or_else(|| Fail::new("incomplete", "The image did not arrive completely.")));
            }
            Ok(json!({"path": to.to_string(), "size": e.size, "sha256": e.sha256}))
        })
        .await
}

pub(super) async fn run(ctx: &Ctx<'_>, c: &Arc<Client>, op: &str, a: &Map<String, Value>) -> Result<Value, Fail> {
    match op {
        "deploy_os" | "deploy_image" | "provision_vm" => start(ctx, c, a).await,
        "upload_iso" => upload_iso(ctx, c, a).await,
        "backup_vm" => super::backup::start(ctx, c, a).await,
        "list_backups" => super::backup::list(ctx, a).await,
        "restore_vm" => super::backup::restore(ctx, c, a).await,
        _ => Err(Fail::invalid(format!("unknown operation esxi_{op}"))),
    }
}
