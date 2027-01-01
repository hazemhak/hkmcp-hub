//! The Computer Use Manager: Windows computers that AI apps and people control through the hub.
//!
//! A small agent runs on each computer and keeps one connection open to the hub. It gets whole lists of actions and
//! runs them by itself, so an app needs one call where it would otherwise need one for every click.
pub mod downloads;
pub mod link;
pub mod rules;
pub mod tools;
pub mod unlock;
pub mod workflows;

use crate::{
    crypto,
    error::anyhow_lite::Result,
    gateway::{Event, upstream::ProgressSink},
    logs::redact,
    native::{Caller, Fail, From, Line, Native, approvals::Ask},
    settings::{Settings, now_ms},
};
use arc_swap::ArcSwap;
use dashmap::DashMap;
use hkcua_protocol::{Action, Info, Look, Mode, Outcome, Request, Shot, Status, ToAgent};
use link::{Answer, Link};
use rmcp::model::{CallToolResult, ContentBlock, JsonObject};
use rules::Rules;
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::SqlitePool;
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

/// The row in `servers` that stands for this manager.
pub const SERVER_ID: &str = "native-computer";
/// How many measurements of each computer are kept.
const KEPT: usize = 500;

#[derive(Debug, Clone, Serialize)]
pub struct Computer {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    /// Whether AI apps may know about it and use it.
    pub mcp_enabled: bool,
    /// Its access was taken away. It has to be paired again.
    pub revoked: bool,
    pub rules: Rules,
    pub info: Info,
    pub created_by: String,
    pub created_at: i64,
    pub last_seen_at: Option<i64>,
}
#[derive(sqlx::FromRow)]
struct Row {
    id: String,
    name: String,
    enabled: bool,
    mcp_enabled: bool,
    token_hash: Option<String>,
    rules: String,
    info: String,
    created_by: String,
    created_at: i64,
    last_seen_at: Option<i64>,
}
impl std::convert::From<Row> for Computer {
    fn from(r: Row) -> Self {
        Self {
            revoked: r.token_hash.is_none(),
            rules: serde_json::from_str(&r.rules).unwrap_or_default(),
            info: serde_json::from_str(&r.info).unwrap_or_default(),
            id: r.id,
            name: r.name,
            enabled: r.enabled,
            mcp_enabled: r.mcp_enabled,
            created_by: r.created_by,
            created_at: r.created_at,
            last_seen_at: r.last_seen_at,
        }
    }
}
const COLUMNS: &str = "SELECT id,name,enabled,mcp_enabled,token_hash,rules,info,created_by,created_at,last_seen_at FROM computers";

struct Code {
    by: String,
    until: i64,
}

/// One finished request, for the Performance page.
#[derive(Debug, Clone, Serialize)]
pub struct Measure {
    pub at: i64,
    pub what: String,
    /// As the hub saw it, with the network and the wait for the computer.
    pub hub_us: u64,
    pub times: hkcua_protocol::Times,
}

pub struct Computers {
    pub db: SqlitePool,
    pub settings: Arc<ArcSwap<Settings>>,
    native: Arc<Native>,
    events: broadcast::Sender<Event>,
    on: AtomicBool,
    links: DashMap<String, Arc<Link>>,
    /// The connections of the services that sign people in, by the id of their computer.
    services: DashMap<String, Arc<Link>>,
    /// By the hash of the code.
    codes: Mutex<HashMap<String, Code>>,
    measures: DashMap<String, VecDeque<Measure>>,
    pub stop: CancellationToken,
}

impl Computers {
    pub fn new(native: Arc<Native>, settings: Arc<ArcSwap<Settings>>, events: broadcast::Sender<Event>) -> Arc<Self> {
        Arc::new(Self {
            db: native.db.clone(),
            settings,
            native,
            events,
            on: AtomicBool::new(false),
            links: DashMap::new(),
            services: DashMap::new(),
            codes: Mutex::default(),
            measures: DashMap::new(),
            stop: CancellationToken::new(),
        })
    }
    pub fn changed(&self) {
        let _ = self.events.send(Event::Computers);
    }
    pub fn on(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }
    pub fn set_on(&self, on: bool) {
        if self.on.swap(on, Ordering::Relaxed) && !on {
            self.links.iter().chain(self.services.iter()).for_each(|l| l.closed.cancel());
        }
    }
    pub fn shutdown(&self) {
        self.stop.cancel();
    }

    // ---- computers ----

    pub async fn all(&self) -> Result<Vec<Computer>> {
        let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!("{COLUMNS} ORDER BY name COLLATE NOCASE"))).fetch_all(&self.db).await?;
        Ok(rows.into_iter().map(Computer::from).collect())
    }
    pub async fn get(&self, id: &str) -> Result<Option<Computer>> {
        let r: Option<Row> = sqlx::query_as(sqlx::AssertSqlSafe(format!("{COLUMNS} WHERE id=?"))).bind(id).fetch_optional(&self.db).await?;
        Ok(r.map(Computer::from))
    }
    /// Tells the gate which computers AI apps may use.
    pub async fn sync_access(&self) -> Result<()> {
        let open: Vec<String> = if self.on() {
            sqlx::query_scalar("SELECT id FROM computers WHERE enabled=1 AND mcp_enabled=1 AND token_hash IS NOT NULL").fetch_all(&self.db).await?
        } else {
            vec![]
        };
        self.native.gate.sync("computer", &open.into_iter().collect());
        Ok(())
    }
    /// By its id or its exact name. One that is closed for AI apps does not exist for them.
    async fn find(&self, who: &Caller, asked: &str) -> Result<Computer, Fail> {
        let r: Option<Row> =
            sqlx::query_as(sqlx::AssertSqlSafe(format!("{COLUMNS} WHERE enabled=1 AND (mcp_enabled=1 OR ?) AND (id=? OR name=?) ORDER BY id=? DESC LIMIT 1")))
                .bind(who.from != From::Mcp)
                .bind(asked)
                .bind(asked)
                .bind(asked)
                .fetch_optional(&self.db)
                .await
                .map_err(Fail::internal)?;
        r.map(Computer::from).ok_or_else(|| Fail::new("not_found", format!("There is no computer \"{asked}\", or it is turned off. Use computer_list.")))
    }
    pub fn link(&self, id: &str) -> Option<Arc<Link>> {
        self.links.get(id).map(|l| l.clone())
    }
    /// The service of a computer, which is there before anybody signs in.
    pub fn service(&self, id: &str) -> Option<Arc<Link>> {
        self.services.get(id).map(|l| l.clone())
    }
    /// The accounts that may be signed in from here now.
    fn accounts(&self, c: &Computer) -> Vec<String> {
        let s = self.service(&c.id).filter(|_| c.rules.permissions.unlock);
        s.map(|s| s.info.load().accounts.iter().filter(|a| !a.refused).map(|a| a.name.clone()).collect()).unwrap_or_default()
    }
    fn online(&self, c: &Computer) -> Result<Arc<Link>, Fail> {
        self.link(&c.id).ok_or_else(|| {
            let (there, names) = (self.service(&c.id).is_some(), self.accounts(c));
            match there {
                true if names.is_empty() => Fail::new("signed_out", format!("Nobody is signed in on {}. A person has to sign in there.", c.name)),
                true => Fail::new(
                    "signed_out",
                    format!("Nobody is signed in on {}. computer_control with the action sign_in and an account does it: {}", c.name, names.join(", ")),
                ),
                false => Fail::new("offline", format!("{} is not connected. The computer is off, asleep or signed out, or its agent does not run.", c.name)),
            }
        })
    }
    /// What an app needs to know about a computer.
    fn brief(&self, c: &Computer) -> Value {
        let mut v = match self.link(&c.id) {
            Some(l) => l.brief(c),
            None if self.service(&c.id).is_some() => json!({"id": c.id, "name": c.name, "online": false, "state": "signed_out"}),
            None => json!({"id": c.id, "name": c.name, "online": false}),
        };
        let names = self.accounts(c);
        if !names.is_empty() {
            v["can_sign_in"] = json!(names);
        }
        v
    }

    /// Changes a computer and tells its agent.
    pub async fn change(&self, id: &str, name: Option<&str>, enabled: Option<bool>, rules: Option<&Rules>) -> Result<(), sqlx::Error> {
        sqlx::query("UPDATE computers SET name=coalesce(?,name),enabled=coalesce(?,enabled),rules=coalesce(?,rules) WHERE id=?")
            .bind(name)
            .bind(enabled)
            .bind(rules.map(|r| json!(r).to_string()))
            .bind(id)
            .execute(&self.db)
            .await?;
        if let Some(s) = self.service(id).filter(|_| enabled == Some(false)) {
            s.closed.cancel();
        }
        if let Some(l) = self.link(id) {
            if enabled == Some(false) {
                l.closed.cancel();
            } else if let Some(r) = rules {
                l.send(ToAgent::Policy { policy: r.policy() });
            }
        }
        self.changed();
        Ok(())
    }
    /// Takes the access away. The agent forgets its token, and an old copy of it is worth nothing.
    pub async fn revoke(&self, id: &str, delete: bool) -> Result<bool> {
        let q = if delete { "DELETE FROM computers WHERE id=?" } else { "UPDATE computers SET token_hash=NULL WHERE id=?" };
        self.native.gate.close(id);
        let r = sqlx::query(q).bind(id).execute(&self.db).await?;
        // The service then deletes the passwords too.
        for l in [self.link(id), self.service(id)].into_iter().flatten() {
            l.revoke();
        }
        if delete {
            self.measures.remove(id);
        }
        self.changed();
        Ok(r.rows_affected() == 1)
    }

    // ---- pairing ----

    /// A code for one new computer. Only its hash is kept.
    pub fn new_code(&self, by: &str) -> (String, i64) {
        // No letters or digits that look like others. 32 of them, so every one is equally likely.
        const LETTERS: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
        let code: String = crypto::random_bytes::<8>().iter().map(|b| LETTERS[usize::from(b % 32)] as char).collect();
        let until = now_ms() + i64::from(self.settings.load().computer.pairing_minutes) * 60_000;
        let mut all = self.codes.lock().unwrap();
        all.retain(|_, c| c.until > now_ms());
        all.insert(crypto::sha256_hex(&code), Code { by: by.into(), until });
        (format!("{}-{}", &code[..4], &code[4..]), until)
    }
    /// Uses a code up. Returns who made it.
    fn take_code(&self, code: &str) -> Option<String> {
        let code: String = code.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_uppercase()).collect();
        self.codes.lock().unwrap().remove(&crypto::sha256_hex(code)).filter(|c| c.until > now_ms()).map(|c| c.by)
    }
    /// Adds a computer that came with a valid code. Returns it with its new token.
    pub async fn pair(&self, code: &str, info: &Info) -> Result<Option<(Computer, String)>> {
        let Some(by) = self.take_code(code) else { return Ok(None) };
        let (id, token) = (crypto::new_id(), crypto::random_token());
        let wanted: String = info.name.trim().chars().filter(|c| !c.is_control()).take(60).collect();
        let wanted = if wanted.is_empty() { "Windows computer".to_string() } else { wanted };
        let mut name = wanted.clone();
        for n in 2.. {
            let r = sqlx::query("INSERT INTO computers(id,name,token_hash,created_by,created_at,info) VALUES(?,?,?,?,?,?)")
                .bind(&id)
                .bind(&name)
                .bind(crypto::sha256_hex(&token))
                .bind(&by)
                .bind(now_ms())
                .bind(json!(info).to_string())
                .execute(&self.db)
                .await;
            match r {
                Ok(_) => break,
                Err(sqlx::Error::Database(d)) if d.is_unique_violation() && n < 100 => name = format!("{wanted} {n}"),
                Err(e) => return Err(e.into()),
            }
        }
        let c = self.get(&id).await?;
        tracing::info!(target: "computers", "{name} was paired with a code of {by}");
        Ok(c.map(|c| (c, token)))
    }
    /// The computer that a token belongs to.
    pub async fn known(&self, id: &str, token: &str) -> Option<Computer> {
        let hash: Option<Option<String>> =
            sqlx::query_scalar("SELECT token_hash FROM computers WHERE id=? AND enabled=1").bind(id).fetch_optional(&self.db).await.ok()?;
        if !crypto::ct_eq(&hash??, &crypto::sha256_hex(token)) {
            return None;
        }
        self.get(id).await.ok()?
    }

    // ---- requests ----

    /// Writes a line into the history that the managers share.
    pub async fn note(&self, c: &Computer, who: &Caller, op: &str, params: &Value, took: Duration, approval: &str, error: Option<&str>) {
        let params = redact(&params.to_string());
        let line = Line {
            manager: "computer",
            target_id: Some(&c.id),
            target: &c.name,
            user: &who.user,
            client: &who.client,
            mcp: who.from == From::Mcp,
            op,
            params: if params.chars().count() > 2000 { params.chars().take(2000).collect::<String>() + "…" } else { params },
            took,
            exit: None,
            approval,
            ok: error.is_none(),
            error,
        };
        self.native.write_line(line).await;
        self.changed();
    }

    fn measure(&self, id: &str, what: &str, took: Duration, times: &hkcua_protocol::Times) {
        let mut m = self.measures.entry(id.to_string()).or_default();
        if m.len() >= KEPT {
            m.pop_front();
        }
        m.push_back(Measure { at: now_ms(), what: what.into(), hub_us: took.as_micros() as u64, times: times.clone() });
    }
    pub fn measures(&self, id: &str) -> Vec<Measure> {
        self.measures.get(id).map(|m| m.iter().cloned().collect()).unwrap_or_default()
    }

    /// Runs actions on a computer: checks them, asks for approval where needed, and writes the history.
    pub async fn execute(
        self: &Arc<Self>,
        who: &Caller,
        computer: &str,
        request: Request,
        op: &str,
        timeout: Option<Duration>,
        ct: &CancellationToken,
        progress: Option<ProgressSink>,
    ) -> Result<(String, Outcome), Fail> {
        let c = self.find(who, computer).await?;
        let pass = self.native.gate.pass(who, &c.id)?;
        let stop = ct.child_token();
        let started = Instant::now();
        let mut approval = String::new();
        let shown = rules::shown(&request);
        let r = pass.hold(&stop, self.run(who, &c, request, timeout, &stop, progress, &mut approval)).await;
        let error = match &r {
            Ok((_, o)) => o.error.clone().map(|e| redact(&e)),
            Err(f) => Some(redact(&format!("{}: {}", f.code, f.message))),
        };
        if matches!(&r, Err(f) if f.code == "approval_required") {
            approval = "waiting".into();
        }
        self.note(&c, who, op, &shown, started.elapsed(), &approval, error.as_deref()).await;
        r
    }

    async fn run(
        self: &Arc<Self>,
        who: &Caller,
        c: &Computer,
        request: Request,
        timeout: Option<Duration>,
        ct: &CancellationToken,
        progress: Option<ProgressSink>,
        approval: &mut String,
    ) -> Result<(String, Outcome), Fail> {
        request.check().map_err(Fail::invalid)?;
        let l = self.online(c)?;
        c.rules.permit(&l.info.load(), &request)?;
        if who.from == From::Mcp
            && let Some(risk) = c.rules.asks(&request)
        {
            let params = json!({"computer": c.name, "request": request});
            // The rules are part of it: an approval counts for the computer as it was then.
            let hash = crypto::sha256_hex(json!([c.id, request, c.rules, who.client_id, who.user_id]).to_string());
            let ask = Ask { manager: "computer", op: "computer_execute", target: c.name.clone(), risk, params: params.as_object().expect("an object"), hash };
            *approval = self.native.ask(who, ask, ct).await?;
        }
        let s = self.settings.load().computer.clone();
        let _turn = tokio::select! {
            t = tokio::time::timeout(Duration::from_secs(s.queue_secs), l.turn.lock()) => t.map_err(|_| Fail::new("busy", format!("{} is busy with another request. Try again shortly, or end it with computer_stop.", c.name)))?,
            () = ct.cancelled() => return Err(cancelled()),
        };
        l.usable(unlock::possible(c, &l.info.load()))?;
        let started = Instant::now();
        let limit = timeout.unwrap_or(Duration::from_secs(s.execute_timeout_secs)).min(Duration::from_secs(3600));
        let id = hex::encode(crypto::random_bytes::<5>());
        let a = l
            .ask(
                &id,
                ToAgent::Execute { id: id.clone(), request, timeout_ms: limit.as_millis() as u64, who: who.client.clone() },
                limit + Duration::from_secs(5),
                ct,
                progress,
            )
            .await?;
        let Answer::Done(o) = a else { return Err(unexpected()) };
        self.measure(&c.id, "execute", started.elapsed(), &o.times);
        Ok((id, *o))
    }

    pub async fn look(&self, who: &Caller, computer: &str, look: Look, ct: &CancellationToken) -> Result<Value, Fail> {
        let c = self.find(who, computer).await?;
        let pass = self.native.gate.pass(who, &c.id)?;
        let l = self.online(&c)?;
        if !c.rules.permissions.and(l.info.load().permissions).view {
            return Err(rules::not_allowed(&c.name, "looking at the screen"));
        }
        let id = crypto::new_id();
        let stop = ct.child_token();
        let r = pass.hold(&stop, l.ask(&id, ToAgent::State { id: id.clone(), look }, Duration::from_secs(20), &stop, None)).await?;
        match r {
            Answer::Look(v) => Ok(v),
            _ => Err(unexpected()),
        }
    }

    pub async fn screenshot(&self, who: &Caller, computer: &str, mut shot: Shot, ct: &CancellationToken) -> Result<hkcua_protocol::Image, Fail> {
        let c = self.find(who, computer).await?;
        let pass = self.native.gate.pass(who, &c.id)?;
        let stop = ct.child_token();
        let started = Instant::now();
        let work = async {
            let l = self.online(&c)?;
            if !c.rules.permissions.and(l.info.load().permissions).view {
                return Err(rules::not_allowed(&c.name, "looking at the screen"));
            }
            let s = self.settings.load().computer.clone();
            shot.max_side.get_or_insert(s.shot_side);
            shot.quality.get_or_insert(s.shot_quality);
            let id = crypto::new_id();
            match l.ask(&id, ToAgent::Screenshot { id: id.clone(), shot }, Duration::from_secs(20), &stop, None).await? {
                Answer::Picture(i) => Ok(*i),
                _ => Err(unexpected()),
            }
        };
        let r = pass.hold(&stop, work).await;
        let error = r.as_ref().err().map(|f: &Fail| format!("{}: {}", f.code, f.message));
        if let Ok(i) = &r {
            let times = hkcua_protocol::Times { total: i.capture_us + i.encode_us, capture: i.capture_us, encode: i.encode_us, ..Default::default() };
            self.measure(&c.id, "screenshot", started.elapsed(), &times);
        }
        self.note(&c, who, "computer_screenshot", &json!({}), started.elapsed(), "", error.as_deref()).await;
        r
    }

    /// Stops, pauses, resumes, locks, unlocks or signs in. `account` is for signing in. `person` is somebody in the dashboard: only they end an emergency stop.
    pub async fn control(&self, who: &Caller, computer: &str, action: &str, account: Option<&str>, ct: &CancellationToken) -> Result<Value, Fail> {
        let c = self.find(who, computer).await?;
        let pass = self.native.gate.pass(who, &c.id)?;
        if account.is_some() && action != "sign_in" {
            return Err(Fail::invalid("account is only for the action sign_in"));
        }
        if matches!(action, "lock" | "unlock" | "sign_in") {
            let stop = ct.child_token();
            return pass.hold(&stop, self.doors(who, &c, action, account, &stop)).await;
        }
        if action == "status" {
            return Ok(self.brief(&c));
        }
        let l = self.online(&c)?;
        let person = who.from == From::Admin;
        let mood = l.status.load().mood;
        match action {
            "pause" => l.send(ToAgent::Pause),
            "resume" if !person && mood == hkcua_protocol::Mood::Stopped => {
                return Err(Fail::new("stopped", "A person stopped this computer. Only a person can let the work go on, at the computer or in the dashboard."));
            }
            "resume" => l.send(ToAgent::Resume { person }),
            "stop" if person => {
                l.send(ToAgent::Stop);
                l.drop_all("stopped", "The work was stopped by a person.");
            }
            "stop" => l.cancel_all(),
            _ => return Err(Fail::invalid("action must be status, pause, resume, stop, lock, unlock or sign_in")),
        }
        self.note(&c, who, &format!("computer_{action}"), &json!({}), Duration::ZERO, "", None).await;
        Ok(json!({"ok": true}))
    }

    /// Ends the work on one computer, or on all.
    pub async fn stop_work(&self, who: &Caller, computer: Option<&str>, execution: Option<&str>) -> Result<Value, Fail> {
        if let (Some(id), Some(c)) = (execution, computer) {
            let c = self.find(who, c).await?;
            return Ok(json!({"cancelled": self.online(&c)?.cancel(id)}));
        }
        if let Some(c) = computer {
            self.control(who, c, "stop", None, &CancellationToken::new()).await?;
            return Ok(json!({"ok": true}));
        }
        let all: Vec<String> = self.links.iter().map(|l| l.key().clone()).collect();
        let mut stopped = 0;
        for id in &all {
            // One that left just now needs no stop, and one that is closed for this app is not its business.
            stopped += usize::from(self.control(who, id, "stop", None, &CancellationToken::new()).await.is_ok());
        }
        Ok(json!({"stopped": stopped}))
    }

    /// What an app sees of the computers.
    pub async fn list(&self, who: &Caller) -> Result<Vec<Value>> {
        Ok(self.all().await?.iter().filter(|c| c.enabled && !c.revoked && (c.mcp_enabled || who.from != From::Mcp)).map(|c| self.brief(c)).collect())
    }

    /// A tool call of an MCP client. Its permission to use the tool was checked before.
    pub async fn call(
        self: &Arc<Self>,
        who: &Caller,
        tool: &str,
        args: JsonObject,
        limit: Option<Duration>,
        ct: &CancellationToken,
        progress: Option<ProgressSink>,
    ) -> CallToolResult {
        match tools::run(self, who, tool, args, limit, ct, progress).await {
            Ok(blocks) => CallToolResult::success(blocks),
            Err(f) => CallToolResult::error(vec![ContentBlock::text(f.json().to_string())]),
        }
    }

    /// The actions of a saved workflow with its placeholders filled in.
    pub async fn workflow(&self, name: &str, values: &JsonObject) -> Result<Request, Fail> {
        let w =
            workflows::get(&self.db, name).await.map_err(Fail::internal)?.ok_or_else(|| Fail::new("not_found", format!("There is no workflow \"{name}\".")))?;
        let actions = workflows::fill(&w.actions, values)?;
        let r = tools::request(json!({"mode": Mode::Workflow, "actions": actions}))?;
        workflows::used(&self.db, &w.id).await.map_err(Fail::internal)?;
        Ok(r)
    }

    pub fn status(&self, id: &str) -> Option<Status> {
        self.link(id).map(|l| (**l.status.load()).clone())
    }
}

fn cancelled() -> Fail {
    Fail::new("cancelled", "The request was cancelled.")
}
fn unexpected() -> Fail {
    Fail::new("agent_error", "The agent sent an answer that does not fit. Is it the right version?")
}

/// Whether one of the actions is this one.
pub fn has(r: &Request, name: &str) -> bool {
    let mut found = false;
    r.walk(|a: &Action| found |= a.name() == name);
    found
}
