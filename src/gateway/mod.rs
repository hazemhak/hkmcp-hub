//! Routing between MCP clients and the connected servers.
pub mod config;
pub mod oauth;
pub mod openapi;
mod refusal;
pub mod rest;
#[cfg(target_os = "linux")]
mod sandbox;
pub mod server;
pub mod sse;
pub mod store;
pub mod upstream;

use crate::{
    auth::{Principal, RateLimiter},
    computer::{self, Computers},
    crypto::{self, MasterKey},
    error::anyhow_lite::{Context, Result},
    metrics::{Metrics, RequestRecord},
    native::{self, Manager, Native},
    net::ssrf::Policy,
    settings::{Settings, ToolPrefix, now_ms},
};
use arc_swap::ArcSwap;
use config::{Secrets, ServerConfig};
use dashmap::DashMap;
use rmcp::model::*;
use serde::Serialize;
use sqlx::SqlitePool;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU32, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::{Semaphore, broadcast, mpsc};
use tokio_util::sync::CancellationToken;
use upstream::{CallError, ProgressSink, ServerDef, State, Upstream};

pub fn policy(cfg: &ServerConfig, s: &Settings) -> Policy {
    Policy { allow_lan: cfg.allow_lan, lan: s.lan_allowlist() }
}

/// What every server handle needs from the rest of the hub.
pub struct Shared {
    pub db: SqlitePool,
    pub key: MasterKey,
    pub data_dir: PathBuf,
    pub settings: Arc<ArcSwap<Settings>>,
    pub oauth: oauth::UpstreamOAuth,
    pub events: broadcast::Sender<Event>,
    pub native: Arc<Native>,
    pub computers: Arc<Computers>,
    discover: mpsc::UnboundedSender<String>,
}
impl Shared {
    pub fn request_discovery(&self, id: &str) {
        let _ = self.discover.send(id.to_string());
    }
    pub fn emit_status(&self, id: &str) {
        let _ = self.events.send(Event::Server { id: id.into() });
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Server {
        id: String,
    },
    Tools,
    Sessions,
    Marketplace,
    Settings,
    Backup,
    /// Something changed in the SSH or the Windows Manager.
    Native,
    /// A computer with the computer use agent came, went or changed.
    Computers,
    Notice {
        level: &'static str,
        message: String,
    },
}

#[derive(Debug, Clone)]
pub struct ToolEntry {
    pub tool: Tool,
    pub enabled: bool,
    /// An administrator confirmed that this tool only reads.
    pub read_only: bool,
}

pub struct ServerEntry {
    pub up: Arc<Upstream>,
    pub tools: Vec<ToolEntry>,
    pub prompts: Vec<Prompt>,
    pub resources: Vec<Resource>,
    pub templates: Vec<ResourceTemplate>,
}

#[derive(Debug, Clone)]
pub struct Group {
    pub id: String,
    pub slug: String,
    pub name: String,
    pub description: String,
    pub read_only: bool,
    pub restrict_users: bool,
    pub rate_limit_per_min: u32,
    pub timeout_secs: u64,
}

struct Exposed {
    tool: Tool,
    server: Arc<ServerEntry>,
    original: String,
    read_only: bool,
}

/// Everything one endpoint offers, computed once when something changes.
pub struct GroupView {
    pub group: Group,
    tools: Vec<Exposed>,
    tool_index: HashMap<String, usize>,
    prompts: Vec<(Prompt, Arc<ServerEntry>, String)>,
    resources: Vec<(Resource, Arc<ServerEntry>, String)>,
    templates: Vec<(ResourceTemplate, Arc<ServerEntry>)>,
    servers: Vec<Arc<ServerEntry>>,
    slots: Option<(i64, Arc<Semaphore>)>,
    /// The hub's own managers in this endpoint, and which of their operations it offers.
    native: Vec<(Manager, Arc<ServerEntry>, Vec<(&'static str, bool)>)>,
    native_count: usize,
}
impl GroupView {
    pub fn tool_count(&self) -> usize {
        self.tools.len() + self.native_count
    }
    /// The name of a manager's tool here. It only changes when another server uses the same one.
    fn native_name(&self, e: &ServerEntry, tool: &str) -> String {
        if self.tool_index.contains_key(tool) { exposed_name(&e.up.def.slug, tool) } else { tool.into() }
    }
}

#[derive(Default)]
pub struct Table {
    pub servers: BTreeMap<String, Arc<ServerEntry>>,
    pub groups: HashMap<String, Arc<GroupView>>,
}

/// The access one principal has to one group.
#[derive(Clone)]
pub struct Access {
    pub principal: Arc<Principal>,
    pub view: Arc<GroupView>,
    pub read_only: bool,
}
impl Access {
    fn allows(&self, server_id: &str, tool: &str, tool_read_only: bool) -> bool {
        (tool_read_only || !self.read_only) && !self.principal.denies.contains(&(server_id.to_string(), tool.to_string()))
    }
    fn granted<'a>(&self, e: &ServerEntry, ops: &'a [(&'static str, bool)]) -> HashSet<&'a str> {
        ops.iter().filter(|(n, read)| self.allows(&e.up.def.id, n, *read)).map(|x| x.0).collect()
    }
    pub fn caller(&self) -> native::Caller {
        caller(&self.principal)
    }
}
/// Somebody as the managers see them. A key keeps its own identity; apps that sign in get a new grant each time, so
/// they go by their name.
fn caller(p: &Principal) -> native::Caller {
    native::Caller {
        from: native::From::Mcp,
        user_id: p.user_id.clone(),
        user: p.username.clone(),
        client_id: if p.credential_id.starts_with("key:") { p.credential_id.clone() } else { format!("app:{}", p.credential_label) },
        client: p.credential_label.clone(),
        confirmed: false,
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ClientSession {
    pub id: String,
    pub client: String,
    pub client_version: String,
    pub protocol: String,
    pub group: String,
    pub user: String,
    #[serde(skip)]
    pub user_id: String,
    pub credential: String,
    #[serde(skip)]
    pub credential_id: String,
    pub ip: String,
    pub started_at: i64,
    pub last_seen: i64,
    pub requests: u64,
    #[serde(skip)]
    pub mcp_id: Option<String>,
}
pub struct SessionHandle {
    pub info: std::sync::Mutex<ClientSession>,
    pub peer: Option<rmcp::service::Peer<rmcp::RoleServer>>,
}

pub struct Gateway {
    pub shared: Arc<Shared>,
    pub table: ArcSwap<Table>,
    pub metrics: Arc<Metrics>,
    pub limiter: RateLimiter,
    pub sessions: DashMap<String, Arc<SessionHandle>>,
    pub changed: tokio::sync::watch::Sender<u64>,
    reload_lock: tokio::sync::Mutex<()>,
    /// Held while a discovery is stored and published, so nobody is told "done" before the new table is in use.
    store_lock: tokio::sync::Mutex<()>,
    slots: ArcSwap<(u32, Arc<Semaphore>)>,
    waiting: AtomicU32,
    pub rejected: AtomicU64,
}

/// Names clients accept: letters, digits, `_` and `-`, at most 64 characters.
pub fn exposed_name(prefix: &str, name: &str) -> String {
    let clean = |s: &str| -> String { s.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') { c } else { '_' }).collect() };
    let full = if prefix.is_empty() { clean(name) } else { format!("{}__{}", clean(prefix), clean(name)) };
    let changed = clean(name) != name;
    if full.len() <= 64 && !changed {
        return full;
    }
    // Shortened or altered names get a hash, so two long names cannot become the same one.
    let hash = &crypto::sha256_hex(format!("{prefix}\0{name}"))[..6];
    format!("{}_{hash}", &full[..full.len().min(57)])
}

impl Gateway {
    pub fn new(
        db: SqlitePool,
        key: MasterKey,
        data_dir: PathBuf,
        settings: Arc<ArcSwap<Settings>>,
        metrics: Arc<Metrics>,
        events: broadcast::Sender<Event>,
    ) -> (Arc<Self>, mpsc::UnboundedReceiver<String>) {
        let (discover, rx) = mpsc::unbounded_channel();
        let max = settings.load().gateway.max_concurrency;
        let native = Native::new(db.clone(), key.clone(), &data_dir, settings.clone(), events.clone());
        let computers = Computers::new(native.clone(), settings.clone(), events.clone());
        let shared =
            Arc::new(Shared { native, computers, oauth: oauth::UpstreamOAuth::new(db.clone(), key.clone()), db, key, data_dir, settings, events, discover });
        let g = Self {
            shared,
            table: Default::default(),
            metrics,
            limiter: Default::default(),
            sessions: DashMap::new(),
            changed: tokio::sync::watch::channel(0).0,
            reload_lock: Default::default(),
            store_lock: Default::default(),
            slots: ArcSwap::from_pointee((max, Arc::new(Semaphore::new(max as usize)))),
            waiting: AtomicU32::new(0),
            rejected: AtomicU64::new(0),
        };
        (Arc::new(g), rx)
    }

    pub async fn load_defs(&self) -> Result<Vec<ServerDef>> {
        type Row = (String, String, String, String, String, Option<Vec<u8>>, bool);
        let rows: Vec<Row> =
            sqlx::query_as("SELECT id,slug,name,CASE WHEN native IS NULL THEN kind ELSE 'native' END,config,secrets,enabled FROM servers ORDER BY slug")
                .fetch_all(&self.shared.db)
                .await?;
        rows.into_iter()
            .map(|(id, slug, name, kind, cfg, secrets, enabled)| {
                let secrets: Secrets = match secrets {
                    Some(b) => serde_json::from_slice(&self.shared.key.open(&format!("server:{id}"), &b)?)?,
                    None => Secrets::default(),
                };
                Ok(ServerDef {
                    kind: serde_json::from_value(serde_json::Value::String(kind))?,
                    config: serde_json::from_str(&cfg).context(format!("configuration of {name}"))?,
                    id,
                    slug,
                    name,
                    enabled,
                    secrets,
                })
            })
            .collect()
    }

    /// Rebuilds the routing table from the database. Unchanged servers keep their connections.
    pub async fn reload(self: &Arc<Self>) -> Result<()> {
        let _one = self.reload_lock.lock().await;
        let s = self.shared.settings.load_full();
        let max = s.gateway.max_concurrency;
        if self.slots.load().0 != max {
            self.slots.store(Arc::new((max, Arc::new(Semaphore::new(max as usize)))));
        }
        let defs = self.load_defs().await?;
        self.shared.computers.set_on(defs.iter().any(|d| d.id == computer::SERVER_ID && d.enabled));
        self.shared.native.reload().await?;
        self.shared.computers.sync_access().await?;
        let mut secrets: Vec<String> = defs.iter().flat_map(|d| d.secrets.values().cloned()).collect();
        secrets.extend(self.shared.native.known_secrets().await?);
        crate::logs::set_known_secrets(secrets);

        let old = self.table.load_full();
        let mut tools: HashMap<String, Vec<ToolEntry>> = HashMap::new();
        let rows: Vec<(String, String, bool, bool)> =
            sqlx::query_as("SELECT server_id,definition,enabled,read_only FROM tools ORDER BY server_id,name").fetch_all(&self.shared.db).await?;
        for (id, def, enabled, read_only) in rows {
            if let Ok(tool) = serde_json::from_str::<Tool>(&def) {
                // For its own operations the hub knows this better than anyone could confirm it.
                let read_only = match Manager::of_server(&id) {
                    Some(_) => native::ops::find(&tool.name).is_some_and(|o| o.read),
                    None if id == computer::SERVER_ID => computer::tools::reads(&tool.name),
                    None => read_only,
                };
                tools.entry(id).or_default().push(ToolEntry { tool, enabled, read_only });
            }
        }
        let mut cache: HashMap<(String, String), String> = HashMap::new();
        let rows: Vec<(String, String, String)> = sqlx::query_as("SELECT server_id,kind,value FROM server_cache").fetch_all(&self.shared.db).await?;
        for (id, kind, v) in rows {
            cache.insert((id, kind), v);
        }
        fn cached<T: serde::de::DeserializeOwned>(c: &HashMap<(String, String), String>, id: &str, kind: &str) -> Vec<T> {
            c.get(&(id.to_string(), kind.to_string())).and_then(|v| serde_json::from_str(v).ok()).unwrap_or_default()
        }

        let mut servers = BTreeMap::new();
        let mut started = Vec::new();
        for def in defs {
            let same = old.servers.get(&def.id).filter(|e| {
                let d = &e.up.def;
                d.slug == def.slug
                    && d.kind == def.kind
                    && d.enabled == def.enabled
                    && d.config == def.config
                    && d.secrets == def.secrets
                    && !e.up.stopped.load(Ordering::Relaxed)
            });
            let up = match same {
                Some(e) => e.up.clone(),
                None => {
                    let up = Upstream::new(def.clone(), self.shared.clone());
                    started.push(up.clone());
                    up
                }
            };
            servers.insert(
                def.id.clone(),
                Arc::new(ServerEntry {
                    tools: tools.remove(&def.id).unwrap_or_default(),
                    prompts: cached(&cache, &def.id, "prompts"),
                    resources: cached(&cache, &def.id, "resources"),
                    templates: cached(&cache, &def.id, "templates"),
                    up,
                }),
            );
        }
        let groups = self.build_groups(&servers, &s).await?;
        let table = Arc::new(Table { servers, groups });
        self.table.store(table.clone());

        for (id, e) in &old.servers {
            if table.servers.get(id).is_none_or(|n| !Arc::ptr_eq(&n.up, &e.up)) {
                let up = e.up.clone();
                tokio::spawn(async move { up.stop().await });
            }
        }
        for up in started {
            self.shared.emit_status(&up.def.id);
            if up.def.enabled {
                // Lazy servers are started once when nothing is known about their tools yet.
                let known = table.servers.get(&up.def.id).is_some_and(|e| !e.tools.is_empty());
                if !up.def.config.lazy || !known {
                    self.shared.request_discovery(&up.def.id);
                }
            }
        }
        let _ = self.shared.events.send(Event::Tools);
        self.notify_clients();
        Ok(())
    }

    async fn build_groups(&self, servers: &BTreeMap<String, Arc<ServerEntry>>, s: &Settings) -> Result<HashMap<String, Arc<GroupView>>> {
        #[derive(sqlx::FromRow)]
        struct Row {
            id: String,
            slug: String,
            name: String,
            description: String,
            include_all: bool,
            read_only: bool,
            expose_resources: bool,
            expose_prompts: bool,
            restrict_users: bool,
            rate_limit_per_min: i64,
            max_concurrency: i64,
            timeout_secs: i64,
        }
        let rows: Vec<Row> = sqlx::query_as("SELECT * FROM groups WHERE enabled=1").fetch_all(&self.shared.db).await?;
        let members: Vec<(String, String, Option<String>)> =
            sqlx::query_as("SELECT group_id,server_id,tools FROM group_servers").fetch_all(&self.shared.db).await?;
        let old = self.table.load();
        let mut out = HashMap::new();
        for g in rows {
            let chosen: HashMap<&str, Option<HashSet<String>>> =
                members.iter().filter(|m| m.0 == g.id).map(|m| (m.1.as_str(), m.2.as_deref().map(|t| serde_json::from_str(t).unwrap_or_default()))).collect();
            let mut v = GroupView {
                // Keep the running count when the limit did not change.
                slots: (g.max_concurrency > 0).then(|| {
                    let same = old.groups.get(&g.slug).and_then(|o| o.slots.clone()).filter(|(n, _)| *n == g.max_concurrency);
                    same.unwrap_or_else(|| (g.max_concurrency, Arc::new(Semaphore::new(g.max_concurrency as usize))))
                }),
                group: Group {
                    id: g.id.clone(),
                    slug: g.slug.clone(),
                    name: g.name,
                    description: g.description,
                    read_only: g.read_only,
                    restrict_users: g.restrict_users,
                    rate_limit_per_min: g.rate_limit_per_min as u32,
                    timeout_secs: g.timeout_secs as u64,
                },
                tools: vec![],
                tool_index: HashMap::new(),
                prompts: vec![],
                resources: vec![],
                templates: vec![],
                servers: vec![],
                native: vec![],
                native_count: 0,
            };
            let mut raw: Vec<(Arc<ServerEntry>, &ToolEntry)> = vec![];
            for e in servers.values().filter(|e| e.up.def.enabled) {
                let pick = match chosen.get(e.up.def.id.as_str()) {
                    Some(p) => p.as_ref(),
                    None if g.include_all => None,
                    None => continue,
                };
                v.servers.push(e.clone());
                if let Some(m) = Manager::of_server(&e.up.def.id) {
                    let on = e.tools.iter().filter(|t| t.enabled && (!g.read_only || t.read_only) && pick.is_none_or(|p| p.contains(t.tool.name.as_ref())));
                    let on: Vec<_> = on.filter_map(|t| native::ops::find(&t.tool.name).map(|o| (o.name, t.read_only))).collect();
                    v.native_count += native::ops::exposed(m, s.tools.mode(m.as_str()), s.tools.picked(m.as_str()), |o| on.iter().any(|x| x.0 == o.name)).len();
                    v.native.push((m, e.clone(), on));
                    continue;
                }
                let own = e.up.def.id == computer::SERVER_ID;
                let shown = |name: &str| !own || computer::tools::shown(name, s.tools.mode("computer"), s.tools.picked("computer"));
                raw.extend(
                    e.tools
                        .iter()
                        .filter(|t| t.enabled && shown(&t.tool.name) && pick.is_none_or(|p| p.contains(t.tool.name.as_ref())))
                        .map(|t| (e.clone(), t)),
                );
            }
            // Read-only groups list only tools an administrator confirmed as read-only.
            raw.retain(|(_, t)| !g.read_only || t.read_only);
            let mut names: HashMap<&str, usize> = HashMap::new();
            raw.iter().for_each(|(_, t)| *names.entry(t.tool.name.as_ref()).or_default() += 1);
            for (e, t) in &raw {
                let slug = &e.up.def.slug;
                let bare = s.gateway.tool_prefix == ToolPrefix::OnConflict && names[t.tool.name.as_ref()] == 1;
                let prefix = match &e.up.def.config.prefix {
                    Some(p) => p.as_str(),
                    None if bare => "",
                    None => slug,
                };
                let mut name = exposed_name(prefix, &t.tool.name);
                if v.tool_index.contains_key(&name) {
                    name = exposed_name(slug, &t.tool.name);
                }
                let mut n = 2;
                while v.tool_index.contains_key(&name) {
                    name = exposed_name(&format!("{slug}{n}"), &t.tool.name);
                    n += 1;
                }
                let mut tool = t.tool.clone();
                tool.name = name.clone().into();
                v.tool_index.insert(name, v.tools.len());
                v.tools.push(Exposed { tool, server: e.clone(), original: t.tool.name.to_string(), read_only: t.read_only });
            }
            if g.expose_prompts {
                for e in &v.servers {
                    for p in &e.prompts {
                        let mut x = p.clone();
                        x.name = exposed_name(&e.up.def.slug, &p.name);
                        v.prompts.push((x, e.clone(), p.name.clone()));
                    }
                }
            }
            if g.expose_resources {
                let mut seen = HashSet::new();
                for e in &v.servers {
                    for r in &e.resources {
                        let mut x = r.clone();
                        if !seen.insert(r.uri.clone()) {
                            x.uri = format!("hkmcp://{}/{}", e.up.def.slug, percent_encoding::utf8_percent_encode(&r.uri, percent_encoding::NON_ALPHANUMERIC));
                        }
                        v.resources.push((x, e.clone(), r.uri.clone()));
                    }
                    v.templates.extend(e.templates.iter().map(|t| (t.clone(), e.clone())));
                }
            }
            out.insert(g.slug, Arc::new(v));
        }
        Ok(out)
    }

    /// Tells open clients to read the lists again.
    pub fn notify_clients(&self) {
        self.changed.send_modify(|v| *v += 1);
        let peers: Vec<_> = self.sessions.iter().filter_map(|s| s.peer.clone()).collect();
        tokio::spawn(async move {
            for p in peers {
                let _ = tokio::time::timeout(Duration::from_millis(500), async {
                    let _ = p.notify_tool_list_changed().await;
                    let _ = p.notify_prompt_list_changed().await;
                    let _ = p.notify_resource_list_changed().await;
                })
                .await;
            }
        });
    }

    /// Asks a server what it offers and stores the answer. Returns the number of tools.
    pub async fn discover(self: &Arc<Self>, id: &str) -> Result<usize> {
        let up = self.server(id).context("server not found")?.up.clone();
        let d = up.discover().await?;
        let _one = self.store_lock.lock().await;
        let now = now_ms();
        let mut changed = false;
        let mut tx = crate::db::write(&self.shared.db).await?;
        let known: HashMap<String, String> = sqlx::query_as::<_, (String, String)>("SELECT name,definition_hash FROM tools WHERE server_id=?")
            .bind(id)
            .fetch_all(&mut *tx)
            .await?
            .into_iter()
            .collect();
        let mut seen = HashSet::new();
        for t in &d.tools {
            if !seen.insert(t.name.to_string()) {
                continue;
            }
            let json = serde_json::to_string(t)?;
            let hash = crypto::sha256_hex(&json);
            match known.get(t.name.as_ref()) {
                Some(h) if *h == hash => {
                    sqlx::query("UPDATE tools SET last_seen=? WHERE server_id=? AND name=?").bind(now).bind(id).bind(t.name.as_ref()).execute(&mut *tx).await?;
                    continue;
                }
                Some(_) => {
                    // What an administrator approved is not what the server offers now, so ask again.
                    let r = sqlx::query("UPDATE tools SET definition=?,definition_hash=?,last_seen=?,read_only=0 WHERE server_id=? AND name=?")
                        .bind(&json)
                        .bind(&hash)
                        .bind(now)
                        .bind(id)
                        .bind(t.name.as_ref())
                        .execute(&mut *tx)
                        .await?;
                    if r.rows_affected() > 0 {
                        tracing::warn!(target: "mcp::gateway", server = up.def.slug, "the definition of tool {} changed; its read-only approval was cleared", t.name);
                    }
                }
                None => {
                    sqlx::query("INSERT INTO tools(server_id,name,definition,definition_hash,first_seen,last_seen) VALUES(?,?,?,?,?,?)")
                        .bind(id)
                        .bind(t.name.as_ref())
                        .bind(&json)
                        .bind(&hash)
                        .bind(now)
                        .bind(now)
                        .execute(&mut *tx)
                        .await?;
                }
            }
            changed = true;
        }
        // A service that did not answer keeps its tools, and with them what an administrator decided about them.
        let kept = |k: &str| d.missing.iter().any(|m| k.strip_prefix(m.as_str()).is_some_and(|r| r.starts_with('_')));
        for gone in known.keys().filter(|k| !seen.contains(*k) && !kept(k)) {
            sqlx::query("DELETE FROM tools WHERE server_id=? AND name=?").bind(id).bind(gone).execute(&mut *tx).await?;
            changed = true;
        }
        for (kind, v) in [
            ("prompts", serde_json::to_string(&d.prompts)?),
            ("resources", serde_json::to_string(&d.resources)?),
            ("templates", serde_json::to_string(&d.templates)?),
        ] {
            let r = sqlx::query(
                "INSERT INTO server_cache(server_id,kind,value) VALUES(?,?,?) ON CONFLICT(server_id,kind) DO UPDATE SET value=excluded.value WHERE value<>excluded.value",
            )
            .bind(id)
            .bind(kind)
            .bind(v)
            .execute(&mut *tx)
            .await?;
            changed |= r.rows_affected() > 0;
        }
        tx.commit().await?;
        if changed {
            self.reload().await?;
        }
        Ok(d.tools.len())
    }

    pub fn server(&self, id: &str) -> Option<Arc<ServerEntry>> {
        self.table.load().servers.get(id).cloned()
    }

    /// Runs discovery requests, health checks, reconnects and idle shutdown until `stop`.
    pub async fn run(self: Arc<Self>, mut discover: mpsc::UnboundedReceiver<String>, stop: CancellationToken) {
        let running: Arc<DashMap<String, ()>> = Default::default();
        let gate = Arc::new(Semaphore::new(8));
        let mut tick = tokio::time::interval(Duration::from_secs(5));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut last_health = Instant::now();
        loop {
            tokio::select! {
                () = stop.cancelled() => return,
                Some(id) = discover.recv() => {
                    if running.insert(id.clone(), ()).is_some() {
                        continue;
                    }
                    let (g, running, gate) = (self.clone(), running.clone(), gate.clone());
                    tokio::spawn(async move {
                        let _p = gate.acquire().await;
                        running.remove(&id);
                        if let Err(e) = g.discover(&id).await
                            && let Some(s) = g.server(&id)
                        {
                            tracing::debug!(target: "mcp::gateway", server = s.up.def.slug, "discovery: {e}");
                        }
                    });
                }
                _ = tick.tick() => {
                    let s = self.shared.settings.load_full();
                    let now = now_ms();
                    let health = last_health.elapsed().as_secs() >= s.gateway.health_interval_secs;
                    if health {
                        last_health = Instant::now();
                    }
                    for e in self.table.load().servers.values() {
                        let up = e.up.clone();
                        if !up.def.enabled {
                            continue;
                        }
                        let state = up.status.load().state;
                        if matches!(state, State::Error | State::Connecting) && !up.def.config.lazy && up.connections().is_empty() && up.retry_at.load(Ordering::Relaxed) <= now {
                            self.shared.request_discovery(&up.def.id);
                        }
                        let idle = up.def.config.idle_shutdown_secs.unwrap_or(s.gateway.idle_shutdown_secs);
                        let stale = state == State::Online && now - up.discovered_at.load(Ordering::Relaxed) > (s.gateway.cache_secs * 1000) as i64;
                        if stale && !up.def.config.lazy {
                            self.shared.request_discovery(&up.def.id);
                        }
                        tokio::spawn(async move {
                            if idle > 0 {
                                up.close_idle(Duration::from_secs(idle)).await;
                            }
                            if health {
                                up.check().await;
                            }
                        });
                    }
                }
            }
        }
    }

    pub async fn stop_all(&self) {
        self.shared.computers.shutdown();
        self.shared.native.shutdown().await;
        let t = self.table.load_full();
        futures::future::join_all(t.servers.values().map(|e| e.up.stop())).await;
    }

    /// Closes a server's connections and connects again.
    pub async fn restart(self: &Arc<Self>, id: &str) -> Result<()> {
        let e = self.server(id).context("server not found")?;
        e.up.stop().await;
        self.reload().await?;
        self.shared.request_discovery(id);
        Ok(())
    }

    /// The access a principal has to an endpoint, or why it has none.
    pub fn access(&self, principal: Arc<Principal>, slug: &str) -> Result<Access, &'static str> {
        let view = self.table.load().groups.get(slug).cloned().ok_or("this endpoint does not exist or is disabled")?;
        if principal.groups.as_ref().is_some_and(|g| !g.contains(&view.group.id)) {
            return Err("this credential is not valid for this endpoint");
        }
        let member = principal.memberships.get(&view.group.id).copied();
        if view.group.restrict_users && member.is_none() && !principal.admin {
            return Err("you do not have access to this endpoint");
        }
        let read_only = principal.read_only || view.group.read_only || member.unwrap_or(false);
        Ok(Access { principal, view, read_only })
    }

    pub fn list_tools(&self, a: &Access) -> Vec<Tool> {
        let mut out: Vec<Tool> = a.view.tools.iter().filter(|t| a.allows(&t.server.up.def.id, &t.original, t.read_only)).map(|t| t.tool.clone()).collect();
        for (m, e, ops) in &a.view.native {
            for mut t in self.shared.native.tools(*m, &a.caller(), &a.granted(e, ops)) {
                t.name = a.view.native_name(e, &t.name).into();
                out.push(t);
            }
        }
        out
    }
    /// How many tools this access offers, and how many it would offer with read-only access.
    pub fn count_tools(&self, a: &Access) -> (usize, usize) {
        let own = a.view.tools.iter().filter(|t| a.allows(&t.server.up.def.id, &t.original, t.read_only));
        let (mut all, mut safe) = own.fold((0, 0), |(all, safe), t| (all + 1, safe + usize::from(t.read_only)));
        for (m, e, ops) in &a.view.native {
            let of = |a: &Access| self.shared.native.tools(*m, &a.caller(), &a.granted(e, ops)).len();
            all += of(a);
            safe += of(&Access { read_only: true, ..a.clone() });
        }
        (all, safe)
    }
    pub fn list_prompts(&self, a: &Access) -> Vec<Prompt> {
        a.view.prompts.iter().map(|p| p.0.clone()).collect()
    }
    pub fn list_resources(&self, a: &Access) -> Vec<Resource> {
        a.view.resources.iter().map(|r| r.0.clone()).collect()
    }
    pub fn list_templates(&self, a: &Access) -> Vec<ResourceTemplate> {
        a.view.templates.iter().map(|t| t.0.clone()).collect()
    }

    /// Waits for a slot. Refuses at once when the queue is already full.
    async fn admit(&self, view: Option<&GroupView>, up: &Upstream, ct: &CancellationToken) -> Result<Permits, String> {
        let s = self.shared.settings.load();
        let global = self.slots.load().1.clone();
        let sems = [Some(global), view.and_then(|v| v.slots.as_ref().map(|s| s.1.clone())), Some(up.slots.clone())];
        let mut held = Vec::with_capacity(3);
        for sem in sems.into_iter().flatten() {
            if let Ok(p) = sem.clone().try_acquire_owned() {
                held.push(p);
                continue;
            }
            if self.waiting.fetch_add(1, Ordering::Relaxed) >= s.gateway.max_queue {
                self.waiting.fetch_sub(1, Ordering::Relaxed);
                self.rejected.fetch_add(1, Ordering::Relaxed);
                return Err("the hub is busy; try again shortly".into());
            }
            let r = tokio::select! {
                p = tokio::time::timeout(Duration::from_secs(30), sem.acquire_owned()) => p.ok().and_then(Result::ok),
                () = ct.cancelled() => None,
            };
            self.waiting.fetch_sub(1, Ordering::Relaxed);
            match r {
                Some(p) => held.push(p),
                None => {
                    self.rejected.fetch_add(1, Ordering::Relaxed);
                    return Err("the hub is busy; try again shortly".into());
                }
            }
        }
        Ok(Permits { _held: held })
    }

    fn check_rate(&self, a: &Access) -> Result<(), ErrorData> {
        let g = &a.view.group;
        let ok = self.limiter.allow(&a.principal.credential_id, a.principal.rate_limit_per_min)
            && self.limiter.allow(&format!("group:{}:{}", g.id, a.principal.user_id), g.rate_limit_per_min);
        if ok { Ok(()) } else { Err(ErrorData::new(ErrorCode(-32029), "rate limit reached; try again in a minute", None)) }
    }

    /// Calls a tool by the name this endpoint shows for it.
    pub async fn call_tool(&self, a: &Access, mut p: CallToolRequestParams, ctx: CallContext) -> Result<CallToolResponse, ErrorData> {
        self.check_rate(a)?;
        for (m, e, ops) in &a.view.native {
            let prefix = format!("{}__", e.up.def.slug);
            let name = p.name.strip_prefix(&prefix).unwrap_or(&p.name).to_string();
            if (native::ops::find(&name).is_some_and(|o| o.manager == *m) || (native::ops::is_compact(&name) && name.starts_with(m.as_str())))
                && a.view.native_name(e, &name) == p.name
            {
                return self.call_native(a, *m, e, ops, &name, p.arguments.unwrap_or_default(), ctx).await;
            }
        }
        // Hidden and unknown tools get the same answer, so names cannot be probed.
        let t = a
            .view
            .tool_index
            .get(p.name.as_ref())
            .map(|i| &a.view.tools[*i])
            .filter(|t| a.allows(&t.server.up.def.id, &t.original, t.read_only))
            .ok_or_else(|| ErrorData::invalid_params(format!("unknown tool: {}", p.name), None))?;
        p.name = t.original.clone().into();
        self.invoke(&t.server.up, Some(&a.view), &a.principal, p, ctx).await
    }

    /// Runs an operation of one of the hub's managers, with the same limits and statistics as any tool.
    async fn call_native(
        &self,
        a: &Access,
        m: Manager,
        e: &Arc<ServerEntry>,
        ops: &[(&'static str, bool)],
        name: &str,
        args: JsonObject,
        ctx: CallContext,
    ) -> Result<CallToolResponse, ErrorData> {
        let started = Instant::now();
        let (n, caller) = (&self.shared.native, a.caller());
        let (op, args) = match n.resolve(m, &caller, name, args) {
            Ok(x) => x,
            Err(f) => return Err(ErrorData::invalid_params(f.message, None)),
        };
        if !a.granted(e, ops).contains(op.name) {
            return Err(ErrorData::invalid_params(format!("unknown tool or action: {name}"), None));
        }
        self.metrics.in_flight.fetch_add(1, Ordering::Relaxed);
        let _in_flight = InFlight(&self.metrics);
        let r = match self.admit(Some(&a.view), &e.up, &ctx.ct).await {
            Ok(_permits) => n.call(&caller, op, args, &ctx.ct).await,
            Err(e) => Err(native::Fail::new("busy", e)),
        };
        let us = started.elapsed().as_micros() as u64;
        self.metrics.record(RequestRecord {
            method: "tools/call",
            server_id: Some(e.up.def.id.clone()),
            server: Some(e.up.def.slug.clone()),
            tool: Some(op.name.into()),
            group: a.view.group.slug.clone(),
            user_id: a.principal.user_id.clone(),
            credential: a.principal.credential_label.clone(),
            client: ctx.client,
            ok: r.is_ok(),
            duration_us: us,
            upstream_us: us,
            error: r.as_ref().err().map(|f| crate::logs::redact(&format!("{}: {}", f.code, f.message))),
        });
        Ok(match r {
            Ok(mut v) => {
                // A picture becomes a real image, and not a long text that costs the model its memory.
                let image = v.as_object_mut().and_then(|o| o.remove("_image"));
                let mut content = vec![ContentBlock::text(v.to_string())];
                if let Some((data, mime)) = image.as_ref().and_then(|i| Some((i["data"].as_str()?, i["mime"].as_str()?))) {
                    content.push(ContentBlock::image(data, mime));
                }
                CallToolResult::success(content)
            }
            Err(f) => CallToolResult::error(vec![ContentBlock::text(f.json().to_string())]),
        }
        .into())
    }

    /// Runs a tool on a known server. The caller has already checked permission.
    pub async fn invoke(
        &self,
        up: &Arc<Upstream>,
        view: Option<&GroupView>,
        who: &Principal,
        mut p: CallToolRequestParams,
        ctx: CallContext,
    ) -> Result<CallToolResponse, ErrorData> {
        let started = Instant::now();
        let name = p.name.to_string();
        self.metrics.in_flight.fetch_add(1, Ordering::Relaxed);
        let _in_flight = InFlight(&self.metrics);
        let mut upstream_us = 0;
        let outcome: Result<CallToolResponse, CallError> = async {
            let _permits = self.admit(view, up, &ctx.ct).await.map_err(CallError::Unavailable)?;
            let (up, tool) = up.route(&name).ok_or_else(|| CallError::Server(ErrorData::invalid_params(format!("unknown tool: {name}"), None)))?;
            p.name = tool.into();
            if up.def.id == computer::SERVER_ID {
                let limit = view.filter(|v| v.group.timeout_secs > 0).map(|v| Duration::from_secs(v.group.timeout_secs));
                let r = self.shared.computers.call(&caller(who), &name, p.arguments.take().unwrap_or_default(), limit, &ctx.ct, ctx.progress).await;
                return Ok(CallToolResponse::Complete(r));
            }
            let conn = tokio::select! {
                c = up.conn(ctx.session.as_deref()) => c?,
                () = ctx.ct.cancelled() => return Err(CallError::Cancelled),
            };
            let s = self.shared.settings.load();
            let mut timeout = up.call_timeout(&s);
            if let Some(v) = view.filter(|v| v.group.timeout_secs > 0) {
                timeout = timeout.min(Duration::from_secs(v.group.timeout_secs));
            }
            let t = Instant::now();
            let r = if up.def.kind == config::Kind::Rest {
                up.rest_call(&conn, &name, p.arguments.take().unwrap_or_default(), timeout, &ctx.ct).await.map(CallToolResponse::Complete)
            } else {
                // The hub's own request metadata replaces the client's.
                p.meta = None;
                let r = up.request(&conn, ClientRequest::CallToolRequest(CallToolRequest::new(p)), timeout, &ctx.ct, ctx.progress).await;
                match r {
                    Ok(ServerResult::CallToolResult(r)) => Ok(CallToolResponse::Complete(r)),
                    Ok(ServerResult::InputRequiredResult(r)) => Ok(CallToolResponse::InputRequired(r)),
                    Ok(_) => Err(CallError::Unavailable(format!("{} sent an answer that is not a tool result", up.def.name))),
                    Err(e) => Err(e),
                }
            };
            upstream_us = t.elapsed().as_micros() as u64;
            r
        }
        .await;
        up.sum_up();
        let error = match &outcome {
            Ok(CallToolResponse::Complete(r)) if r.is_error == Some(true) => Some(
                r.content
                    .iter()
                    .find_map(|c| c.as_text().map(|t| t.text.chars().take(300).collect::<String>()))
                    .unwrap_or_else(|| "the tool reported an error".into()),
            ),
            Ok(_) => None,
            Err(e) => Some(e.to_string()),
        };
        self.metrics.record(RequestRecord {
            method: "tools/call",
            server_id: Some(up.def.id.clone()),
            server: Some(up.def.slug.clone()),
            tool: Some(name),
            group: view.map_or_else(|| "(playground)".into(), |v| v.group.slug.clone()),
            user_id: who.user_id.clone(),
            credential: who.credential_label.clone(),
            client: ctx.client,
            ok: error.is_none(),
            duration_us: started.elapsed().as_micros() as u64,
            upstream_us,
            error,
        });
        match outcome {
            Ok(r) => Ok(r),
            Err(CallError::Server(e)) => Err(e),
            // As a tool result, so the model reads why it failed and can react.
            Err(e) => Ok(CallToolResult::error(vec![ContentBlock::text(e.to_string())]).into()),
        }
    }

    async fn forward(
        &self,
        a: &Access,
        server: &Arc<ServerEntry>,
        method: &'static str,
        target: String,
        req: ClientRequest,
        ctx: CallContext,
    ) -> Result<ServerResult, ErrorData> {
        self.check_rate(a)?;
        let up = &server.up;
        let started = Instant::now();
        let r: Result<ServerResult, CallError> = async {
            let _permits = self.admit(Some(&a.view), up, &ctx.ct).await.map_err(CallError::Unavailable)?;
            let conn = up.conn(ctx.session.as_deref()).await?;
            let timeout = up.call_timeout(&self.shared.settings.load());
            up.request(&conn, req, timeout, &ctx.ct, ctx.progress).await
        }
        .await;
        let us = started.elapsed().as_micros() as u64;
        self.metrics.record(RequestRecord {
            method,
            server_id: Some(up.def.id.clone()),
            server: Some(up.def.slug.clone()),
            tool: Some(target),
            group: a.view.group.slug.clone(),
            user_id: a.principal.user_id.clone(),
            credential: a.principal.credential_label.clone(),
            client: ctx.client,
            ok: r.is_ok(),
            duration_us: us,
            upstream_us: us,
            error: r.as_ref().err().map(ToString::to_string),
        });
        r.map_err(|e| match e {
            CallError::Server(e) => e,
            e => ErrorData::internal_error(e.to_string(), None),
        })
    }

    pub async fn get_prompt(&self, a: &Access, mut p: GetPromptRequestParams, ctx: CallContext) -> Result<GetPromptResponse, ErrorData> {
        let (_, server, original) =
            a.view.prompts.iter().find(|x| x.0.name == p.name).ok_or_else(|| ErrorData::invalid_params(format!("unknown prompt: {}", p.name), None))?;
        p.name = original.clone();
        p.meta = None;
        match self.forward(a, server, "prompts/get", original.clone(), ClientRequest::GetPromptRequest(GetPromptRequest::new(p)), ctx).await? {
            ServerResult::GetPromptResult(r) => Ok(r.into()),
            ServerResult::InputRequiredResult(r) => Ok(r.into()),
            _ => Err(ErrorData::internal_error("the server sent an unexpected answer", None)),
        }
    }

    pub async fn read_resource(&self, a: &Access, mut p: ReadResourceRequestParams, ctx: CallContext) -> Result<ReadResourceResponse, ErrorData> {
        let asked = p.uri.clone();
        let (server, uri) = a
            .view
            .resources
            .iter()
            .find(|r| r.0.uri == p.uri)
            .map(|r| (r.1.clone(), r.2.clone()))
            .or_else(|| a.view.templates.iter().find(|t| template_matches(&t.0.uri_template, &p.uri)).map(|t| (t.1.clone(), p.uri.clone())))
            .ok_or_else(|| ErrorData::resource_not_found(format!("unknown resource: {asked}"), None))?;
        p.uri = uri.clone();
        p.meta = None;
        match self.forward(a, &server, "resources/read", uri, ClientRequest::ReadResourceRequest(ReadResourceRequest::new(p)), ctx).await? {
            ServerResult::ReadResourceResult(r) => Ok(r.into()),
            ServerResult::InputRequiredResult(r) => Ok(r.into()),
            _ => Err(ErrorData::internal_error("the server sent an unexpected answer", None)),
        }
    }

    pub async fn complete(&self, a: &Access, mut p: CompleteRequestParams, ctx: CallContext) -> Result<CompleteResult, ErrorData> {
        let server = match &mut p.r#ref {
            Reference::Prompt(r) => {
                let found = a.view.prompts.iter().find(|x| x.0.name == r.name).ok_or_else(|| ErrorData::invalid_params("unknown prompt", None))?;
                r.name = found.2.clone();
                found.1.clone()
            }
            Reference::Resource(r) => a
                .view
                .templates
                .iter()
                .find(|t| t.0.uri_template == r.uri)
                .ok_or_else(|| ErrorData::invalid_params("unknown resource template", None))?
                .1
                .clone(),
            _ => return Err(ErrorData::invalid_params("unknown reference", None)),
        };
        p.meta = None;
        match self.forward(a, &server, "completion/complete", String::new(), ClientRequest::CompleteRequest(CompleteRequest::new(p)), ctx).await? {
            ServerResult::CompleteResult(r) => Ok(r),
            _ => Err(ErrorData::internal_error("the server sent an unexpected answer", None)),
        }
    }

    /// Frees what a client session held.
    pub fn end_session(&self, id: &str) {
        if self.sessions.remove(id).is_some() {
            let _ = self.shared.events.send(Event::Sessions);
        }
        for e in self.table.load().servers.values().filter(|e| e.up.def.config.isolation == config::Isolation::Session) {
            let (up, id) = (e.up.clone(), id.to_string());
            tokio::spawn(async move { up.close_session(&id).await });
        }
    }
}

struct Permits {
    _held: Vec<tokio::sync::OwnedSemaphorePermit>,
}
struct InFlight<'a>(&'a Metrics);
impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        self.0.in_flight.fetch_sub(1, Ordering::Relaxed);
    }
}

pub struct CallContext {
    pub ct: CancellationToken,
    pub session: Option<String>,
    pub client: Option<String>,
    pub progress: Option<ProgressSink>,
}

/// Whether a URI could come from a template: the literal parts appear in order.
fn template_matches(template: &str, uri: &str) -> bool {
    let mut parts = Vec::new();
    let mut rest = template;
    while let Some(i) = rest.find('{') {
        parts.push(&rest[..i]);
        let Some(e) = rest[i..].find('}') else { return false };
        rest = &rest[i + e + 1..];
    }
    parts.push(rest);
    if parts.len() == 1 {
        return template == uri;
    }
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    let Some(mut mid) = uri.strip_prefix(first).and_then(|u| u.strip_suffix(last)) else { return false };
    for p in &parts[1..parts.len() - 1] {
        match mid.find(p) {
            Some(i) => mid = &mid[i + p.len()..],
            None => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_valid_and_distinct() {
        assert_eq!(exposed_name("gh", "list_issues"), "gh__list_issues");
        assert_eq!(exposed_name("", "a"), "a");
        let (a, b) = (exposed_name("s", &"x".repeat(80)), exposed_name("s", &("x".repeat(80) + "y")));
        assert!(a.len() <= 64 && b.len() <= 64 && a != b);
        assert_ne!(exposed_name("s", "a.b"), exposed_name("s", "a/b"));
    }

    #[test]
    fn templates() {
        assert!(template_matches("file:///{path}", "file:///a/b"));
        assert!(template_matches("db://{t}/rows/{id}", "db://users/rows/4"));
        assert!(!template_matches("db://{t}/rows/{id}", "db://users/4"));
        assert!(!template_matches("db://x", "db://y"));
    }
}
