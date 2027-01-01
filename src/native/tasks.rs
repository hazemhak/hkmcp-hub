//! Long work that outlives a request: installations, transfers and backups. Its history is kept in the database.
use super::{Caller, Fail, From, Native, conn::Host};
use crate::{crypto, error::anyhow_lite::Result as Any, settings::now_ms};
use dashmap::DashMap;
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio_util::sync::CancellationToken;

#[derive(Default)]
pub struct Tasks(DashMap<String, Arc<Task>>);

pub struct Task {
    pub id: String,
    pub kind: &'static str,
    title: String,
    pub targets: Vec<String>,
    mcp: bool,
    pub ct: CancellationToken,
    live: Mutex<Live>,
}
#[derive(Default)]
struct Live {
    step: String,
    percent: i64,
    steps: Vec<Value>,
    saved: i64,
}

/// What the work uses to say how far it is.
#[derive(Clone)]
pub struct Progress {
    pub n: Arc<Native>,
    pub task: Arc<Task>,
}
impl Progress {
    /// A new step begins. Every device is checked again first, because the one before may have taken hours.
    pub async fn step(&self, text: &str, percent: i64) -> Result<(), Fail> {
        self.check()?;
        {
            let mut l = self.task.live.lock().unwrap();
            l.step = text.into();
            l.percent = percent;
            l.steps.push(json!({"at": now_ms(), "text": text}));
            l.saved = now_ms();
        }
        self.save().await;
        Ok(())
    }
    pub fn check(&self) -> Result<(), Fail> {
        if self.task.mcp && self.task.targets.iter().any(|t| !self.n.gate.is_open(t)) {
            return Err(crate::devices::refused());
        }
        if self.task.ct.is_cancelled() {
            return Err(Fail::new("cancelled", "The work was cancelled."));
        }
        Ok(())
    }
    pub fn percent(&self, p: i64) {
        let save = {
            let mut l = self.task.live.lock().unwrap();
            l.percent = p.clamp(0, 100);
            let due = now_ms() - l.saved > 3000;
            if due {
                l.saved = now_ms();
            }
            due
        };
        if save {
            let me = self.clone();
            tokio::spawn(async move { me.save().await });
        }
    }
    /// Keeps something for the time after a restart, such as the machine that was made.
    pub async fn remember(&self, k: &str, v: Value) {
        let r = sqlx::query("UPDATE native_tasks SET input=json_set(input,'$.'||?,json(?)) WHERE id=?")
            .bind(k)
            .bind(v.to_string())
            .bind(&self.task.id)
            .execute(&self.n.db)
            .await;
        if let Err(e) = r {
            tracing::error!(target: "native", "task: {e}");
        }
    }
    async fn save(&self) {
        let (step, percent, steps) = {
            let l = self.task.live.lock().unwrap();
            (l.step.clone(), l.percent, json!(l.steps).to_string())
        };
        let r = sqlx::query("UPDATE native_tasks SET step=?,percent=?,steps=? WHERE id=? AND state='running'")
            .bind(step)
            .bind(percent)
            .bind(steps)
            .bind(&self.task.id)
            .execute(&self.n.db)
            .await;
        if let Err(e) = r {
            tracing::error!(target: "native", "task: {e}");
        }
        self.n.changed();
    }
    /// Follows a transfer until it ends, and shows it between two percentages.
    pub fn follow(&self, m: super::transfer::Meter, size: u64, from: i64, to: i64) -> tokio_util::task::AbortOnDropHandle<()> {
        let me = self.clone();
        tokio_util::task::AbortOnDropHandle::new(tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                me.percent(from + (m.done() as f64 / size.max(1) as f64 * (to - from) as f64) as i64);
            }
        }))
    }
}

impl Tasks {
    pub fn cancel(&self, id: &str) -> bool {
        self.0.get(id).map(|t| t.ct.cancel()).is_some()
    }
    pub fn cancel_target(&self, target: &str) {
        self.0.iter().filter(|t| t.targets.iter().any(|x| x == target)).for_each(|t| t.ct.cancel());
    }
    pub fn running(&self, target: &str) -> usize {
        self.0.iter().filter(|t| t.targets.iter().any(|x| x == target)).count()
    }
}

/// What starts a piece of work.
pub struct Plan<'a> {
    pub kind: &'static str,
    pub title: String,
    pub hosts: &'a [Arc<Host>],
    /// What was asked for, without secrets.
    pub input: Value,
}

impl Native {
    /// Starts work and returns at once. It ends early when it is cancelled, or when one of its devices is closed for the
    /// AI app that started it.
    pub async fn begin<F, Fut>(self: &Arc<Self>, who: &Caller, plan: Plan<'_>, work: F) -> Result<Value, Fail>
    where
        F: FnOnce(Progress) -> Fut + Send + 'static,
        Fut: Future<Output = Result<Value, Fail>> + Send,
    {
        let targets: Vec<String> = plan.hosts.iter().map(|h| h.target.load().id.clone()).collect();
        for t in &targets {
            self.gate.pass(who, t)?;
        }
        if self.tasks.0.iter().any(|t| t.kind == plan.kind && t.title == plan.title && t.targets == targets) {
            return Err(Fail::new("busy", format!("This is running already: {}", plan.title)));
        }
        if self.tasks.0.len() >= 32 {
            return Err(Fail::new("busy", "Too much background work is running. Wait for some of it, or cancel it."));
        }
        let task = Arc::new(Task {
            id: crypto::new_id(),
            kind: plan.kind,
            title: plan.title,
            targets,
            mcp: who.from == From::Mcp,
            ct: self.stop.child_token(),
            live: Default::default(),
        });
        sqlx::query("INSERT INTO native_tasks(id,kind,title,targets,user_id,user,client_id,client,mcp,input,created_at) VALUES(?,?,?,?,?,?,?,?,?,?,?)")
            .bind(&task.id)
            .bind(task.kind)
            .bind(&task.title)
            .bind(json!(task.targets).to_string())
            .bind(&who.user_id)
            .bind(&who.user)
            .bind(&who.client_id)
            .bind(&who.client)
            .bind(task.mcp)
            .bind(plan.input.to_string())
            .bind(now_ms())
            .execute(&self.db)
            .await
            .map_err(Fail::internal)?;
        let id = task.id.clone();
        self.carry_on(task, work);
        Ok(json!({"job_id": id, "state": "running", "note": "It runs in the background. Ask for its status with this id."}))
    }
    fn carry_on<F, Fut>(self: &Arc<Self>, task: Arc<Task>, work: F)
    where
        F: FnOnce(Progress) -> Fut + Send + 'static,
        Fut: Future<Output = Result<Value, Fail>> + Send,
    {
        self.tasks.0.insert(task.id.clone(), task.clone());
        let p = Progress { n: self.clone(), task: task.clone() };
        tokio::spawn(async move {
            let n = p.n.clone();
            // The switch of any device that takes part ends the work.
            let watch = {
                let (n, task) = (n.clone(), task.clone());
                tokio_util::task::AbortOnDropHandle::new(tokio::spawn(async move {
                    let passes: Vec<_> = task.targets.iter().map(|t| n.gate.check(task.mcp, t)).collect();
                    if passes.iter().all(Result::is_ok) {
                        futures::future::select_all(passes.iter().flatten().map(|p| Box::pin(p.closed()))).await;
                    }
                    task.ct.cancel();
                }))
            };
            let watch = if task.targets.is_empty() { None } else { Some(watch) };
            let r = work(p.clone()).await;
            drop(watch);
            let off = p.check().is_err_and(|f| f.code == "access_off");
            let stopping = n.stop.is_cancelled();
            let (state, result, error) = match r {
                Ok(v) => ("done", Some(v.to_string()), None),
                // The hub is going down. The next start decides what can go on.
                Err(_) if stopping => ("running", None, None),
                Err(_) if off => ("cancelled", None, Some("AI access to one of the devices was turned off.".to_string())),
                Err(f) if f.code == "cancelled" || task.ct.is_cancelled() => ("cancelled", f.data.map(|d| d.to_string()), None),
                Err(f) => ("failed", f.data.as_ref().map(Value::to_string), Some(crate::logs::redact(&f.message))),
            };
            if !stopping {
                p.save().await;
                let r =
                    sqlx::query("UPDATE native_tasks SET state=?,percent=CASE WHEN ?='done' THEN 100 ELSE percent END,result=?,error=?,ended_at=? WHERE id=?")
                        .bind(state)
                        .bind(state)
                        .bind(result)
                        .bind(&error)
                        .bind(now_ms())
                        .bind(&task.id)
                        .execute(&n.db)
                        .await;
                if let Err(e) = r {
                    tracing::error!(target: "native", "task: {e}");
                }
                if let Some(e) = error {
                    tracing::warn!(target: "native", "{}: {e}", task.title);
                }
            }
            n.tasks.0.remove(&task.id);
            n.changed();
        });
    }

    /// Looks at what ran when the hub stopped. Installations go on, because the machine did too; the rest is over.
    pub async fn recover_tasks(self: &Arc<Self>) -> Any<()> {
        type Row = (String, String, String, String, bool, String, String);
        let rows: Vec<Row> = sqlx::query_as("SELECT id,kind,title,targets,mcp,input,steps FROM native_tasks WHERE state='running'").fetch_all(&self.db).await?;
        for (id, kind, title, targets, mcp, input, steps) in rows {
            let targets: Vec<String> = serde_json::from_str(&targets).unwrap_or_default();
            let input: Value = serde_json::from_str(&input).unwrap_or_default();
            if self.tasks.0.contains_key(&id) {
                continue;
            }
            if kind == "esxi_deployment" && input["installing"].is_object() {
                let live = Live { steps: serde_json::from_str(&steps).unwrap_or_default(), ..Default::default() };
                let task = Arc::new(Task { id, kind: "esxi_deployment", title, targets, mcp, ct: self.stop.child_token(), live: Mutex::new(live) });
                self.carry_on(task, move |p| super::esxi::recover(p, input));
                continue;
            }
            sqlx::query("UPDATE native_tasks SET state='interrupted',error='The hub was stopped while this ran.',ended_at=? WHERE id=?")
                .bind(now_ms())
                .bind(&id)
                .execute(&self.db)
                .await?;
        }
        Ok(())
    }

    /// One piece of work, or all of some kinds. An app only sees what it started, and only while every device is open to it.
    pub async fn show_tasks(&self, who: &Caller, kinds: &str, id: &str, target: &str) -> Result<Value, Fail> {
        type Row =
            (String, String, String, String, String, String, String, bool, String, String, i64, String, Option<String>, Option<String>, i64, Option<i64>);
        let rows: Vec<Row> = sqlx::query_as(
            "SELECT id,kind,title,targets,user_id,client_id,client,mcp,state,step,percent,steps,result,error,created_at,ended_at FROM native_tasks
             WHERE kind LIKE ? AND (?='' OR id=?) AND (?='' OR targets LIKE '%\"'||?||'\"%') ORDER BY created_at DESC LIMIT 100",
        )
        .bind(format!("{kinds}%"))
        .bind(id)
        .bind(id)
        .bind(target)
        .bind(target)
        .fetch_all(&self.db)
        .await
        .map_err(Fail::internal)?;
        let mut out = vec![];
        for (tid, kind, title, targets, user_id, client_id, client, _, state, step, percent, steps, result, error, created, ended) in rows {
            let targets: Vec<String> = serde_json::from_str(&targets).unwrap_or_default();
            let mine = user_id == who.user_id && client_id == who.client_id;
            let seen = match who.from {
                From::Mcp => mine && targets.iter().all(|t| self.visible(who, t)),
                From::Admin => true,
                _ => mine,
            };
            if !seen {
                continue;
            }
            let live = self.tasks.0.get(&tid).map(|t| t.live.lock().unwrap().percent);
            let names: Vec<String> = targets.iter().filter_map(|t| self.host(t).map(|h| h.target.load().name.clone())).collect();
            let mut v = json!({"job_id": tid, "kind": kind, "title": title, "state": state, "step": step, "percent": live.unwrap_or(percent), "error": error, "devices": names, "client": client, "started_at": created, "ended_at": ended});
            if !id.is_empty() {
                v["steps"] = serde_json::from_str(&steps).unwrap_or_default();
                v["report"] = result.and_then(|r| serde_json::from_str(&r).ok()).unwrap_or_default();
            }
            out.push(v);
        }
        if id.is_empty() {
            return Ok(json!({"jobs": out}));
        }
        out.pop().ok_or_else(|| Fail::new("not_found", "There is no such job."))
    }
    pub async fn cancel_task(&self, who: &Caller, kinds: &str, id: &str) -> Result<Value, Fail> {
        let t = self.show_tasks(who, kinds, id, "").await?;
        if t["state"] != "running" {
            return Err(Fail::new("wrong_state", format!("This work is {} already.", t["state"].as_str().unwrap_or(""))));
        }
        Ok(json!({"job_id": id, "cancelling": self.tasks.cancel(id)}))
    }
}
