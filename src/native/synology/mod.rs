//! Synology NAS over the Web API of DSM 6.2 and 7.
//!
//! Every device says itself which APIs it has. What the hub asks is written down here operation by operation; there is no
//! way to send a request that is not in this folder. Only some of the APIs have a public guide from Synology. Operations
//! that use one of the others are marked as experimental and can be turned off for a device.
pub mod files;
pub mod tools;

mod docker;
mod media;
mod storage;
mod system;

use super::{
    Ctx, Fail, ops,
    remote::{self, Http},
    target::{Secret, Target},
};
use crate::settings::now_ms;
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicI64, AtomicU64, Ordering::SeqCst},
    },
    time::Duration,
};

/// The name DSM shows for the hub in its list of trusted devices.
const DEVICE: &str = "HKMCP Hub";

/// One API as the device describes it.
#[derive(Debug, Clone, PartialEq)]
pub struct Api {
    path: String,
    min: u32,
    max: u32,
    /// Values are written as JSON.
    json: bool,
}
pub type Apis = HashMap<String, Api>;

#[derive(Default, Clone)]
struct Session {
    sid: String,
    token: String,
}

pub struct Client {
    pub http: Http,
    user: String,
    secret: Secret,
    timeout: Duration,
    session: RwLock<Session>,
    signing: tokio::sync::Mutex<()>,
    generation: AtomicU64,
    apis: RwLock<Arc<Apis>>,
    read_at: AtomicI64,
    /// Lists that DSM needs long for, kept for a short time: when, and what.
    short: Mutex<HashMap<&'static str, (i64, Value)>>,
}

/// Reads the answer of `SYNO.API.Info`.
pub fn parse_apis(data: &Value) -> Apis {
    let n = |v: &Value| v.as_u64().and_then(|n| u32::try_from(n).ok());
    data.as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| {
            let path = v["path"].as_str()?;
            // It becomes part of an address, so nothing but a plain path will do.
            let plain = !path.is_empty()
                && !path.contains("..")
                && path.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-'))
                && !path.starts_with('/');
            (plain && k.starts_with("SYNO.")).then(|| {
                (
                    k.clone(),
                    Api { path: path.into(), min: n(&v["minVersion"]).unwrap_or(1), max: n(&v["maxVersion"]).unwrap_or(1), json: v["requestFormat"] == "JSON" },
                )
            })
        })
        .collect()
}
/// The newest version that both sides know.
fn version(a: &Api, known: u32) -> Option<u32> {
    let v = a.max.min(known);
    (v >= a.min).then_some(v)
}
fn encode(json: bool, v: &Value) -> String {
    match v {
        Value::String(s) if !json => s.clone(),
        v => v.to_string(),
    }
}

/// What an error number means. The same number means something else in each part of DSM.
fn fault(api: &str, method: &str, e: &Value) -> Fail {
    let code = e["code"].as_i64().unwrap_or(100);
    // Requests about several files say for each one what went wrong.
    let inner = e["errors"].as_array().and_then(|l| l.first()).and_then(|x| x["code"].as_i64());
    let n = if (900..2200).contains(&code) { inner.unwrap_or(code) } else { code };
    let (c, text): (&'static str, &str) = match n {
        102 => ("unsupported", "This device does not have the needed function. The package for it may be missing or turned off."),
        103 | 104 => ("unsupported", "The version of this function on the device is another one than the hub knows."),
        105 | 160 => ("permission_denied", "The account may not do this on the NAS. Many functions need an account of the group administrators."),
        106 | 107 | 119 => ("session", "The session has ended."),
        109..=111 | 117 | 118 => ("busy", "The NAS is busy or its network is unstable."),
        108 => ("closed", "The NAS did not take the file."),
        114 | 101 | 120 => ("invalid_request", "The NAS misses a value or refuses one."),
        115 => ("permission_denied", "The account may not upload files there."),
        150 => ("session", "The address of the hub changed during the session."),
        _ if api.starts_with("SYNO.API.Auth") => match n {
            400 => ("auth_failed", "The NAS refused the user name or password."),
            401 => ("auth_failed", "This account is turned off on the NAS."),
            402 => ("auth_failed", "This account may not sign in to DSM."),
            403 | 406 => ("otp_required", "This account uses 2-factor authentication. Enter a current code once; the hub is a trusted device from then on."),
            404 => ("otp_required", "The code for the 2-factor authentication is wrong or too old."),
            407 | 411 => {
                ("auth_failed", "The NAS blocks the hub's address or the account after too many wrong tries. Check Control Panel > Security > Protection.")
            }
            408..=410 => ("auth_failed", "The password of this account has expired. Change it in DSM first."),
            _ => ("auth_failed", "The NAS refused the sign-in."),
        },
        _ if api.starts_with("SYNO.FileStation") => match n {
            400 | 401 => ("invalid_request", "File Station refused the request."),
            402 | 421 => ("busy", "File Station is busy, or something uses the file."),
            403..=405 | 407 => ("permission_denied", "The account may not do this with the file or folder."),
            408 => ("not_found", "There is no such file or folder."),
            411 => ("permission_denied", "The file system is read-only."),
            412 | 413 => ("invalid_request", "The name is too long."),
            414 => ("exists", "There is a file or folder with this name already."),
            415 | 416 => ("no_space", "There is not enough space, or the quota is used up."),
            418..=420 => ("invalid_request", "The name is not allowed."),
            599 => ("not_found", "There is no such work on the NAS any more."),
            _ => ("synology", "File Station could not do it."),
        },
        _ if api.starts_with("SYNO.DownloadStation") => match n {
            402 => ("permission_denied", "The target folder is not allowed."),
            403 | 406 => ("not_found", "The target folder does not exist, or no default one is set in Download Station."),
            404 => ("not_found", "There is no such download."),
            405 => ("wrong_state", "The download is in a state that does not fit."),
            _ => ("synology", "Download Station could not do it."),
        },
        _ if api.starts_with("SYNO.SurveillanceStation") => match n {
            402 => ("wrong_state", "The camera is turned off."),
            403 => ("license", "There is no licence for this camera."),
            _ => ("synology", "Surveillance Station could not do it."),
        },
        _ => ("synology", "The NAS could not do it."),
    };
    Fail::new(c, format!("{text} (error {n}{}, {api} {method})", if n == code { String::new() } else { format!(" in {code}") }))
}

impl Client {
    pub async fn open(t: &Target, secret: Secret, connect: Duration, timeout: Duration) -> Result<Self, Fail> {
        let c = Self {
            http: Http::new(t, connect)?,
            user: t.username.clone(),
            secret,
            timeout,
            session: Default::default(),
            signing: Default::default(),
            generation: Default::default(),
            apis: Default::default(),
            read_at: Default::default(),
            short: Default::default(),
        };
        c.read_apis().await?;
        c.login("").await?;
        Ok(c)
    }

    /// Signs in once with a code of the 2-factor authentication. Returns what makes the hub a trusted device.
    pub async fn trust(t: &Target, secret: Secret, code: &str, connect: Duration, timeout: Duration) -> Result<String, Fail> {
        if code.len() > 12 || code.len() < 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
            return Err(Fail::invalid("The code has at least six digits"));
        }
        let c = Self {
            http: Http::new(t, connect)?,
            user: t.username.clone(),
            secret: Secret { device: None, ..secret },
            timeout,
            session: Default::default(),
            signing: Default::default(),
            generation: Default::default(),
            apis: Default::default(),
            read_at: Default::default(),
            short: Default::default(),
        };
        c.read_apis().await?;
        let did = c.login(code).await?;
        c.logout().await;
        did.ok_or_else(|| {
            Fail::new("unsupported", "The NAS did not make the hub a trusted device. Use an account without 2-factor authentication that only the hub uses.")
        })
    }

    async fn read_apis(&self) -> Result<(), Fail> {
        // The one request whose place is the same on every version. Needs no sign-in.
        let r = self
            .http
            .client
            .get(format!("{}/webapi/query.cgi?api=SYNO.API.Info&version=1&method=query&query=all", self.http.base))
            .timeout(self.timeout)
            .send()
            .await
            .map_err(|e| self.http.fail(e))?;
        let not = || Fail::new("not_synology", "What answers there is not a Synology NAS. The port of DSM for https is usually 5001.");
        if !r.status().is_success() {
            return Err(not());
        }
        let v: Value = serde_json::from_slice(&remote::body(&self.http, r, 8 << 20).await?).map_err(|_| not())?;
        let apis = parse_apis(&v["data"]);
        if !apis.contains_key("SYNO.API.Auth") {
            return Err(not());
        }
        *self.apis.write().unwrap() = Arc::new(apis);
        self.read_at.store(now_ms(), SeqCst);
        Ok(())
    }
    /// Asks the device again what it can do.
    pub async fn refresh(&self) -> Result<(), Fail> {
        self.short.lock().unwrap().clear();
        self.read_apis().await
    }
    pub fn apis(&self) -> Arc<Apis> {
        self.apis.read().unwrap().clone()
    }
    pub fn has(&self, api: &str) -> bool {
        self.apis.read().unwrap().contains_key(api)
    }

    async fn login(&self, code: &str) -> Result<Option<String>, Fail> {
        let a = self.apis().get("SYNO.API.Auth").cloned().ok_or_else(|| Fail::new("not_synology", "The NAS has no sign-in."))?;
        let v = version(&a, 7).unwrap_or(a.max).to_string();
        let password = self.secret.password.as_deref().unwrap_or("");
        let mut f = vec![
            ("api", "SYNO.API.Auth"),
            ("version", &v),
            ("method", "login"),
            ("account", &self.user),
            ("passwd", password),
            ("format", "sid"),
            ("enable_syno_token", "yes"),
        ];
        if !code.is_empty() {
            f.extend([("otp_code", code), ("enable_device_token", "yes"), ("device_name", DEVICE)]);
        } else if let Some(d) = &self.secret.device {
            f.extend([("device_id", d.as_str()), ("device_name", DEVICE)]);
        }
        let r = self
            .http
            .client
            .post(format!("{}/webapi/{}", self.http.base, a.path))
            .timeout(self.timeout)
            .form(&f)
            .send()
            .await
            .map_err(|e| self.http.fail(e))?;
        let d = self.answer("SYNO.API.Auth", "login", r).await?;
        let s = Session { sid: d["sid"].as_str().unwrap_or("").into(), token: d["synotoken"].as_str().unwrap_or("").into() };
        if s.sid.is_empty() {
            return Err(Fail::new("auth_failed", "The NAS opened no session."));
        }
        crate::logs::add_secrets([s.sid.clone(), s.token.clone()]);
        *self.session.write().unwrap() = s;
        Ok(d["did"].as_str().or(d["device_id"].as_str()).filter(|d| !d.is_empty()).map(str::to_string))
    }
    pub async fn logout(&self) {
        let _ = self.call("SYNO.API.Auth", "logout", 7, &[]).await;
    }

    /// The form of a request, with the session in the body, where no log of a proxy sees it.
    fn form(&self, api: &str, method: &str, known: u32, params: &[(&str, Value)]) -> Result<(String, Vec<(String, String)>), Fail> {
        let apis = self.apis();
        let a = apis.get(api).ok_or_else(|| {
            Fail::new("unsupported", format!("{} does not have this function ({api}). The package for it may be missing or turned off.", self.http.name))
        })?;
        let v = version(a, known).ok_or_else(|| Fail::new("unsupported", format!("{api} on {} is newer than this hub knows.", self.http.name)))?;
        let mut f: Vec<(String, String)> = vec![("api".into(), api.into()), ("version".into(), v.to_string()), ("method".into(), method.into())];
        f.extend(params.iter().filter(|p| !p.1.is_null()).map(|(k, v)| (k.to_string(), encode(a.json, v))));
        f.push(("_sid".into(), self.session.read().unwrap().sid.clone()));
        Ok((a.path.clone(), f))
    }
    fn request(&self, path: &str) -> reqwest::RequestBuilder {
        let r = self.http.client.post(format!("{}/webapi/{path}", self.http.base));
        let t = self.session.read().unwrap().token.clone();
        if t.is_empty() { r } else { r.header("X-SYNO-TOKEN", t) }
    }
    /// Runs a request again after a new sign-in when the session had ended. DSM looks at the session first, so nothing
    /// was done yet.
    async fn signed<T, Fut: Future<Output = Result<T, Fail>>>(&self, ask: impl Fn() -> Fut) -> Result<T, Fail> {
        let before = self.generation.load(SeqCst);
        match ask().await {
            Err(f) if f.code == "session" => {
                {
                    let _one = self.signing.lock().await;
                    if self.generation.load(SeqCst) == before {
                        self.login("").await?;
                        self.generation.fetch_add(1, SeqCst);
                    }
                }
                ask().await
            }
            r => r,
        }
    }

    /// Sends one request. `known` is the newest version this hub was written for.
    pub async fn call(&self, api: &str, method: &str, known: u32, params: &[(&str, Value)]) -> Result<Value, Fail> {
        self.call_for(api, method, known, params, self.timeout).await
    }
    pub async fn call_for(&self, api: &str, method: &str, known: u32, params: &[(&str, Value)], timeout: Duration) -> Result<Value, Fail> {
        self.signed(|| async {
            let (path, f) = self.form(api, method, known, params)?;
            let r = self.request(&path).timeout(timeout).form(&f).send().await.map_err(|e| self.http.fail(e))?;
            self.answer(api, method, r).await
        })
        .await
    }
    async fn answer(&self, api: &str, method: &str, r: reqwest::Response) -> Result<Value, Fail> {
        let status = r.status();
        let data = remote::body(&self.http, r, 64 << 20).await?;
        let v: Value = serde_json::from_slice(&data).map_err(|_| {
            if status.is_success() {
                Fail::new("synology", format!("The NAS sent an answer that cannot be read ({api} {method})."))
            } else {
                Fail::new("synology", format!("The NAS answered with the error {status} ({api} {method})."))
            }
        })?;
        match &v["success"] {
            Value::Bool(false) => Err(fault(api, method, &v["error"])),
            // A few older answers have no envelope.
            Value::Bool(true) => Ok(v.get("data").cloned().unwrap_or(Value::Null)),
            _ => Ok(v),
        }
    }
    /// Opens something that is not JSON: a file, a picture, a recording. An error still comes as JSON.
    pub async fn open_stream(&self, api: &str, method: &str, known: u32, params: &[(&str, Value)]) -> Result<reqwest::Response, Fail> {
        self.signed(|| async {
            let (path, f) = self.form(api, method, known, params)?;
            let send = self.request(&path).form(&f).send();
            let r = tokio::time::timeout(self.timeout, send)
                .await
                .map_err(|_| Fail::new("timeout", format!("{} did not answer in time.", self.http.name)))?
                .map_err(|e| self.http.fail(e))?;
            let kind = r.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_lowercase();
            let attached = r.headers().contains_key("content-disposition");
            if !r.status().is_success() {
                let code = if r.status().as_u16() == 404 { "not_found" } else { "synology" };
                return Err(Fail::new(code, format!("The NAS answered with the error {} ({api} {method}).", r.status())));
            }
            if !attached && (kind.contains("json") || kind.starts_with("text/")) {
                self.answer(api, method, r).await?;
                return Err(Fail::new("synology", format!("The NAS sent no file ({api} {method}).")));
            }
            Ok(r)
        })
        .await
    }
    /// A small binary answer with its type.
    pub async fn bytes(&self, api: &str, method: &str, known: u32, params: &[(&str, Value)], max: usize) -> Result<(String, Vec<u8>), Fail> {
        let r = self.open_stream(api, method, known, params).await?;
        let kind = r
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("application/octet-stream")
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        let data = tokio::time::timeout(self.timeout, remote::body(&self.http, r, max))
            .await
            .map_err(|_| Fail::new("timeout", "The NAS did not send all of it in time."))??;
        Ok((kind, data))
    }

    /// A list that is slow to make and rarely changes, asked for at most once in `secs`.
    async fn kept(&self, key: &'static str, secs: i64, ask: impl Future<Output = Result<Value, Fail>>) -> Result<Value, Fail> {
        if let Some((at, v)) = self.short.lock().unwrap().get(key)
            && now_ms() - at < secs * 1000
        {
            return Ok(v.clone());
        }
        let v = ask.await?;
        self.short.lock().unwrap().insert(key, (now_ms(), v.clone()));
        Ok(v)
    }
}

pub(crate) async fn client(ctx: &Ctx<'_>) -> Result<Arc<Client>, Fail> {
    match ctx.n.session(ctx.h).await? {
        remote::Session::Synology(c) => Ok(c),
        remote::Session::Esxi(_) => Err(Fail::internal("a session of another kind")),
    }
}

/// What a device can do for the hub, and which API shows that.
pub const FEATURES: &[(&str, &str, &[&str])] = &[
    ("system", "System", &["SYNO.Core.System"]),
    ("storage", "Storage", &["SYNO.Storage.CGI.Storage"]),
    ("files", "File Station", &["SYNO.FileStation.List"]),
    ("users", "Users and groups", &["SYNO.Core.User", "SYNO.Core.Group"]),
    ("packages", "Package Center", &["SYNO.Core.Package"]),
    ("docker", "Container Manager", &["SYNO.Docker.Container"]),
    ("projects", "Compose projects", &["SYNO.Docker.Project"]),
    ("backup", "Hyper Backup", &["SYNO.Backup.Task"]),
    ("snapshots", "Snapshots of shared folders", &["SYNO.Core.Share.Snapshot"]),
    ("network", "Network", &["SYNO.Core.Network"]),
    ("reverse_proxy", "Reverse proxy", &["SYNO.Core.AppPortal.ReverseProxy"]),
    ("certificates", "Certificates", &["SYNO.Core.Certificate.CRT"]),
    ("surveillance", "Surveillance Station", &["SYNO.SurveillanceStation.Camera"]),
    ("drive", "Synology Drive", &["SYNO.SynologyDrive.Files"]),
    ("photos", "Synology Photos", &["SYNO.Foto.Browse.Item"]),
    ("downloads", "Download Station", &["SYNO.DownloadStation.Task", "SYNO.DownloadStation2.Task"]),
    ("cloud_sync", "Cloud Sync", &["SYNO.CloudSync"]),
    ("vpn", "VPN Server", &["SYNO.VPNServer.Management.Connection"]),
    ("web_station", "Web Station", &["SYNO.WebStation.Status"]),
    ("log_center", "Log Center", &["SYNO.LogCenter.Log"]),
    ("active_insight", "Active Insight", &["SYNO.ActiveInsight.Package"]),
    ("note_station", "Note Station", &["SYNO.NoteStation.Info"]),
    ("office", "Synology Office", &["SYNO.Office.Info"]),
    ("virtual_machines", "Virtual Machine Manager", &["SYNO.Virtualization.API.Guest"]),
    ("ai", "AI Console", &["SYNO.AI.Config"]),
];
/// What the hub uses of a device, by feature.
pub fn features(apis: &Apis) -> Map<String, Value> {
    FEATURES.iter().map(|(k, _, any)| (k.to_string(), json!(any.iter().any(|a| apis.contains_key(*a))))).collect()
}

pub async fn detect(ctx: &Ctx<'_>) -> Result<(), Fail> {
    let c = client(ctx).await?;
    let f = facts(&c).await?;
    ctx.n.keep_facts(ctx.h, &f).await;
    Ok(())
}
async fn facts(c: &Client) -> Result<Value, Fail> {
    let d = c.call("SYNO.DSM.Info", "getinfo", 2, &[]).await?;
    // Only administrators may see this one. Everyone else still has files, photos and so on.
    let s = match c.call("SYNO.Core.System", "info", 3, &[]).await {
        Ok(v) => Some(v),
        Err(f) if matches!(f.code, "permission_denied" | "unsupported") => None,
        Err(f) => return Err(f),
    };
    let none = Value::Null;
    let s = s.as_ref().unwrap_or(&none);
    let apis = c.apis();
    let version = d["version_string"].as_str().unwrap_or("DSM").to_string();
    let model =
        [&s["cpu_vendor"], &s["cpu_family"], &s["cpu_series"]].iter().filter_map(|v| v.as_str()).filter(|v| !v.is_empty()).collect::<Vec<_>>().join(" ");
    Ok(json!({
        "os": version, "version": d["version"], "model": d["model"], "serial": d["serial"], "memory": d["ram"].as_i64().map(|m| m << 20),
        "cpu_model": model, "cpu_cores": s["cpu_cores"],
        "administrator": !s.is_null(), "features": features(&apis), "apis": apis.len(), "apis_at": c.read_at.load(SeqCst),
    }))
}
/// What will not work, for the dashboard.
pub fn limits(f: &Value) -> Vec<String> {
    let mut out = vec![];
    if f["administrator"] == false {
        out.push("The account is not in the group administrators, so DSM only shows it files and the apps it may use. System, storage, users, packages and containers need an administrator.".into());
    }
    if f["version"].as_str().and_then(|v| v.parse::<u32>().ok()).is_some_and(|v| v < 23739) {
        out.push("This version of DSM is older than 6.2, which the hub was not made for.".into());
    }
    out
}

/// Free bytes on the volume of a shared folder. Accounts without administrator rights cannot ask.
pub async fn free(c: &Client, path: &str) -> Option<i64> {
    let share = path.trim_start_matches('/').split('/').next()?;
    let volume = storage::shares(c).await.ok()?.into_iter().find(|s| s["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(share)))?["volume"].clone();
    storage::volumes(&storage::load(c).await.ok()?).iter().find(|v| v["mount"] == volume)?["available"].as_i64()
}

/// Load in the form the dashboard's tables know from other servers.
pub async fn status(ctx: &Ctx<'_>) -> Result<Value, Fail> {
    let c = client(ctx).await?;
    system::usage(&c).await
}

/// Operations that use an API without a public guide.
pub fn experimental(op: &str) -> bool {
    const DOCUMENTED: &[&str] = &[
        "info",
        "test_connection",
        "discover_capabilities",
        "system_info",
        "list_cameras",
        "camera_status",
        "camera_snapshot",
        "list_recordings",
        "search_recordings",
        "download_recording",
    ];
    let Some(o) = ops::find(&format!("synology_{op}")) else { return true };
    use ops::Category as C;
    !(DOCUMENTED.contains(&op) || op.starts_with("job_") || op.starts_with("list_devices") || matches!(o.category, C::Files | C::Downloads))
}
/// Pictures, recordings and photos: what people see, not what machines need.
pub fn shows_media(op: &str) -> bool {
    matches!(op, "camera_snapshot" | "download_recording" | "photos_thumbnail" | "photos_download")
}

pub async fn run(ctx: &Ctx<'_>, op: &str, a: &Map<String, Value>) -> Result<Value, Fail> {
    let t = ctx.h.target.load_full();
    if !t.config.experimental && experimental(op) {
        return Err(Fail::new(
            "not_allowed",
            format!("This uses an interface without a public guide from Synology. Experimental functions are turned off for {}.", t.name),
        ));
    }
    if !t.config.media && shows_media(op) && !ctx.admin() {
        return Err(Fail::new(
            "not_allowed",
            format!("AI apps may not see camera pictures, recordings and photos of {}. An administrator can allow it in the device's settings.", t.name),
        ));
    }
    let c = client(ctx).await?;
    let hours = i64::from(t.config.capability_hours.unwrap_or(24));
    if op == "discover_capabilities" || now_ms() - c.read_at.load(SeqCst) > hours * 3_600_000 {
        c.refresh().await?;
        detect(ctx).await?;
    } else if ctx.h.facts.load().is_none() {
        detect(ctx).await?;
    }
    if let Some(r) = system::run(ctx, &c, op, a).await {
        return r;
    }
    if let Some(r) = storage::run(ctx, &c, op, a).await {
        return r;
    }
    if let Some(r) = files::run(ctx, &c, op, a).await {
        return r;
    }
    if let Some(r) = docker::run(ctx, &c, op, a).await {
        return r;
    }
    media::run(ctx, &c, op, a).await.unwrap_or_else(|| Err(Fail::invalid(format!("unknown operation {op}"))))
}

/// A list inside an answer, whatever it is called there.
fn list<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v[k].as_array().map_or(&[], Vec::as_slice)
}
/// DSM sends many numbers as text.
fn num(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)).or_else(|| v.as_str()?.trim().parse().ok())
}
/// Only these fields of an object, and only those that are there.
fn pick(v: &Value, keys: &[&str]) -> Value {
    Value::Object(keys.iter().filter_map(|k| v.get(*k).filter(|x| !x.is_null()).map(|x| (k.to_string(), x.clone()))).collect())
}
/// Takes out what must never leave the NAS, wherever it is.
fn without_secrets(v: &mut Value) {
    match v {
        Value::Object(o) => {
            o.retain(|k, _| {
                let k = k.to_lowercase();
                ![
                    "password",
                    "passwd",
                    "secret",
                    "token",
                    "private_key",
                    "privatekey",
                    "api_key",
                    "apikey",
                    "credential",
                    "passphrase",
                    "access_key",
                    "synotoken",
                    "encryption_key",
                ]
                .iter()
                .any(|s| k.contains(s))
            });
            o.values_mut().for_each(without_secrets);
        }
        Value::Array(l) => l.iter_mut().for_each(without_secrets),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Apis {
        let v: Value = serde_json::from_str(include_str!("../../../tests/fixtures/synology-apis.json")).unwrap();
        parse_apis(&v["data"])
    }

    #[test]
    fn the_list_of_a_real_nas_is_read() {
        let a = fixture();
        assert_eq!(a.len(), 1180);
        assert_eq!(a["SYNO.FileStation.List"], Api { path: "entry.cgi".into(), min: 1, max: 2, json: true });
        assert!(!a["SYNO.API.Auth"].json && a["SYNO.API.Auth"].max == 7);
        assert_eq!(a["SYNO.DownloadStation.Task"].path, "DownloadStation/task.cgi");
        let f = features(&a);
        for k in ["files", "docker", "projects", "backup", "surveillance", "drive", "photos", "downloads", "reverse_proxy"] {
            assert_eq!(f[k], true, "{k}");
        }
        assert_eq!(f["virtual_machines"], false);
    }

    /// Every request in this folder names an API that the real list has. A typing mistake would be found here.
    #[test]
    fn only_known_apis_are_used() {
        let a = fixture();
        // Apps that the device of the list does not have.
        let other = ["SYNO.Virtualization.API.Guest"];
        let re = regex::Regex::new(r#""(SYNO\.[A-Za-z0-9.]+[A-Za-z0-9])""#).unwrap();
        let mut n = 0;
        for src in [
            include_str!("mod.rs"),
            include_str!("system.rs"),
            include_str!("storage.rs"),
            include_str!("files.rs"),
            include_str!("docker.rs"),
            include_str!("media.rs"),
        ] {
            for c in re.captures_iter(src.split("#[cfg(test)]").next().unwrap()) {
                let api = &c[1];
                let family = ["SYNO.FileStation", "SYNO.DownloadStation", "SYNO.SurveillanceStation"].contains(&api);
                assert!(a.contains_key(api) || other.contains(&api) || family, "{api} is not in the list");
                n += 1;
            }
        }
        assert!(n > 80, "{n}");
    }

    #[test]
    fn versions_and_values() {
        let a = |min, max| Api { path: String::new(), min, max, json: true };
        assert_eq!((version(&a(1, 11), 2), version(&a(1, 1), 7), version(&a(3, 5), 2)), (Some(2), Some(1), None));
        assert_eq!((encode(true, &json!("a\"b")).as_str(), encode(false, &json!("a\"b")).as_str()), ("\"a\\\"b\"", "a\"b"));
        assert_eq!((encode(false, &json!(["/a"])).as_str(), encode(true, &json!(true)).as_str()), ("[\"/a\"]", "true"));
    }

    #[test]
    fn paths_from_the_device_stay_paths() {
        let v = json!({"SYNO.A": {"path": "../x.cgi"}, "SYNO.B": {"path": "//evil/x"}, "SYNO.C": {"path": "a.cgi?x=1"}, "SYNO.D": {"path": "AudioStation/a.cgi", "maxVersion": 3}, "other": {"path": "x.cgi"}});
        let a = parse_apis(&v);
        assert_eq!(a.keys().collect::<Vec<_>>(), ["SYNO.D"]);
    }

    #[test]
    fn errors_have_codes() {
        let f = |api: &str, e: Value| fault(api, "m", &e).code;
        assert_eq!(f("SYNO.API.Auth", json!({"code": 400})), "auth_failed");
        assert_eq!(f("SYNO.API.Auth", json!({"code": 403})), "otp_required");
        assert_eq!(f("SYNO.FileStation.List", json!({"code": 408})), "not_found");
        assert_eq!(f("SYNO.FileStation.Delete", json!({"code": 900, "errors": [{"code": 407, "path": "/a"}]})), "permission_denied");
        assert_eq!(f("SYNO.Docker.Container", json!({"code": 119})), "session");
        assert_eq!(f("SYNO.Docker.Container", json!({"code": 1202})), "synology");
    }

    #[test]
    fn secrets_are_taken_out() {
        let mut v = json!({"name": "x", "list": [{"user_password": "a", "Token": "b", "ok": 1}], "synotoken": "c"});
        without_secrets(&mut v);
        assert_eq!(v, json!({"name": "x", "list": [{"ok": 1}]}));
    }
}
