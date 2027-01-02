//! The SSH Manager and the Windows Manager: services that are part of the hub itself.
//!
//! Both share connections, credentials, permissions, approvals and history. They appear to the gateway as two built-in
//! servers, so endpoints, tool switches and user limits apply to them as to any other.
pub mod approvals;
pub mod conn;
pub mod desktop;
pub mod esxi;
pub mod files;
pub mod infra;
pub mod jobs;
mod local;
pub mod ops;
pub mod policy;
pub mod posix;
pub mod powershell;
pub mod remote;
pub mod script;
pub mod synology;
pub mod target;
pub mod tasks;
pub mod terminal;
pub mod transfer;
pub mod windows;

use crate::{
    crypto::MasterKey,
    error::{ApiError, anyhow_lite::Result},
    gateway::Event,
    logs::redact,
    settings::{Settings, now_ms},
};
use arc_swap::ArcSwap;
use conn::{Host, State};
use futures::{StreamExt, future::BoxFuture};
use ops::{Category, On, Op};
pub use policy::{Caller, ClientRule, From, Reach, Rule, Rules};
use rmcp::model::{JsonObject, Tool};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sqlx::SqlitePool;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};
use target::Target;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Manager {
    Ssh,
    Windows,
    Esxi,
    Synology,
    /// Work across the devices of the others. Has none of its own.
    Infrastructure,
}
impl Manager {
    pub const ALL: [Self; 5] = [Self::Ssh, Self::Windows, Self::Esxi, Self::Synology, Self::Infrastructure];
    /// Whether an administrator can let AI apps do everything on one of these machines.
    pub fn can_be_given_away(self) -> bool {
        matches!(self, Self::Ssh | Self::Windows)
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ssh => "ssh",
            Self::Windows => "windows",
            Self::Esxi => "esxi",
            Self::Synology => "synology",
            Self::Infrastructure => "infrastructure",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.as_str() == s)
    }
    /// The row in `servers` that stands for this manager.
    pub fn server_id(self) -> &'static str {
        match self {
            Self::Ssh => "native-ssh",
            Self::Windows => "native-windows",
            Self::Esxi => "native-esxi",
            Self::Synology => "native-synology",
            Self::Infrastructure => "native-infrastructure",
        }
    }
    /// Reached over https with an API, not with a shell.
    pub fn api(self) -> bool {
        matches!(self, Self::Esxi | Self::Synology)
    }
    pub fn of_server(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.server_id() == id)
    }
    /// Whether a row in `servers` is part of the hub itself.
    pub fn built_in(id: &str) -> bool {
        Self::of_server(id).is_some() || id == crate::computer::SERVER_ID
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Profile {
    Monitoring,
    Operator,
    Administrator,
    Custom,
}

/// Which tools a client sees.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// A few grouped tools with an action.
    #[default]
    Compact,
    /// One tool per operation.
    Full,
    Both,
    /// The tools an administrator picked, grouped or single.
    Custom,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Elevation {
    #[default]
    None,
    /// `sudo` that needs no password.
    Sudo,
    /// `sudo` with the password of the account.
    SudoPassword,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Shell {
    /// PowerShell 7 where it is installed, otherwise Windows PowerShell 5.1.
    #[default]
    Auto,
    Powershell,
    Pwsh,
}

/// Why an operation did not happen. The code is for programs, the message for people and models.
#[derive(Debug, Clone)]
pub struct Fail {
    pub code: &'static str,
    pub message: String,
    pub data: Option<Value>,
}
impl Fail {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into(), data: None }
    }
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new("invalid_request", message)
    }
    pub fn internal(cause: impl std::fmt::Display) -> Self {
        tracing::error!(target: "native", "internal error: {cause}");
        Self::new("internal", "Internal error. See the hub's live logs.")
    }
    pub fn with(mut self, data: Value) -> Self {
        self.data = Some(data);
        self
    }
    pub fn json(&self) -> Value {
        let mut v = json!({"error": {"code": self.code, "message": self.message}});
        if let (Some(Value::Object(d)), Some(e)) = (&self.data, v["error"].as_object_mut()) {
            e.extend(d.clone());
        }
        v
    }
}
impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::convert::From<Fail> for ApiError {
    fn from(f: Fail) -> Self {
        use axum::http::StatusCode as S;
        let status = match f.code {
            "invalid_request" | "bad_key" | "binary" | "too_large" | "not_empty" => S::BAD_REQUEST,
            "not_found" => S::NOT_FOUND,
            "not_allowed" | "access_off" | "permission_denied" | "outside" | "refused_critical" | "rejected" => S::FORBIDDEN,
            "exists" | "changed" | "confirm_required" | "approval_required" | "disabled" | "busy" => S::CONFLICT,
            "internal" => S::INTERNAL_SERVER_ERROR,
            _ => S::BAD_GATEWAY,
        };
        Self { data: f.data, ..Self::new(status, f.code, f.message) }
    }
}

/// What the managers know between requests. Read from the database, and again after every change.
#[derive(Default)]
struct Table {
    on: [bool; Manager::ALL.len()],
    hosts: BTreeMap<String, Arc<Host>>,
    groups: HashMap<String, (String, Rule)>,
    clients: HashMap<String, ClientRule>,
}

pub struct Native {
    pub db: SqlitePool,
    pub key: MasterKey,
    pub settings: Arc<ArcSwap<Settings>>,
    events: broadcast::Sender<Event>,
    table: ArcSwap<Table>,
    reloading: tokio::sync::Mutex<()>,
    pub jobs: jobs::Jobs,
    /// Long work on ESXi hosts and NAS devices, and between devices.
    pub tasks: tasks::Tasks,
    terminals: terminal::Terminals,
    desktops: desktop::Desktops,
    consoles: esxi::console::Consoles,
    /// Where the script for the hub's own computer goes.
    scripts: std::path::PathBuf,
    /// Installation images.
    pub images: std::path::PathBuf,
    decided: tokio::sync::watch::Sender<u64>,
    pub gate: crate::devices::Gate,
    pub stop: CancellationToken,
}

/// Everything one operation on one server needs.
pub struct Ctx<'a> {
    pub n: &'a Arc<Native>,
    pub h: &'a Arc<Host>,
    pub caller: &'a Caller,
    pub reach: Reach,
    pub ct: &'a CancellationToken,
    pub timeout: Duration,
}
impl Ctx<'_> {
    fn admin(&self) -> bool {
        self.caller.from == From::Admin
    }
    /// Who a PowerShell session belongs to. Sessions are never shared between users, clients or permission levels.
    fn who(&self) -> String {
        format!("{}|{}|{:?}", self.caller.user_id, self.caller.client_id, self.reach)
    }
    /// A list that was made limits everyone but administrators in the dashboard. Without a list, only the Administrator
    /// profile is unlimited.
    fn listed(&self, list: &[String], item: &str, what: &str) -> Result<(), Fail> {
        if self.admin() || self.reach.free(list) || list.iter().any(|l| l.eq_ignore_ascii_case(item)) {
            return Ok(());
        }
        let name = self.h.target.load().name.clone();
        Err(Fail::new("outside", format!("{item} is not on the list of allowed {what} of {name}. An administrator can add it to the server's settings.")))
    }
    fn files(&self) -> files::Files<'_> {
        files::Files { n: self.n, h: self.h, reach: self.reach, ct: self.ct, timeout: self.timeout }
    }
}

/// What only the code of one service knows. Boxed, because these futures are large.
fn by_service<'a>(ctx: &'a Ctx<'a>, m: Manager, op: &'a str, a: &'a JsonObject) -> BoxFuture<'a, Result<Value, Fail>> {
    match m {
        Manager::Ssh => Box::pin(posix::run(ctx, op, a)),
        Manager::Windows => Box::pin(windows::run(ctx, op, a)),
        Manager::Esxi => Box::pin(esxi::run(ctx, op, a)),
        Manager::Synology => Box::pin(synology::run(ctx, op, a)),
        Manager::Infrastructure => Box::pin(async { Err(Fail::invalid("this operation has no device of its own")) }),
    }
}

/// A device that takes part in work with its own permission, for as long as the work lasts.
#[derive(Clone)]
pub struct Seat {
    pub n: Arc<Native>,
    pub h: Arc<Host>,
    caller: Caller,
    reach: Reach,
    ct: CancellationToken,
}
impl Seat {
    pub fn of(ctx: &Ctx<'_>) -> Self {
        Self { n: ctx.n.clone(), h: ctx.h.clone(), caller: ctx.caller.clone(), reach: ctx.reach, ct: ctx.ct.clone() }
    }
    /// The same with the token of background work in place of the request's.
    pub fn with(self, ct: &CancellationToken) -> Self {
        Self { ct: ct.clone(), ..self }
    }
    pub fn ctx(&self) -> Ctx<'_> {
        Ctx { n: &self.n, h: &self.h, caller: &self.caller, reach: self.reach, ct: &self.ct, timeout: self.n.times(&self.h.target.load()).1 }
    }
}

fn text<'a>(a: &'a Map<String, Value>, k: &str) -> &'a str {
    a.get(k).and_then(Value::as_str).unwrap_or("")
}
fn texts<'a>(a: &'a Map<String, Value>, k: &str) -> Vec<&'a str> {
    a.get(k).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect()
}

/// Filters a list by text and returns one page of it.
fn page(key: &str, mut all: Vec<Value>, a: &Map<String, Value>, default: usize) -> Value {
    let find = text(a, "filter").to_lowercase();
    if !find.is_empty() {
        all.retain(|v| v.as_object().is_some_and(|o| o.values().any(|x| x.as_str().is_some_and(|s| s.to_lowercase().contains(&find)))));
    }
    let n = |k: &str, d: usize| a.get(k).and_then(Value::as_u64).map_or(d, |n| n as usize);
    let (offset, limit, total) = (n("offset", 0), n("limit", default), all.len());
    let entries: Vec<Value> = all.into_iter().skip(offset).take(limit).collect();
    let next = offset + entries.len();
    let mut v = json!({"total": total, "next_offset": (next < total).then_some(next)});
    v[key] = json!(entries);
    v
}
fn sort_processes(all: &mut [Value], by: &str) {
    let n = |v: &Value, k: &str| v[k].as_f64().unwrap_or(-1.0);
    match by {
        "pid" => all.sort_by(|a, b| n(a, "pid").total_cmp(&n(b, "pid"))),
        "memory" => all.sort_by(|a, b| n(b, "memory").total_cmp(&n(a, "memory"))),
        _ => all.sort_by(|a, b| n(b, "cpu").total_cmp(&n(a, "cpu")).then(n(b, "memory").total_cmp(&n(a, "memory")))),
    }
}

/// Parameters as the history shows them: no file contents, no secrets, not too long.
fn sanitized(a: &Map<String, Value>) -> String {
    let mut a = a.clone();
    for k in ["content", "content_base64"] {
        if let Some(v) = a.get_mut(k) {
            *v = json!(format!("({} characters)", v.as_str().map_or(0, str::len)));
        }
    }
    let s = redact(&Value::Object(a).to_string());
    if s.chars().count() > 2000 { s.chars().take(2000).collect::<String>() + "…" } else { s }
}

struct Preset {
    name: String,
    description: String,
    command: String,
    approval: bool,
}

/// The names of a preset's `{placeholders}`.
pub fn placeholders(command: &str) -> Vec<String> {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\{([a-z][a-z0-9_]{0,30})\}").expect("valid pattern"));
    let mut out: Vec<String> = vec![];
    for c in RE.captures_iter(command) {
        if !out.contains(&c[1].to_string()) {
            out.push(c[1].to_string());
        }
    }
    out
}

/// Fills a preset. Values become variables, so they can never become part of the command.
fn fill(m: Manager, p: &Preset, a: &Map<String, Value>) -> Result<(String, Vec<(String, String)>), Fail> {
    let names = placeholders(&p.command);
    if let Some(k) = a.keys().find(|k| !names.contains(k)) {
        return Err(Fail::invalid(format!("the preset {} has no placeholder {{{k}}}", p.name)));
    }
    let mut vars = vec![];
    let mut code = p.command.clone();
    for n in &names {
        let v = a.get(n).and_then(Value::as_str).ok_or_else(|| Fail::invalid(format!("the preset {} needs a value for {{{n}}}", p.name)))?;
        if v.starts_with('-') || v.chars().any(char::is_control) {
            return Err(Fail::invalid(format!("the value for {{{n}}} must not start with - or have line breaks")));
        }
        let var = format!("HUB_{n}");
        code = code.replace(&format!("{{{n}}}"), &if m == Manager::Ssh { format!("\"${var}\"") } else { format!("${{{var}}}") });
        vars.push((var, v.to_string()));
    }
    if m == Manager::Windows && !vars.is_empty() {
        code = format!("param({})\n{code}", vars.iter().map(|v| format!("[string]${{{}}}", v.0)).collect::<Vec<_>>().join(", "));
    }
    Ok((code, vars))
}

impl Native {
    pub fn new(db: SqlitePool, key: MasterKey, data_dir: &std::path::Path, settings: Arc<ArcSwap<Settings>>, events: broadcast::Sender<Event>) -> Arc<Self> {
        Arc::new(Self {
            db,
            key,
            settings,
            events,
            table: Default::default(),
            reloading: Default::default(),
            jobs: Default::default(),
            tasks: Default::default(),
            terminals: Default::default(),
            desktops: Default::default(),
            consoles: Default::default(),
            scripts: data_dir.join("windows-manager"),
            images: data_dir.join("images"),
            decided: tokio::sync::watch::channel(0).0,
            gate: Default::default(),
            stop: CancellationToken::new(),
        })
    }
    /// Tells open dashboards to look again.
    pub fn changed(&self) {
        let _ = self.events.send(Event::Native);
    }
    pub fn on(&self, m: Manager) -> bool {
        self.table.load().on[m as usize]
    }
    pub fn host(&self, id: &str) -> Option<Arc<Host>> {
        self.table.load().hosts.get(id).cloned()
    }
    pub fn hosts(&self, m: Manager) -> Vec<Arc<Host>> {
        self.table.load().hosts.values().filter(|h| h.target.load().manager == m).cloned().collect()
    }

    /// Reads everything again. Servers whose connection settings did not change keep their connections.
    pub async fn reload(self: &Arc<Self>) -> Result<()> {
        let _one = self.reloading.lock().await;
        let mut t = Table::default();
        let rows: Vec<(String, bool)> = sqlx::query_as("SELECT native,enabled FROM servers WHERE native IS NOT NULL").fetch_all(&self.db).await?;
        for (m, on) in rows {
            if let Some(m) = Manager::parse(&m) {
                t.on[m as usize] = on;
            }
        }
        for (id, name, rule) in sqlx::query_as::<_, (String, String, String)>("SELECT id,name,rule FROM native_groups").fetch_all(&self.db).await? {
            t.groups.insert(id, (name, serde_json::from_str(&rule)?));
        }
        type Client = (String, String, String, Option<String>);
        for (id, mode, rule, targets) in sqlx::query_as::<_, Client>("SELECT id,mode,rule,targets FROM native_clients").fetch_all(&self.db).await? {
            let mode = serde_json::from_value(Value::String(mode)).ok();
            t.clients.insert(id, ClientRule { mode, rule: serde_json::from_str(&rule)?, targets: targets.map(|x| serde_json::from_str(&x)).transpose()? });
        }
        let old = self.table.load_full();
        let default = self.settings.load().native.max_parallel;
        for (target, facts) in self.load_targets().await? {
            if !t.on[target.manager as usize] || !target.enabled {
                continue;
            }
            let limit = target.config.max_parallel.unwrap_or(default);
            let keep = old.hosts.get(&target.id).filter(|h| h.limit == limit && h.target.load().same_connection(&target));
            let h = match keep {
                Some(h) => {
                    h.target.store(Arc::new(target.clone()));
                    h.clone()
                }
                None => Host::new(target.clone(), facts, limit),
            };
            t.hosts.insert(target.id, h);
        }
        for m in Manager::ALL {
            let open = t.hosts.values().map(|h| h.target.load()).filter(|x| x.manager == m && x.mcp).map(|x| x.id.clone()).collect();
            self.gate.sync(m.as_str(), &open);
        }
        let gone: Vec<_> = old.hosts.iter().filter(|(id, h)| t.hosts.get(*id).is_none_or(|n| !Arc::ptr_eq(n, h))).map(|(_, h)| h.clone()).collect();
        self.table.store(Arc::new(t));
        self.check_terminals();
        for h in gone {
            h.closed.cancel();
            tokio::spawn(async move { h.disconnect().await });
        }
        self.changed();
        Ok(())
    }

    pub async fn shutdown(&self) {
        self.stop.cancel();
        let hosts: Vec<_> = self.table.load().hosts.values().cloned().collect();
        futures::future::join_all(hosts.iter().map(|h| h.disconnect())).await;
    }

    /// Removes old history. Runs with the hub's housekeeping.
    pub async fn prune(&self) -> Result<()> {
        self.jobs.prune();
        self.prune_terminals();
        let now = now_ms();
        let old = now - i64::from(self.settings.load().native.activity_days) * 86_400_000;
        sqlx::query("DELETE FROM native_activity WHERE ts<?").bind(old).execute(&self.db).await?;
        sqlx::query("UPDATE native_approvals SET state='expired' WHERE state IN ('pending','approved') AND expires_at<?").bind(now).execute(&self.db).await?;
        // What was asked for is only needed while it can still be decided or looked up.
        sqlx::query("UPDATE native_approvals SET params=NULL WHERE created_at<?").bind(now - 7 * 86_400_000).execute(&self.db).await?;
        sqlx::query("DELETE FROM native_approvals WHERE created_at<?").bind(old).execute(&self.db).await?;
        Ok(())
    }

    pub async fn keep_facts(&self, h: &Host, f: &Value) {
        let mut f = f.clone();
        // What the last look for updates found stays until the next one.
        for k in ["updates_pending", "updates_checked_at"] {
            if let Some(v) = h.facts.load().as_ref().as_ref().and_then(|old| old.get(k)).filter(|_| f.get(k).is_none()) {
                f[k] = v.clone();
            }
        }
        h.facts.store(Arc::new(Some(f.clone())));
        let r = sqlx::query("UPDATE native_targets SET facts=? WHERE id=?").bind(f.to_string()).bind(&h.target.load().id).execute(&self.db).await;
        if let Err(e) = r {
            tracing::error!(target: "native", "{e}");
        }
    }

    fn permit(&self, table: &Table, caller: &Caller, t: &Target, op: &Op, args: &JsonObject) -> Result<policy::Grant, Fail> {
        let s = self.settings.load();
        self.rules(table, &s, caller, Some(t), op.manager).permit(caller, t, op, args)
    }
    fn rules<'a>(&self, table: &'a Table, s: &'a Settings, caller: &Caller, t: Option<&Target>, m: Manager) -> Rules<'a> {
        Rules {
            off: s.native.categories_off(m),
            group: t.and_then(|t| t.group_id.as_ref()).and_then(|g| table.groups.get(g)).map(|g| &g.1),
            client: table.clients.get(&caller.client_id).filter(|_| caller.from == From::Mcp),
        }
    }

    /// The tools one client sees. `granted` holds the operations that the endpoint and the account allow.
    pub fn tools(&self, m: Manager, caller: &Caller, granted: &HashSet<&str>) -> Vec<Tool> {
        let table = self.table.load_full();
        let s = self.settings.load_full();
        let general = self.rules(&table, &s, caller, None, m);
        let none = JsonObject::new();
        let hosts: Vec<_> = table.hosts.values().map(|h| h.target.load_full()).filter(|t| t.manager == m && general.sees(caller, t)).collect();
        let shown = |o: &Op| {
            granted.contains(o.name)
                && general.client_allows(caller, o)
                && (matches!(o.name, "ssh_list_servers" | "windows_list_computers" | "esxi_list_hosts" | "synology_list_devices")
                    || m == Manager::Infrastructure
                    || hosts.iter().any(|t| self.permit(&table, caller, t, o, &none).is_ok()))
        };
        let mode = table.clients.get(&caller.client_id).and_then(|c| c.mode).unwrap_or(s.tools.mode(m.as_str()));
        ops::exposed(m, mode, s.tools.picked(m.as_str()), shown)
    }

    /// Finds the operation behind a tool name that a client may call. Names of the other mode are unknown to it.
    pub fn resolve(&self, m: Manager, caller: &Caller, tool: &str, args: JsonObject) -> Result<(&'static Op, JsonObject), Fail> {
        let s = self.settings.load();
        let mode = self.table.load().clients.get(&caller.client_id).and_then(|c| c.mode).unwrap_or(s.tools.mode(m.as_str()));
        let there = mode != Mode::Custom || s.tools.picked(m.as_str()).contains(tool);
        if mode != Mode::Full && there && ops::is_compact(tool) {
            return ops::expand(tool, args);
        }
        match ops::find(tool).filter(|o| mode != Mode::Compact && there && o.manager == m) {
            Some(o) => Ok((o, args)),
            None => Err(Fail::invalid(format!("unknown tool: {tool}"))),
        }
    }

    /// A call that is a part of another one.
    fn call_within<'a>(
        self: &'a Arc<Self>,
        caller: &'a Caller,
        op: &'static Op,
        args: JsonObject,
        ct: &'a CancellationToken,
    ) -> BoxFuture<'a, Result<Value, Fail>> {
        Box::pin(self.call(caller, op, args, ct))
    }

    /// Runs one operation: checks it, asks for approval where needed, and writes it into the history.
    pub async fn call(self: &Arc<Self>, caller: &Caller, op: &'static Op, args: JsonObject, ct: &CancellationToken) -> Result<Value, Fail> {
        let started = Instant::now();
        let mut note = Note::default();
        let r = self.perform(caller, op, &args, ct, &mut note).await;
        // What the dashboard only looks at, and its own "are you sure?", would bury what matters.
        let asked = matches!(&r, Err(f) if f.code == "confirm_required");
        if !asked && (caller.from == From::Mcp || !op.read) {
            self.record(caller, op, &args, &note, started.elapsed(), &r).await;
        }
        r
    }

    pub async fn record(&self, caller: &Caller, op: &Op, args: &JsonObject, note: &Note, took: Duration, r: &Result<Value, Fail>) {
        let error = r.as_ref().err().map(|f| redact(&format!("{}: {}", f.code, f.message)).chars().take(500).collect::<String>());
        let approval = match r {
            Err(f) if f.code == "approval_required" => "waiting",
            Err(f) if f.code == "rejected" => "rejected",
            _ => note.approval.as_str(),
        };
        let exit = r.as_ref().ok().and_then(|v| v["exit_code"].as_i64());
        let none = [(None, String::new())];
        let targets = if note.targets.is_empty() { &none[..] } else { &note.targets[..] };
        for (id, name) in targets {
            // Of several servers, each gets its own line and result.
            let own = r.as_ref().ok().and_then(|v| v["results"].as_array()).and_then(|l| l.iter().find(|x| Some(x["id"].as_str()) == Some(id.as_deref())));
            let failed = own.and_then(|o| o["error"]["message"].as_str());
            let line = Line {
                manager: op.manager.as_str(),
                target_id: id.as_deref(),
                target: name,
                user: &caller.user,
                client: &caller.client,
                mcp: caller.from == From::Mcp,
                op: op.name,
                params: sanitized(args),
                took,
                exit,
                approval,
                ok: r.is_ok() && failed.is_none(),
                error: error.as_deref().or(failed),
            };
            self.write_line(line).await;
        }
        self.changed();
    }

    pub async fn write_line(&self, l: Line<'_>) {
        let r = sqlx::query("INSERT INTO native_activity(ts,manager,target_id,target,user,client,op,params,duration_ms,exit_code,approval,ok,error,mcp) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?)")
            .bind(now_ms())
            .bind(l.manager)
            .bind(l.target_id)
            .bind(l.target)
            .bind(l.user)
            .bind(l.client)
            .bind(l.op)
            .bind(l.params)
            .bind(l.took.as_millis() as i64)
            .bind(l.exit)
            .bind(l.approval)
            .bind(l.ok)
            .bind(l.error)
            .bind(l.mcp)
            .execute(&self.db)
            .await;
        if let Err(e) = r {
            tracing::error!(target: "native", "history: {e}");
        }
    }

    fn find_target(&self, table: &Table, caller: &Caller, m: Manager, asked: &str) -> Result<Arc<Host>, Fail> {
        let s = self.settings.load();
        let rules = self.rules(table, &s, caller, None, m);
        let mut fit = table.hosts.values().filter(|h| {
            let t = h.target.load();
            t.manager == m && rules.sees(caller, &t) && (t.id == asked || t.name.eq_ignore_ascii_case(asked))
        });
        fit.next().cloned().ok_or_else(|| Fail::new("not_found", format!("There is no server \"{asked}\", or it is turned off. Ask for the list first.")))
    }

    async fn perform(self: &Arc<Self>, caller: &Caller, op: &'static Op, args: &JsonObject, ct: &CancellationToken, note: &mut Note) -> Result<Value, Fail> {
        op.check(args)?;
        if !self.on(op.manager) {
            return Err(Fail::new("disabled", "This manager is turned off."));
        }
        let table = self.table.load_full();
        {
            let s = self.settings.load();
            if !self.rules(&table, &s, caller, None, op.manager).client_allows(caller, op) {
                return Err(Fail::new("not_allowed", format!("{} is not allowed for this client.", op.name)));
            }
        }
        let short = op.name.split_once('_').map_or(op.name, |x| x.1);
        if op.on == On::None {
            return match short {
                "list_servers" | "list_computers" | "list_hosts" | "list_devices" => Ok(self.list(&table, caller, op.manager)),
                _ if op.manager.api() => esxi::shared(self, caller, op.manager, short, args).await,
                _ if op.manager == Manager::Infrastructure => infra::run(self, caller, short, args, ct).await,
                _ => self.job(&table, caller, op, short, args),
            };
        }
        let asked: Vec<&str> = match op.on {
            On::Many => op.target_param().map(|p| texts(args, p.name)).unwrap_or_default(),
            _ => op.target_param().map(|p| vec![text(args, p.name)]).unwrap_or_default(),
        };
        let mut hosts: Vec<Arc<Host>> = vec![];
        for a in asked {
            let h = self.find_target(&table, caller, op.manager, a)?;
            if !hosts.iter().any(|x| Arc::ptr_eq(x, &h)) {
                hosts.push(h);
            }
        }
        let targets: Vec<Arc<Target>> = hosts.iter().map(|h| h.target.load_full()).collect();
        note.targets = targets.iter().map(|t| (Some(t.id.clone()), t.name.clone())).collect();
        let mut wants = false;
        let mut reach = vec![];
        let mut control = true;
        for t in &targets {
            let g = self.permit(&table, caller, t, op, args)?;
            wants |= g.approval;
            reach.push(g.reach);
            control &= g.control;
        }
        let preset = if short == "run_preset" {
            match self.preset(op.manager, text(args, "preset")).await? {
                Ok(p) => Some(p),
                Err(list) => return Ok(list),
            }
        } else {
            None
        };
        let asks = preset.as_ref().is_some_and(|p| p.approval);
        wants |= asks && !control;
        let filled = preset.as_ref().map(|p| fill(op.manager, p, args.get("arguments").and_then(Value::as_object).unwrap_or(&Map::new()))).transpose()?;
        if wants {
            note.approval = if caller.from == From::Admin {
                if !caller.confirmed {
                    return Err(Fail::new("confirm_required", "Confirm this first."));
                }
                "confirmed in the dashboard".into()
            } else {
                // An approved preset is only approved as it was then.
                self.approval(caller, op, &targets, args, preset.as_ref().map_or("", |p| &p.command), ct).await?
            };
        } else if control && (asks || op.wants_approval(args) || policy::always(op, args)) {
            note.approval = "full control".into();
        }
        if op.on == On::Many {
            let mut work: Vec<BoxFuture<'_, Value>> = vec![];
            for (h, reach) in hosts.iter().zip(&reach) {
                work.push(self.commands(caller, h, *reach, op.manager, args, ct));
            }
            let results: Vec<Value> = futures::stream::iter(work).buffered(16).collect().await;
            return Ok(json!({"results": results}));
        }
        self.one(caller, &hosts[0], reach[0], op.manager, short, args, filled, ct).await
    }

    /// Whether the caller may know about a device at all.
    pub fn visible(&self, caller: &Caller, id: &str) -> bool {
        let table = self.table.load();
        let s = self.settings.load();
        table.hosts.get(id).is_some_and(|h| {
            let t = h.target.load();
            self.rules(&table, &s, caller, None, t.manager).sees(caller, &t) && self.gate.pass(caller, id).is_ok()
        })
    }

    /// Leave for one more device in a piece of work, by the same rules as a call of `op` on it. `path` is what the call
    /// would be about, and what a person who approves it sees.
    pub async fn seat(self: &Arc<Self>, caller: &Caller, op: &str, device: &str, path: &str, ct: &CancellationToken) -> Result<Seat, Fail> {
        self.seat_for(caller, op, device, json!({"path": path}), ct).await
    }
    pub async fn seat_for(self: &Arc<Self>, caller: &Caller, op: &str, device: &str, args: Value, ct: &CancellationToken) -> Result<Seat, Fail> {
        let op = ops::find(op).ok_or_else(|| Fail::internal(format!("no operation {op}")))?;
        if !self.on(op.manager) {
            return Err(Fail::new("disabled", "The manager of this device is turned off."));
        }
        let table = self.table.load_full();
        let h = self.find_target(&table, caller, op.manager, device)?;
        let t = h.target.load_full();
        let mut args = args.as_object().cloned().unwrap_or_default();
        args.insert(op.target_param().map_or("device_id", |p| p.name).into(), json!(t.id));
        let g = self.permit(&table, caller, &t, op, &args)?;
        if g.approval && caller.from != From::Admin {
            self.approval(caller, op, std::slice::from_ref(&t), &args, "", ct).await?;
        }
        self.gate.pass(caller, &t.id)?;
        Ok(Seat { n: self.clone(), h, caller: caller.clone(), reach: g.reach, ct: ct.clone() })
    }

    /// Several commands on one server, one after another. Stops at the first that could not run.
    fn commands<'a>(
        self: &'a Arc<Self>,
        caller: &'a Caller,
        h: &'a Arc<Host>,
        reach: Reach,
        m: Manager,
        args: &'a JsonObject,
        ct: &'a CancellationToken,
    ) -> BoxFuture<'a, Value> {
        Box::pin(self.commands_inner(caller, h, reach, m, args, ct))
    }
    async fn commands_inner(self: &Arc<Self>, caller: &Caller, h: &Arc<Host>, reach: Reach, m: Manager, args: &JsonObject, ct: &CancellationToken) -> Value {
        let mut done = vec![];
        let t = h.target.load_full();
        for c in texts(args, "commands") {
            let mut one = JsonObject::new();
            one.insert("command".into(), json!(c));
            one.insert("timeout_secs".into(), args.get("timeout_secs").cloned().unwrap_or(Value::Null));
            match self.one(caller, h, reach, m, if m == Manager::Ssh { "execute" } else { "powershell" }, &one, None, ct).await {
                Ok(mut v) => {
                    v["command"] = json!(c);
                    done.push(v);
                }
                Err(f) => return json!({"id": t.id, "name": t.name, "commands": done, "error": f.json()["error"]}),
            }
        }
        json!({"id": t.id, "name": t.name, "commands": done})
    }

    /// One operation on one server. The rules were checked before, the switch for AI apps is checked again here: an
    /// approval or a list of commands can take a while.
    async fn one(
        self: &Arc<Self>,
        caller: &Caller,
        h: &Arc<Host>,
        reach: Reach,
        m: Manager,
        op: &str,
        a: &JsonObject,
        preset: Option<(String, Vec<(String, String)>)>,
        ct: &CancellationToken,
    ) -> Result<Value, Fail> {
        let pass = self.gate.pass(caller, &h.target.load().id)?;
        let stop = ct.child_token();
        pass.hold(&stop, self.act(caller, h, reach, m, op, a, preset, &stop)).await
    }

    async fn act(
        self: &Arc<Self>,
        caller: &Caller,
        h: &Arc<Host>,
        reach: Reach,
        m: Manager,
        op: &str,
        a: &JsonObject,
        preset: Option<(String, Vec<(String, String)>)>,
        ct: &CancellationToken,
    ) -> Result<Value, Fail> {
        let t = h.target.load_full();
        let s = self.settings.load().native.clone();
        let timeout = a.get("timeout_secs").and_then(Value::as_u64).map_or(self.times(&t).1, |s| Duration::from_secs(s.min(3600)));
        let ctx = Ctx { n: self, h, caller, reach, ct, timeout };
        match op {
            "connection_status" => return Ok(self.connection(h)),
            "disconnect" => {
                h.disconnect().await;
                h.parked.store(true, Ordering::Relaxed);
                self.changed();
                return Ok(json!({"state": "disconnected"}));
            }
            "connect" | "test_connection" => {
                self.open(&ctx).await?;
                return Ok(self.connection(h));
            }
            _ => {}
        }
        let _slot = tokio::select! {
            p = tokio::time::timeout(Duration::from_secs(30), h.ops.clone().acquire_owned()) => p.ok().and_then(Result::ok).ok_or_else(|| Fail::new("busy", format!("{} is busy with other requests. Try again shortly.", t.name)))?,
            () = ct.cancelled() => return Err(Fail::new("cancelled", "The request was cancelled.")),
        };
        let _busy = h.begin();
        let max = s.max_output_kb as usize * 1024;
        if let Some(op) = ops::find(&format!("{}_{op}", m.as_str())).filter(|o| !m.api() && o.category == Category::Files).map(|_| op) {
            let cap = if caller.from == From::Mcp { max } else { max.max(4 << 20) };
            return self.files_retry(&ctx, op, a, cap, u64::from(s.max_transfer_mb) << 20).await;
        }
        let started = Instant::now();
        let shown = |o: conn::Output| {
            let secrets = |b: &[u8]| redact(&String::from_utf8_lossy(b));
            json!({"exit_code": o.exit, "stdout": secrets(&o.stdout), "stderr": secrets(&o.stderr), "duration_ms": started.elapsed().as_millis() as u64,
                "truncated": o.truncated, "timed_out": o.timed_out, "signal": o.signal})
        };
        let sudo = a.get("sudo") == Some(&Value::Bool(true));
        let (code, vars) = preset.unwrap_or_else(|| (text(a, "command").to_string(), vec![]));
        let dir = if text(a, "directory").is_empty() { t.config.default_dir.as_str() } else { text(a, "directory") };
        match (m, op) {
            (Manager::Ssh, "execute" | "run_preset") => {
                let r = posix::command(&ctx, &code, dir, sudo, &vars).await?;
                Ok(shown(self.go(h, r, timeout, max, ct).await?))
            }
            (Manager::Windows, "powershell" | "run_preset") => {
                let dir = if dir.is_empty() { String::new() } else { files::parse(m, dir)? };
                let args: Map<String, Value> = vars.into_iter().map(|(k, v)| (k, json!(v))).collect();
                let json_out = a.get("json") == Some(&Value::Bool(true));
                let c = powershell::Command { code: &code, args: json!(args), dir: &dir, json: json_out, timeout, limit: max };
                let o = powershell::collected(self, h, &ctx.who(), c, ct).await?;
                let parsed: Option<Value> = json_out.then(|| serde_json::from_slice(&o.stdout).ok()).flatten();
                let mut v = shown(o);
                if let Some(p) = parsed {
                    v["result"] = p;
                    v.as_object_mut().map(|m| m.remove("stdout"));
                }
                Ok(v)
            }
            (_, "job_start") => {
                let timeout = Duration::from_secs(a.get("timeout_secs").and_then(Value::as_u64).unwrap_or(86_400));
                let ctx = Ctx { timeout, ..ctx };
                let what = if m == Manager::Ssh {
                    jobs::What::Posix(posix::command(&ctx, &code, dir, false, &[]).await?)
                } else {
                    jobs::What::PowerShell { code: code.clone(), args: json!({}), dir: if dir.is_empty() { String::new() } else { files::parse(m, dir)? } }
                };
                Ok(jobs::start(&ctx, what, timeout, &code)?.view())
            }
            _ if m.api() => self.noticed(h, by_service(&ctx, m, op, a).await).await,
            _ => by_service(&ctx, m, op, a).await,
        }
    }

    async fn noticed(&self, h: &Arc<Host>, r: Result<Value, Fail>) -> Result<Value, Fail> {
        if let Err(f) = &r {
            self.lost(h, f).await;
        }
        r
    }

    /// Reading may be tried again on a fresh file session; anything else may have happened already.
    async fn files_retry(self: &Arc<Self>, ctx: &Ctx<'_>, op: &str, a: &JsonObject, cap: usize, max: u64) -> Result<Value, Fail> {
        let r = ctx.files().run(op, a, cap, max).await;
        match r {
            Err(f) if f.code == "closed" => {
                self.drop_sftp(ctx.h).await;
                let reads = ["list_directory", "read_file", "download", "file_info", "search_files", "list_drives"].contains(&op);
                if reads { ctx.files().run(op, a, cap, max).await } else { Err(f) }
            }
            r => r,
        }
    }

    /// Connects and learns what the server can do, the first time.
    pub async fn open(self: &Arc<Self>, ctx: &Ctx<'_>) -> Result<(), Fail> {
        let h = ctx.h;
        if h.target.load().local {
            h.set_state(State::Connected, None);
        } else if h.target.load().manager.api() {
            self.session(h).await?;
        } else {
            let l = self.link(h).await?;
            let ms = l.ping().await?;
            h.status.lock().unwrap().latency_ms = Some(ms);
        }
        h.used.store(now_ms(), Ordering::Relaxed);
        if h.facts.load().is_none() {
            let _busy = h.begin();
            match h.target.load().manager {
                Manager::Ssh => drop(posix::detect(ctx).await?),
                Manager::Windows => drop(windows::detect(ctx).await?),
                Manager::Esxi => esxi::detect(ctx).await?,
                _ => synology::detect(ctx).await?,
            };
        }
        self.changed();
        Ok(())
    }

    pub fn connection(&self, h: &Host) -> Value {
        let t = h.target.load();
        let (idle, busy) = h.shells.count();
        let mut v = json!(h.status.lock().unwrap().clone());
        v["id"] = json!(t.id);
        v["name"] = json!(t.name);
        v["reconnects"] = json!(h.reconnects.load(Ordering::Relaxed));
        v["active_operations"] = json!(h.active.load(Ordering::Relaxed));
        v["jobs"] = json!(self.jobs.active(&t.id));
        v["last_used_at"] = json!(h.used.load(Ordering::Relaxed));
        if t.manager == Manager::Windows {
            v["powershell_sessions"] = json!(idle as u32 + busy);
        }
        v
    }

    /// CPU, memory and disks for the dashboard's tables, at most once per interval however many people look.
    pub async fn sample(self: &Arc<Self>, h: &Arc<Host>, caller: &Caller) -> Option<Value> {
        let _one = h.sampling.try_lock().ok()?;
        let hopeless =
            h.status.lock().unwrap().code.is_some_and(|c| matches!(c, "auth_failed" | "host_key_changed" | "host_key_unknown" | "bad_key" | "credential"));
        if h.parked.load(Ordering::Relaxed) || hopeless {
            return None;
        }
        let every = i64::from(self.settings.load().native.refresh_secs) * 1000;
        if let Some((at, v)) = h.sample.lock().unwrap().as_ref()
            && now_ms() - at < every * 9 / 10
        {
            return Some(v.clone());
        }
        let ct = CancellationToken::new();
        let ctx = Ctx { n: self, h, caller, reach: Reach::Listed, ct: &ct, timeout: Duration::from_secs(20) };
        let _slot = h.ops.clone().try_acquire_owned().ok()?;
        if !h.target.load().local && !h.target.load().manager.api() {
            let l = self.link(h).await.ok()?;
            if let Ok(ms) = l.ping().await {
                h.status.lock().unwrap().latency_ms = Some(ms);
            }
        }
        let r = match h.target.load().manager {
            Manager::Ssh => posix::status(&ctx, &["cpu", "memory", "disk", "uptime"]).await,
            Manager::Windows => windows::status(&ctx, &["cpu", "memory", "disk", "uptime", "user", "reboot"]).await,
            Manager::Esxi => self.noticed(h, esxi::status(&ctx).await).await,
            _ => self.noticed(h, synology::status(&ctx).await).await,
        };
        let v = r.ok()?;
        // The connection stays open while someone looks.
        h.used.store(now_ms(), Ordering::Relaxed);
        *h.sample.lock().unwrap() = Some((now_ms(), v.clone()));
        Some(v)
    }

    fn list(&self, table: &Table, caller: &Caller, m: Manager) -> Value {
        let s = self.settings.load();
        let rules = self.rules(table, &s, caller, None, m);
        let all: Vec<Value> = table
            .hosts
            .values()
            .filter_map(|h| {
                let t = h.target.load();
                if t.manager != m || !rules.sees(caller, &t) {
                    return None;
                }
                let st = h.status.lock().unwrap().clone();
                let f = h.facts.load();
                let profile =
                    t.rule.profile.or_else(|| t.group_id.as_ref().and_then(|g| table.groups.get(g)).and_then(|g| g.1.profile)).unwrap_or(Profile::Monitoring);
                Some(json!({
                    "id": t.id, "name": t.name, "description": t.description, "os": f.as_ref().as_ref().map(|f| f["os"].clone()), "tags": t.tags,
                    "group": t.group_id.as_ref().and_then(|g| table.groups.get(g)).map(|g| &g.0), "state": st.state, "error": st.error,
                    "permissions": if t.config.full_control { Profile::Administrator } else { profile },
                    "allowed_folders": if t.config.full_control { &[][..] } else { &t.config.allowed_paths }, "full_control": t.config.full_control,
                }))
            })
            .collect();
        let mut v = json!({"total": all.len()});
        v[match m {
            Manager::Ssh => "servers",
            Manager::Windows => "computers",
            _ => "devices",
        }] = json!(all);
        v
    }

    /// Looking at jobs and stopping them. A client only sees its own.
    fn job(&self, table: &Table, caller: &Caller, op: &Op, short: &str, a: &JsonObject) -> Result<Value, Fail> {
        let mine = |j: &jobs::Job| {
            j.manager == op.manager
                && (caller.from == From::Admin || (j.client_id == caller.client_id && j.user_id == caller.user_id))
                && table.hosts.get(&j.target_id).is_some_and(|h| self.permit(table, caller, &h.target.load(), op, a).is_ok())
        };
        let id = text(a, "job_id");
        if short == "job_status" && id.is_empty() {
            return Ok(json!({"jobs": self.jobs.all().iter().filter(|j| mine(j)).map(|j| j.view()).collect::<Vec<_>>()}));
        }
        let j =
            self.jobs.get(id).filter(|j| mine(j)).ok_or_else(|| Fail::new("not_found", "There is no such job. Finished jobs are forgotten after an hour."))?;
        Ok(match short {
            "job_status" => j.view(),
            "job_output" => j.output(a.get("cursor").and_then(Value::as_u64).unwrap_or(0), 128 << 10),
            _ => {
                j.cancel();
                json!({"job_id": j.id, "cancelling": j.running()})
            }
        })
    }

    /// The preset with this name, or the list to choose from.
    async fn preset(&self, m: Manager, name: &str) -> Result<Result<Preset, Value>, Fail> {
        type Row = (String, String, String, bool);
        let rows: Vec<Row> = sqlx::query_as("SELECT name,description,command,approval FROM native_presets WHERE manager=? ORDER BY name")
            .bind(m.as_str())
            .fetch_all(&self.db)
            .await
            .map_err(Fail::internal)?;
        let mut all: Vec<Preset> = rows.into_iter().map(|(name, description, command, approval)| Preset { name, description, command, approval }).collect();
        if name.is_empty() {
            return Ok(Err(
                json!({"presets": all.iter().map(|p| json!({"name": p.name, "description": p.description, "arguments": placeholders(&p.command), "needs_approval": p.approval})).collect::<Vec<_>>()}),
            ));
        }
        let i = all
            .iter()
            .position(|p| p.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| Fail::new("not_found", format!("There is no preset {name}. Leave the name out to list them.")))?;
        Ok(Ok(all.swap_remove(i)))
    }

    /// A streamed transfer for the dashboard. Goes through the same checks as the tools.
    pub async fn transfer(self: &Arc<Self>, caller: &Caller, h: &Arc<Host>, upload: bool, args: &JsonObject) -> Result<Reach, Fail> {
        let t = h.target.load_full();
        let op = ops::find(match (t.manager, upload) {
            (Manager::Ssh, true) => "ssh_upload",
            (Manager::Ssh, false) => "ssh_download",
            (Manager::Windows, true) => "windows_upload",
            (Manager::Windows, false) => "windows_download",
            (Manager::Esxi, true) => "esxi_upload_file",
            (Manager::Esxi, false) => "esxi_download_file",
            (_, true) => "synology_upload_file",
            (_, false) => "synology_download_file",
        })
        .expect("in the table");
        let table = self.table.load_full();
        let g = self.permit(&table, caller, &t, op, args)?;
        if g.approval {
            if caller.from != From::Admin {
                let mut a = args.clone();
                a.remove("content_base64");
                self.approval(caller, op, &[t], &a, "", &CancellationToken::new()).await?;
            } else if !caller.confirmed {
                return Err(Fail::new("confirm_required", "Confirm this first."));
            }
        }
        Ok(g.reach)
    }
}

/// What the history says about a call besides its result.
#[derive(Default)]
pub struct Note {
    pub targets: Vec<(Option<String>, String)>,
    pub approval: String,
}

/// One line of the history.
/// One line of the history, which the Computer Use Manager shares.
pub struct Line<'a> {
    pub manager: &'a str,
    pub target_id: Option<&'a str>,
    pub target: &'a str,
    pub user: &'a str,
    pub client: &'a str,
    /// An AI app did it, not a person in the dashboard.
    pub mcp: bool,
    pub op: &'a str,
    pub params: String,
    pub took: Duration,
    pub exit: Option<i64>,
    pub approval: &'a str,
    pub ok: bool,
    pub error: Option<&'a str>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_values_stay_values() {
        let p = Preset { name: "p".into(), description: String::new(), command: "tail -n {lines} /var/log/{file}".into(), approval: false };
        let a = |v: Value| v.as_object().cloned().unwrap();
        let (code, vars) = fill(Manager::Ssh, &p, &a(json!({"lines": "5", "file": "x; rm -rf /"}))).unwrap();
        assert_eq!(code, "tail -n \"$HUB_lines\" /var/log/\"$HUB_file\"");
        assert_eq!(vars[1].1, "x; rm -rf /");
        let (code, _) = fill(Manager::Windows, &p, &a(json!({"lines": "5", "file": "x"}))).unwrap();
        assert!(code.starts_with("param([string]${HUB_lines}, [string]${HUB_file})\n"));
        for bad in
            [json!({"lines": "5"}), json!({"lines": "5", "file": "-x"}), json!({"lines": "5", "file": "a\nb"}), json!({"lines": "5", "file": "a", "more": "x"})]
        {
            assert!(fill(Manager::Ssh, &p, &a(bad)).is_err());
        }
    }

    #[test]
    fn history_hides_contents_and_secrets() {
        let a = json!({"path": "/x", "content": "secret text", "command": "mysql --password=hunter22 x"});
        let s = sanitized(a.as_object().unwrap());
        assert!(!s.contains("secret text") && !s.contains("hunter22") && s.contains("(11 characters)"), "{s}");
    }

    #[test]
    fn pages() {
        let all: Vec<Value> = (0..5).map(|i| json!({"name": format!("n{i}")})).collect();
        let a = json!({"offset": 1, "limit": 2});
        let v = page("x", all.clone(), a.as_object().unwrap(), 100);
        assert_eq!((v["total"].as_u64(), v["next_offset"].as_u64(), v["x"][0]["name"].as_str()), (Some(5), Some(3), Some("n1")));
        let v = page("x", all, json!({"filter": "N4"}).as_object().unwrap(), 100);
        assert_eq!((v["total"].as_u64(), v["next_offset"].is_null()), (Some(1), true));
    }
}
