//! Commands that run in the background. The hub keeps their last output in memory; they end with the hub.
use super::{Ctx, Fail, Manager, conn, posix::Ready, powershell::Command};
use crate::{crypto, logs::redact, settings::now_ms};
use dashmap::DashMap;
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Running,
    Done,
    Failed,
    Cancelled,
    TimedOut,
}

pub struct Job {
    pub id: String,
    pub manager: Manager,
    pub target_id: String,
    pub target: String,
    pub client_id: String,
    pub client: String,
    pub user_id: String,
    pub user: String,
    pub label: String,
    pub started_at: i64,
    ct: CancellationToken,
    run: Mutex<Running>,
    done: tokio::sync::watch::Sender<bool>,
}
struct Running {
    state: State,
    ended_at: Option<i64>,
    exit: Option<i32>,
    error: Option<String>,
    /// Output so far. Older bytes are dropped; `from` counts them.
    text: Vec<u8>,
    from: u64,
}

#[derive(Default)]
pub struct Jobs(DashMap<String, Arc<Job>>);

const KEEP: usize = 100;

impl Job {
    fn push(&self, data: &[u8], max: usize) {
        let mut r = self.run.lock().unwrap();
        r.text.extend_from_slice(data);
        if r.text.len() > max {
            // Dropping a quarter at once keeps this cheap.
            let cut = (r.text.len() - max + max / 4).min(r.text.len());
            r.text.drain(..cut);
            r.from += cut as u64;
        }
    }
    pub fn view(&self) -> Value {
        let r = self.run.lock().unwrap();
        json!({
            "job_id": self.id, "manager": self.manager, "target_id": self.target_id, "target": self.target, "client": self.client, "user": self.user, "label": self.label, "state": r.state,
            "started_at": self.started_at, "ended_at": r.ended_at, "exit_code": r.exit, "error": r.error, "output_bytes": r.from + r.text.len() as u64,
        })
    }
    /// Output after a position, at most `max` bytes.
    pub fn output(&self, cursor: u64, max: usize) -> Value {
        let r = self.run.lock().unwrap();
        let start = (cursor.max(r.from) - r.from).min(r.text.len() as u64) as usize;
        let mut end = (start + max).min(r.text.len());
        if let Err(e) = std::str::from_utf8(&r.text[start..end])
            && e.error_len().is_none()
            && start + e.valid_up_to() > start
        {
            end = start + e.valid_up_to();
        }
        json!({
            "job_id": self.id, "state": r.state, "exit_code": r.exit, "error": r.error, "output": redact(&String::from_utf8_lossy(&r.text[start..end])),
            "cursor": r.from + end as u64, "skipped": r.from.saturating_sub(cursor), "more": end < r.text.len(),
        })
    }
    fn finish(&self, state: State, exit: Option<i32>, error: Option<String>) {
        let mut r = self.run.lock().unwrap();
        (r.state, r.exit, r.error, r.ended_at) = (state, exit, error, Some(now_ms()));
        drop(r);
        self.done.send_replace(true);
    }
    pub fn running(&self) -> bool {
        self.run.lock().unwrap().state == State::Running
    }
    pub fn cancel(&self) {
        self.ct.cancel();
    }
}

impl Jobs {
    pub fn get(&self, id: &str) -> Option<Arc<Job>> {
        self.0.get(id).map(|j| j.clone())
    }
    pub fn all(&self) -> Vec<Arc<Job>> {
        let mut v: Vec<_> = self.0.iter().map(|j| j.clone()).collect();
        v.sort_by_key(|j| std::cmp::Reverse(j.started_at));
        v
    }
    pub fn active(&self, target: &str) -> usize {
        self.0.iter().filter(|j| j.target_id == target && j.running()).count()
    }
    /// Forgets finished jobs after an hour, or earlier when there are many.
    pub fn prune(&self) {
        let old = now_ms() - 3_600_000;
        self.0.retain(|_, j| j.run.lock().unwrap().ended_at.is_none_or(|t| t > old));
        let mut done: Vec<_> = self.all().into_iter().filter(|j| !j.running()).collect();
        while done.len() > KEEP {
            if let Some(j) = done.pop() {
                self.0.remove(&j.id);
            }
        }
    }
    pub fn cancel_target(&self, target: &str) {
        self.0.iter().filter(|j| j.target_id == target).for_each(|j| j.cancel());
    }
}

pub enum What {
    Posix(Ready),
    PowerShell { code: String, args: Value, dir: String },
}

/// Starts a job. It keeps running after the request that started it.
pub fn start(ctx: &Ctx<'_>, what: What, timeout: Duration, label: &str) -> Result<Arc<Job>, Fail> {
    let (n, h) = (ctx.n.clone(), ctx.h.clone());
    n.jobs.prune();
    let permit = h
        .jobs
        .clone()
        .try_acquire_owned()
        .map_err(|_| Fail::new("busy", "Too many background jobs are running on this server. Wait for one, or cancel it."))?;
    let t = h.target.load_full();
    // Ends with the switch for AI apps, when one of them started it.
    let pass = n.gate.pass(ctx.caller, &t.id)?;
    let job = Arc::new(Job {
        id: crypto::new_id(),
        manager: t.manager,
        target_id: t.id.clone(),
        target: t.name.clone(),
        client_id: ctx.caller.client_id.clone(),
        client: ctx.caller.client.clone(),
        user_id: ctx.caller.user_id.clone(),
        user: ctx.caller.user.clone(),
        label: redact(&label.chars().take(200).collect::<String>()),
        started_at: now_ms(),
        ct: pass.token(),
        run: Mutex::new(Running { state: State::Running, ended_at: None, exit: None, error: None, text: vec![], from: 0 }),
        done: tokio::sync::watch::channel(false).0,
    });
    n.jobs.0.insert(job.id.clone(), job.clone());
    let max = n.settings.load().native.max_output_kb as usize * 1024;
    let j = job.clone();
    let who = format!("job:{}", job.id);
    tokio::spawn(async move {
        let _permit = permit;
        let _busy = h.begin();
        let work = async {
            let push = |_: bool, d: &[u8]| j.push(d, max);
            match what {
                What::Posix(r) => {
                    let c = n.channel(&h).await?;
                    conn::run(c, conn::Run { command: r.command, gate: r.gate, stdin: r.stdin, hold_stdin: r.hold, timeout, ct: &j.ct }, push).await
                }
                What::PowerShell { code, args, dir } => {
                    // The hub drops old output itself, so the session does not have to stop sending.
                    let c = Command { code: &code, args, dir: &dir, json: false, timeout, limit: 1 << 30 };
                    n.ps_user(&h, &who, c, &j.ct, push).await
                }
            }
        };
        let r = tokio::select! {
            r = work => r,
            () = h.closed.cancelled() => Err(Fail::new("closed", "The server was changed or turned off while the job was running.")),
            () = n.stop.cancelled() => Err(Fail::new("closed", "The hub stopped.")),
        };
        match r {
            Ok(o) if o.timed_out => j.finish(State::TimedOut, None, Some("The time limit was reached and the job was stopped.".into())),
            Ok(o) => j.finish(if o.exit == Some(0) { State::Done } else { State::Failed }, o.exit, o.signal.map(|s| format!("stopped by signal {s}"))),
            Err(f) if f.code == "cancelled" => j.finish(State::Cancelled, None, pass.is_closed().then(|| "AI access to this device was turned off.".into())),
            Err(f) => j.finish(State::Failed, None, Some(f.message)),
        }
        // A job's session belongs to it alone.
        h.shells.forget(&who);
        n.changed();
    });
    ctx.n.changed();
    Ok(job)
}

/// Starts a job and gives it a moment, so that short ones answer with their result.
async fn brief(ctx: &Ctx<'_>, job: Arc<Job>) -> Result<Value, Fail> {
    let mut done = job.done.subscribe();
    let wait = ctx.timeout.min(Duration::from_secs(20));
    let _ = tokio::time::timeout(wait, done.wait_for(|d| *d)).await;
    let mut v = job.output(0, 16 << 10);
    v["note"] = json!(if job.running() { "Still running. Ask for the job's output with its id." } else { "Finished." });
    Ok(v)
}
pub async fn short(ctx: &Ctx<'_>, code: &str, args: Value, label: &str) -> Result<Value, Fail> {
    let job = start(ctx, What::PowerShell { code: code.into(), args, dir: String::new() }, Duration::from_secs(7200), label)?;
    brief(ctx, job).await
}
pub async fn short_posix(ctx: &Ctx<'_>, r: Ready, timeout: Duration, label: &str) -> Result<Value, Fail> {
    let job = start(ctx, What::Posix(r), timeout, label)?;
    brief(ctx, job).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job() -> Job {
        Job {
            id: "j".into(),
            manager: Manager::Ssh,
            target_id: "t".into(),
            target: "t".into(),
            client_id: "c".into(),
            client: "c".into(),
            user_id: "u".into(),
            user: "u".into(),
            label: String::new(),
            started_at: 0,
            ct: CancellationToken::new(),
            run: Mutex::new(Running { state: State::Running, ended_at: None, exit: None, error: None, text: vec![], from: 0 }),
            done: tokio::sync::watch::channel(false).0,
        }
    }

    #[test]
    fn output_can_be_followed_and_stays_small() {
        let j = job();
        j.push("añb".as_bytes(), 1000);
        // Never cuts a character in half.
        let v = j.output(0, 2);
        assert_eq!((v["output"].as_str(), v["cursor"].as_u64(), v["more"].as_bool()), (Some("a"), Some(1), Some(true)));
        assert_eq!(j.output(1, 100)["output"], "ñb");
        for _ in 0..100 {
            j.push(&[b'x'; 100], 1000);
        }
        let v = j.output(0, 1 << 20);
        assert!(v["output"].as_str().unwrap().len() <= 1000);
        assert_eq!(v["cursor"].as_u64(), Some(10_004));
        assert!(v["skipped"].as_u64().unwrap() > 8000);
        j.finish(State::Done, Some(0), None);
        assert!(!j.running());
    }
}
