//! VMware ESXi over its SOAP API: one host, without vCenter and without SSH.
pub mod tools;
pub mod xml;

mod answers;
mod backup;
pub mod console;
mod deploy;
mod disks;
mod host;
pub mod images;
mod iso;
mod machines;
mod nfc;

use super::{
    Ctx, Fail,
    remote::{self, Http},
    target::{Secret, Target},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, atomic::AtomicU64},
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use xml::{Node, W};

#[cfg(feature = "test-tools")]
pub use answers::media;
pub(crate) use deploy::credential;
pub use deploy::{Profile, profiles, recover, shared, start as provision, valid_profile};
pub use disks::{read_file, write_file};
pub use host::{detect, limits, status};

/// A reference to a managed object.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Mor {
    pub ty: String,
    pub id: String,
}
impl Mor {
    pub fn new(ty: &str, id: &str) -> Self {
        Self { ty: ty.into(), id: id.into() }
    }
    pub fn of(n: &Node) -> Option<Self> {
        (!n.text.is_empty() && !n.ty.is_empty()).then(|| Self::new(&n.ty, &n.text))
    }
}

/// One object with the properties that were asked for.
#[derive(Debug, Clone)]
pub struct Obj {
    pub mor: Mor,
    props: HashMap<String, Node>,
}
impl Obj {
    /// A property by its full path, such as `runtime.powerState`, also below one that was asked for.
    pub fn at(&self, path: &str) -> &Node {
        static NONE: std::sync::LazyLock<Node> = std::sync::LazyLock::new(Node::default);
        let mut cut = path.len();
        loop {
            if let Some(n) = self.props.get(&path[..cut]) {
                return if cut == path.len() { n } else { n.at(&path[cut + 1..]) };
            }
            match path[..cut].rfind('.') {
                Some(i) => cut = i,
                None => return &NONE,
            }
        }
    }
    pub fn str(&self, path: &str) -> &str {
        &self.at(path).text
    }
    pub fn opt(&self, path: &str) -> Option<&str> {
        Some(self.str(path)).filter(|s| !s.is_empty())
    }
    pub fn int(&self, path: &str) -> Option<i64> {
        self.str(path).parse().ok()
    }
    pub fn flag(&self, path: &str) -> Option<bool> {
        match self.str(path) {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        }
    }
}

/// The objects every host has once.
#[derive(Debug, Clone, Default)]
pub struct Place {
    pub host: Mor,
    pub compute: Mor,
    pub pool: Mor,
    pub datacenter: Mor,
    pub datacenter_name: String,
    pub vm_folder: Mor,
}

pub struct Client {
    pub http: Http,
    user: String,
    secret: Secret,
    timeout: Duration,
    /// The newest version that the host and this client both know, such as 6.7.
    pub version: String,
    /// What the host calls its own managers, such as `propertyCollector`.
    content: Node,
    cookie: Mutex<String>,
    /// Counts sign-ins, so that requests that fail together sign in again once.
    signed: tokio::sync::Mutex<u64>,
    generation: AtomicU64,
    pub place: Place,
    /// Names of the performance counters, read once.
    counters: tokio::sync::OnceCell<HashMap<String, i64>>,
}

/// Versions whose requests this client writes, newest first. A newer host also speaks the older ones.
const KNOWN: &[&str] = &["8.0.0.1", "7.0.3.2", "7.0.3.0", "7.0.0.2", "7.0", "6.7.3", "6.7.2", "6.7.1", "6.7", "6.5", "6.0", "5.5"];

fn pick_version(doc: &Node) -> String {
    let mut all: Vec<&str> = vec![];
    for n in doc.all("namespace").filter(|n| n.str("name") == "urn:vim25") {
        all.push(n.str("version"));
        all.extend(n.at("priorVersions").all("version").map(|v| v.text.as_str()));
    }
    KNOWN.iter().find(|k| all.contains(k)).map_or("6.7", |v| v).to_string()
}

/// What a fault means for people and programs.
fn fault(body: &Node) -> Fail {
    let f = body.at("Fault");
    let said = f.str("faultstring").trim().to_string();
    let detail = f.at("detail").kids.first().cloned().unwrap_or_default();
    let kind = if detail.ty.is_empty() { detail.name.trim_end_matches("Fault").to_string() } else { detail.ty.clone() };
    fault_of(&kind, &detail, &said)
}
fn fault_of(kind: &str, detail: &Node, said: &str) -> Fail {
    let said = if said.is_empty() { kind.to_string() } else { said.chars().take(400).collect() };
    let (code, text): (&'static str, String) = match kind {
        "NotAuthenticated" => ("session", "The session has ended.".into()),
        "InvalidLogin" => ("auth_failed", "The host refused the user name or password. Several wrong tries lock an ESXi account for 15 minutes.".into()),
        "InvalidLocale" | "RequestCanceled" => ("vmware", said),
        "NoPermission" => {
            let p = detail.str("privilegeId");
            (
                "permission_denied",
                format!("The account may not do this on the host{}.", if p.is_empty() { String::new() } else { format!(" (missing privilege {p})") }),
            )
        }
        "RestrictedVersion" | "LicenseRestricted" => {
            ("license", "The host's licence does not allow changes through the API. The free licence of ESXi is read-only there.".into())
        }
        "NotSupported" | "HostNotSupported" | "NotImplemented" => ("unsupported", format!("The host does not support this: {said}")),
        "InvalidPowerState" => ("wrong_state", format!("The machine is {}, which does not fit this request.", power(detail.str("existingState")))),
        "ToolsUnavailable" => {
            ("no_tools", "VMware Tools do not run in the machine, so its system cannot be asked. Force it instead, or install VMware Tools.".into())
        }
        "DuplicateName" | "FileAlreadyExists" | "AlreadyExists" => {
            ("exists", format!("It exists already: {}", detail.opt("name").or(detail.opt("file")).unwrap_or(&said)))
        }
        "ManagedObjectNotFound" | "NotFound" | "FileNotFound" => ("not_found", format!("It is not there (any more): {}", detail.opt("file").unwrap_or(&said))),
        "TaskInProgress" | "ResourceInUse" | "FileLocked" => ("busy", format!("Something else is using it right now: {said}")),
        "NoDiskSpace" | "InsufficientStorageSpace" => ("no_space", format!("There is not enough space: {said}")),
        "InvalidArgument" => {
            ("invalid_request", format!("The host refused a value{}: {said}", detail.opt("invalidProperty").map(|p| format!(" ({p})")).unwrap_or_default()))
        }
        _ => ("vmware", said),
    };
    Fail::new(code, text)
}
/// The state of a machine in plain words.
pub fn power(s: &str) -> &'static str {
    match s {
        "poweredOn" => "on",
        "suspended" => "suspended",
        "poweredOff" => "off",
        _ => "unknown",
    }
}

impl Client {
    pub async fn open(t: &Target, secret: Secret, connect: Duration, timeout: Duration) -> Result<Self, Fail> {
        let http = Http::new(t, connect)?;
        // Says which versions the host speaks. Needs no sign-in.
        let r = http
            .client
            .get(format!("{}/sdk/vimServiceVersions.xml", http.base))
            .timeout(connect.max(Duration::from_secs(10)))
            .send()
            .await
            .map_err(|e| http.fail(e))?;
        let not_esxi = || Fail::new("not_esxi", format!("What answers on port {} of {} is not an ESXi host.", t.port, t.host));
        if !r.status().is_success() {
            return Err(not_esxi());
        }
        let doc = xml::parse(&remote::body(&http, r, 1 << 20).await?).map_err(|_| not_esxi())?;
        let mut c = Self {
            version: pick_version(&doc),
            http,
            user: t.username.clone(),
            secret,
            timeout,
            content: Node::default(),
            cookie: Default::default(),
            signed: Default::default(),
            generation: Default::default(),
            place: Place::default(),
            counters: Default::default(),
        };
        let si = Mor::new("ServiceInstance", "ServiceInstance");
        c.content = c.once("RetrieveServiceContent", &si, "", timeout).await?.at("returnval").clone();
        if c.content.str("about.apiType") == "VirtualCenter" {
            return Err(Fail::new("not_esxi", "This is a vCenter Server. Add the ESXi hosts themselves, one by one."));
        }
        c.login().await?;
        c.place = c.find_place().await?;
        Ok(c)
    }

    pub fn about(&self, k: &str) -> &str {
        self.content.at("about").str(k)
    }
    /// A manager of the host, such as `fileManager`.
    pub fn manager(&self, k: &str) -> Result<Mor, Fail> {
        Mor::of(self.content.at(k)).ok_or_else(|| Fail::new("unsupported", format!("This host has no {k}.")))
    }

    async fn login(&self) -> Result<(), Fail> {
        let sm = self.manager("sessionManager")?;
        let body = W::new(|w| {
            w.t("userName", &self.user).t("password", self.secret.password.as_deref().unwrap_or(""));
        });
        self.once("Login", &sm, &body, self.timeout).await?;
        Ok(())
    }
    pub async fn logout(&self) {
        if let Ok(sm) = self.manager("sessionManager") {
            let _ = self.once("Logout", &sm, "", Duration::from_secs(5)).await;
        }
    }
    /// The value of the session cookie, for file transfers.
    pub fn cookie(&self) -> String {
        self.cookie.lock().unwrap().clone()
    }

    /// Sends one request as it is.
    async fn once(&self, method: &str, this: &Mor, body: &str, timeout: Duration) -> Result<Node, Fail> {
        let mut w = W(String::with_capacity(body.len() + 400));
        w.0.push_str(r#"<?xml version="1.0" encoding="UTF-8"?><soapenv:Envelope xmlns:soapenv="http://schemas.xmlsoap.org/soap/envelope/" xmlns:xsd="http://www.w3.org/2001/XMLSchema" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><soapenv:Body>"#);
        w.0.push_str(&format!("<{method} xmlns=\"urn:vim25\">"));
        w.mor("_this", this);
        w.0.push_str(body);
        w.0.push_str(&format!("</{method}></soapenv:Body></soapenv:Envelope>"));
        let mut r = self
            .http
            .client
            .post(format!("{}/sdk", self.http.base))
            .header("Content-Type", "text/xml; charset=utf-8")
            .header("SOAPAction", format!("\"urn:vim25/{}\"", self.version))
            .timeout(timeout)
            .body(w.0);
        let cookie = self.cookie();
        if !cookie.is_empty() {
            r = r.header("Cookie", cookie);
        }
        let r = r.send().await.map_err(|e| self.http.fail(e))?;
        if let Some(c) = r.headers().get_all("set-cookie").iter().filter_map(|c| c.to_str().ok()).find(|c| c.starts_with("vmware_soap_session")) {
            *self.cookie.lock().unwrap() = c.split(';').next().unwrap_or("").to_string();
        }
        let status = r.status();
        let data = remote::body(&self.http, r, 64 << 20).await?;
        let doc = match xml::parse(&data) {
            Ok(d) => d,
            Err(_) if !status.is_success() => return Err(Fail::new("vmware", format!("The host answered with the error {status}."))),
            Err(e) => return Err(e),
        };
        let body = doc.at("Body");
        if !body.at("Fault").is_none() {
            return Err(fault(body));
        }
        body.kids.first().cloned().ok_or_else(|| Fail::new("vmware", "The host sent an empty answer."))
    }

    /// Sends a request. When the session has ended, the host did nothing with it, so it is safe to sign in and ask again.
    pub async fn call(&self, method: &str, this: &Mor, body: &str) -> Result<Node, Fail> {
        self.call_for(method, this, body, self.timeout).await
    }
    pub async fn call_for(&self, method: &str, this: &Mor, body: &str, timeout: Duration) -> Result<Node, Fail> {
        use std::sync::atomic::Ordering::SeqCst;
        let before = self.generation.load(SeqCst);
        match self.once(method, this, body, timeout).await {
            Err(f) if f.code == "session" => {
                let mut signed = self.signed.lock().await;
                if self.generation.load(SeqCst) == before {
                    self.login().await?;
                    *signed += 1;
                    self.generation.store(*signed, SeqCst);
                }
                drop(signed);
                self.once(method, this, body, timeout).await
            }
            r => r,
        }
    }

    /// Reads properties of objects that are known.
    pub async fn props(&self, objs: &[Mor], paths: &[&str]) -> Result<Vec<Obj>, Fail> {
        if objs.is_empty() {
            return Ok(vec![]);
        }
        let mut types: Vec<&str> = objs.iter().map(|o| o.ty.as_str()).collect();
        types.sort_unstable();
        types.dedup();
        let body = W::new(|w| {
            w.el("specSet", |w| {
                for t in &types {
                    w.el("propSet", |w| {
                        w.t("type", t);
                        paths.iter().for_each(|p| {
                            w.t("pathSet", p);
                        });
                    });
                }
                for o in objs {
                    w.el("objectSet", |w| {
                        w.mor("obj", o).t("skip", false);
                    });
                }
            });
        });
        self.retrieve(body).await
    }
    pub async fn get(&self, obj: &Mor, paths: &[&str]) -> Result<Obj, Fail> {
        self.props(std::slice::from_ref(obj), paths).await?.pop().ok_or_else(|| Fail::new("not_found", "It is not there any more."))
    }
    /// Reads properties of every object of a type, in one request after the view was made.
    pub async fn every(&self, ty: &str, paths: &[&str]) -> Result<Vec<Obj>, Fail> {
        let vm = self.manager("viewManager")?;
        let root = self.manager("rootFolder")?;
        let body = W::new(|w| {
            w.mor("container", &root).t("type", ty).t("recursive", true);
        });
        let r = self.call("CreateContainerView", &vm, &body).await?;
        let view = Mor::of(r.at("returnval")).ok_or_else(|| Fail::new("vmware", "The host made no view."))?;
        let body = W::new(|w| {
            w.el("specSet", |w| {
                w.el("propSet", |w| {
                    w.t("type", ty);
                    paths.iter().for_each(|p| {
                        w.t("pathSet", p);
                    });
                });
                w.el("objectSet", |w| {
                    w.mor("obj", &view).t("skip", true);
                    w.typed("selectSet", "TraversalSpec", |w| {
                        w.t("name", "all").t("type", "ContainerView").t("path", "view").t("skip", false);
                    });
                });
            });
        });
        let out = self.retrieve(body).await;
        let _ = self.call("DestroyView", &view, "").await;
        out
    }
    async fn retrieve(&self, mut body: String) -> Result<Vec<Obj>, Fail> {
        let pc = self.manager("propertyCollector")?;
        body.push_str("<options></options>");
        let mut out = vec![];
        let mut r = self.call("RetrievePropertiesEx", &pc, &body).await?;
        loop {
            let v = r.at("returnval");
            for o in v.all("objects") {
                let Some(mor) = Mor::of(o.at("obj")) else { continue };
                let props = o.all("propSet").map(|p| (p.str("name").to_string(), p.at("val").clone())).collect();
                out.push(Obj { mor, props });
            }
            let Some(token) = v.opt("token") else { return Ok(out) };
            let next = W::new(|w| {
                w.t("token", token);
            });
            r = self.call("ContinueRetrievePropertiesEx", &pc, &next).await?;
        }
    }

    async fn find_place(&self) -> Result<Place, Fail> {
        let first = |v: Vec<Obj>, what: &str| {
            v.into_iter().next().ok_or_else(|| {
                Fail::new("permission_denied", format!("The account cannot see the host's {what}. Give it at least the role Read-only on the host."))
            })
        };
        let host = first(self.every("HostSystem", &["name"]).await?, "system")?;
        let compute = first(self.every("ComputeResource", &["resourcePool"]).await?, "resources")?;
        let dc = first(self.every("Datacenter", &["name", "vmFolder"]).await?, "folders")?;
        Ok(Place {
            host: host.mor.clone(),
            pool: Mor::of(compute.at("resourcePool")).unwrap_or_default(),
            compute: compute.mor.clone(),
            datacenter_name: dc.str("name").to_string(),
            vm_folder: Mor::of(dc.at("vmFolder")).unwrap_or_default(),
            datacenter: dc.mor,
        })
    }

    /// Starts something that the host works on by itself, and waits for its end. `seen` hears the percentage.
    pub async fn task(&self, method: &str, this: &Mor, body: &str, ct: &CancellationToken, limit: Duration, seen: impl FnMut(i64)) -> Result<Node, Fail> {
        let r = self.call(method, this, body).await?;
        let task = Mor::of(r.at("returnval")).ok_or_else(|| Fail::new("vmware", "The host started no task."))?;
        self.wait(&task, ct, limit, seen).await
    }
    pub async fn wait(&self, task: &Mor, ct: &CancellationToken, limit: Duration, mut seen: impl FnMut(i64)) -> Result<Node, Fail> {
        let until = tokio::time::Instant::now() + limit;
        let mut pause = 150;
        loop {
            let o = self.get(task, &["info"]).await?;
            let i = o.at("info");
            match i.str("state") {
                "success" => return Ok(i.at("result").clone()),
                "error" => {
                    let e = i.at("error");
                    return Err(fault_of(&e.at("fault").ty, e.at("fault"), e.str("localizedMessage")));
                }
                _ => seen(i.int("progress").unwrap_or(0)),
            }
            if tokio::time::Instant::now() > until {
                return Err(Fail::new("still_running", format!("The host is still working on it. Ask for the state of the task {} later.", task.id))
                    .with(json!({"task_id": task.id})));
            }
            tokio::select! {
                () = tokio::time::sleep(Duration::from_millis(pause)) => pause = (pause * 3 / 2).min(3000),
                () = ct.cancelled() => {
                    if i.flag("cancelable") == Some(true) {
                        let _ = self.call("CancelTask", task, "").await;
                    }
                    return Err(Fail::new("cancelled", "The request was cancelled."));
                }
            }
        }
    }

    /// A machine by its id or its exact name.
    pub async fn vm(&self, asked: &str, paths: &[&str]) -> Result<Obj, Fail> {
        let mut want = vec!["name"];
        want.extend(paths.iter().filter(|p| **p != "name"));
        let names = self.every("VirtualMachine", &["name"]).await?;
        let mut fit: Vec<&Obj> = names.iter().filter(|o| o.mor.id == asked).collect();
        if fit.is_empty() {
            fit = names.iter().filter(|o| o.str("name") == asked).collect();
        }
        if fit.is_empty() {
            fit = names.iter().filter(|o| o.str("name").eq_ignore_ascii_case(asked)).collect();
        }
        match fit[..] {
            [] => Err(Fail::new("not_found", format!("There is no virtual machine \"{asked}\" on this host. Ask for the list first."))),
            [one] => self.get(&one.mor, &want).await,
            _ => Err(Fail::new(
                "ambiguous",
                format!(
                    "Several machines are called \"{asked}\". Use one of these ids: {}",
                    fit.iter().map(|o| o.mor.id.as_str()).collect::<Vec<_>>().join(", ")
                ),
            )),
        }
    }
}

/// A file on a datastore, such as `[datastore1] iso/ubuntu.iso`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DsPath {
    pub store: String,
    /// Without a slash at the start or the end. Empty for the datastore itself.
    pub path: String,
}
impl DsPath {
    pub fn parse(s: &str) -> Result<Self, Fail> {
        let bad = || Fail::invalid("Write the path as [datastore] folder/file, without .. and backslashes");
        let (store, path) = s.trim().strip_prefix('[').and_then(|s| s.split_once(']')).ok_or_else(bad)?;
        let path = path.trim().trim_matches('/');
        let fine = |p: &str| !p.is_empty() && p != "." && p != ".." && !p.chars().any(|c| c.is_control() || matches!(c, '\\' | '[' | ']'));
        if store.trim().is_empty()
            || store.contains(['[', '/', '\\'])
            || store.chars().any(char::is_control)
            || (!path.is_empty() && !path.split('/').all(fine))
        {
            return Err(bad());
        }
        Ok(Self { store: store.trim().into(), path: path.into() })
    }
    pub fn join(&self, name: &str) -> Self {
        Self { store: self.store.clone(), path: if self.path.is_empty() { name.into() } else { format!("{}/{name}", self.path) } }
    }
    pub fn name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or("")
    }
    pub fn parent(&self) -> Self {
        Self { store: self.store.clone(), path: self.path.rsplit_once('/').map_or("", |p| p.0).into() }
    }
    fn holds(&self, o: &Self) -> bool {
        self.store == o.store && (self.path.is_empty() || o.path == self.path || o.path.strip_prefix(&self.path).is_some_and(|r| r.starts_with('/')))
    }
}
impl std::fmt::Display for DsPath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] {}", self.store, self.path)
    }
}
/// A path the caller may use. Datastores know no links, so the text decides.
pub(crate) fn allowed(ctx: &Ctx<'_>, s: &str) -> Result<DsPath, Fail> {
    let p = DsPath::parse(s)?;
    let t = ctx.h.target.load();
    let list: Vec<DsPath> = t.config.allowed_paths.iter().filter_map(|a| DsPath::parse(a).ok()).collect();
    if ctx.admin() || ctx.reach.free(&t.config.allowed_paths) || list.iter().any(|a| a.holds(&p)) {
        return Ok(p);
    }
    Err(Fail::new("outside", format!("{p} is outside the allowed folders of {}. An administrator can add it to the device's settings.", t.name)))
}

pub(crate) async fn client(ctx: &Ctx<'_>) -> Result<Arc<Client>, Fail> {
    match ctx.n.session(ctx.h).await? {
        remote::Session::Esxi(c) => Ok(c),
        remote::Session::Synology(_) => Err(Fail::internal("a session of another kind")),
    }
}

pub async fn run(ctx: &Ctx<'_>, op: &str, a: &serde_json::Map<String, Value>) -> Result<Value, Fail> {
    let c = client(ctx).await?;
    if ctx.h.facts.load().is_none() {
        detect(ctx).await?;
    }
    if let Some(r) = host::run(ctx, &c, op, a).await {
        return r;
    }
    if let Some(r) = machines::run(ctx, &c, op, a).await {
        return r;
    }
    if let Some(r) = disks::run(ctx, &c, op, a).await {
        return r;
    }
    deploy::run(ctx, &c, op, a).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        let doc = |v: &str, prior: &[&str]| {
            xml::parse(format!("<namespaces><namespace><name>urn:vim25</name><version>{v}</version><priorVersions>{}</priorVersions></namespace><namespace><name>urn:sms</name><version>9.0</version></namespace></namespaces>", prior.iter().map(|p| format!("<version>{p}</version>")).collect::<String>()).as_bytes()).unwrap()
        };
        assert_eq!(pick_version(&doc("6.7.3", &["6.7", "6.5"])), "6.7.3");
        assert_eq!(pick_version(&doc("9.0.0.0", &["8.0.3.0", "8.0.0.1", "7.0"])), "8.0.0.1");
        assert_eq!(pick_version(&doc("99", &[])), "6.7");
    }

    #[test]
    fn faults_become_codes() {
        let f = |kind: &str, more: &str| {
            fault(xml::parse(format!("<Body><Fault><faultcode>x</faultcode><faultstring>said</faultstring><detail><{kind}Fault xmlns:xsi=\"i\" xsi:type=\"{kind}\">{more}</{kind}Fault></detail></Fault></Body>").as_bytes()).as_ref().unwrap())
        };
        assert_eq!(f("InvalidLogin", "").code, "auth_failed");
        assert_eq!(f("RestrictedVersion", "").code, "license");
        assert!(f("NoPermission", "<privilegeId>VirtualMachine.Interact.PowerOn</privilegeId>").message.contains("PowerOn"));
        assert!(f("InvalidPowerState", "<existingState>poweredOn</existingState>").message.contains("is on"));
        assert_eq!((f("Strange", "").code, f("Strange", "").message.as_str()), ("vmware", "said"));
    }

    #[test]
    fn datastore_paths() {
        let p = DsPath::parse("[datastore1] iso/a b.iso").unwrap();
        assert_eq!((p.store.as_str(), p.path.as_str(), p.name(), p.to_string().as_str()), ("datastore1", "iso/a b.iso", "a b.iso", "[datastore1] iso/a b.iso"));
        assert_eq!(p.parent().to_string(), "[datastore1] iso");
        for bad in ["iso/a", "[] a", "[d] ../x", "[d] a/../b", "[d] a\\b", "[d] a//b", "[d/x] a", "[d] a\nb", "[d] [e] x"] {
            assert!(DsPath::parse(bad).is_err(), "{bad}");
        }
        let iso = DsPath::parse("[datastore1] iso").unwrap();
        assert!(iso.holds(&p) && iso.holds(&iso));
        assert!(!iso.holds(&DsPath::parse("[datastore1] iso2/x").unwrap()) && !iso.holds(&DsPath::parse("[other] iso/x").unwrap()));
        assert!(DsPath::parse("[datastore1]").unwrap().holds(&p));
    }
}
