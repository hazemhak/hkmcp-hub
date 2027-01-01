//! Which devices AI apps may use. Every service that has devices asks here, and only an administrator in the dashboard
//! changes it: no tool does.
use crate::{
    error::anyhow_lite::Result,
    native::{Caller, Fail, From},
};
use dashmap::DashMap;
use std::{collections::HashSet, future::Future, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

/// The devices that are open for AI apps. Each has a token that ends when the access is taken away, so that work on
/// it that is under way notices.
#[derive(Default)]
pub struct Gate(DashMap<String, (&'static str, CancellationToken)>);

/// Leave to work on one device, checked when it was made and watched until the work ends.
#[derive(Clone)]
pub struct Pass(Option<CancellationToken>);

pub fn refused() -> Fail {
    Fail::new("access_off", "AI access to this device is turned off. Only an administrator can turn it on, in the HKMCP Hub dashboard.")
}

impl Gate {
    pub fn is_open(&self, id: &str) -> bool {
        self.0.contains_key(id)
    }
    /// People in the dashboard always pass.
    pub fn pass(&self, who: &Caller, id: &str) -> Result<Pass, Fail> {
        self.check(who.from == From::Mcp, id)
    }
    pub fn check(&self, mcp: bool, id: &str) -> Result<Pass, Fail> {
        if !mcp {
            return Ok(Pass(None));
        }
        self.0.get(id).map(|e| Pass(Some(e.1.clone()))).ok_or_else(refused)
    }
    /// Takes the access away at once, before anything is read or written.
    pub fn close(&self, id: &str) {
        if let Some((_, (_, t))) = self.0.remove(id) {
            t.cancel();
        }
    }
    /// What the database says about the devices of one service.
    pub fn sync(&self, service: &'static str, open: &HashSet<String>) {
        let gone: Vec<String> = self.0.iter().filter(|e| e.0 == service && !open.contains(e.key())).map(|e| e.key().clone()).collect();
        gone.iter().for_each(|id| self.close(id));
        for id in open {
            self.0.entry(id.clone()).or_insert_with(|| (service, CancellationToken::new()));
        }
    }
}

impl Pass {
    pub async fn closed(&self) {
        match &self.0 {
            Some(t) => t.cancelled().await,
            None => std::future::pending().await,
        }
    }
    pub fn is_closed(&self) -> bool {
        self.0.as_ref().is_some_and(CancellationToken::is_cancelled)
    }
    /// For work that outlives the request: ends with the access.
    pub fn token(&self) -> CancellationToken {
        self.0.as_ref().map(CancellationToken::child_token).unwrap_or_default()
    }
    /// Runs work on the device. When the access ends, `stop` is cancelled and the work gets a moment to end cleanly.
    pub async fn hold<T>(&self, stop: &CancellationToken, work: impl Future<Output = Result<T, Fail>>) -> Result<T, Fail> {
        if self.is_closed() {
            return Err(refused());
        }
        tokio::pin!(work);
        tokio::select! {
            r = &mut work => return if self.is_closed() { Err(refused()) } else { r },
            () = self.closed() => stop.cancel(),
        }
        let _ = tokio::time::timeout(Duration::from_secs(5), work).await;
        Err(refused())
    }
}

/// Where the devices of a service are stored.
pub struct Source {
    pub service: &'static str,
    pub label: &'static str,
    table: &'static str,
}
/// A new service with devices gets a line here, and its requests go through [`Gate::pass`].
pub const SOURCES: &[Source] = &[
    Source { service: "ssh", label: "SSH Manager", table: "native_targets" },
    Source { service: "windows", label: "Windows Manager", table: "native_targets" },
    Source { service: "computer", label: "Computer Use Manager", table: "computers" },
    Source { service: "esxi", label: "VMware ESXi", table: "native_targets" },
    Source { service: "synology", label: "Synology NAS", table: "native_targets" },
];

/// Changes the switch of devices. Returns the names of those that changed.
pub async fn set(g: &Arc<crate::gateway::Gateway>, ids: &[String], on: bool) -> Result<Vec<String>> {
    let s = &g.shared;
    if !on {
        ids.iter().for_each(|id| s.native.gate.close(id));
    }
    let list = serde_json::to_string(ids)?;
    let now = crate::settings::now_ms();
    let mut tx = crate::db::write(&s.db).await?;
    // The new time makes approvals void that were given before.
    let mut names: Vec<String> =
        sqlx::query_scalar("UPDATE native_targets SET mcp_enabled=?,updated_at=? WHERE mcp_enabled<>? AND id IN (SELECT value FROM json_each(?)) RETURNING name")
            .bind(on)
            .bind(now)
            .bind(on)
            .bind(&list)
            .fetch_all(&mut *tx)
            .await?;
    let computers: Vec<String> = sqlx::query_scalar("UPDATE computers SET mcp_enabled=? WHERE mcp_enabled<>? AND id IN (SELECT value FROM json_each(?)) RETURNING name")
        .bind(on)
        .bind(on)
        .bind(&list)
        .fetch_all(&mut *tx)
        .await?;
    for c in &computers {
        sqlx::query("UPDATE native_approvals SET state='expired' WHERE manager='computer' AND target=? AND state IN ('pending','approved')")
            .bind(c)
            .execute(&mut *tx)
            .await?;
    }
    names.extend(computers);
    tx.commit().await?;
    s.native.reload().await?;
    s.computers.sync_access().await?;
    s.computers.changed();
    g.notify_clients();
    Ok(names)
}

impl Source {
    pub fn is_computers(&self) -> bool {
        self.table == "computers"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn who(from: From) -> Caller {
        Caller { from, user_id: "u".into(), user: "u".into(), client_id: "key:1".into(), client: "k".into(), confirmed: false }
    }

    #[tokio::test]
    async fn closed_until_opened_and_ends_work() {
        let g = Gate::default();
        assert_eq!(g.pass(&who(From::Mcp), "a").err().unwrap().code, "access_off");
        for p in [From::Viewer, From::Operator, From::Admin] {
            assert!(g.pass(&who(p), "a").is_ok(), "people keep their access");
        }
        g.sync("ssh", &["a".to_string(), "b".to_string()].into());
        g.sync("esxi", &["c".to_string()].into());
        let (a, b) = (g.pass(&who(From::Mcp), "a").unwrap(), g.pass(&who(From::Mcp), "b").unwrap());
        let stop = CancellationToken::new();
        let job = a.token();
        let work = a.hold(&stop, async {
            stop.cancelled().await;
            Ok(1)
        });
        let (r, ()) = tokio::join!(work, async { g.sync("ssh", &["b".to_string()].into()) });
        assert_eq!(r.unwrap_err().code, "access_off");
        assert!(stop.is_cancelled() && job.is_cancelled(), "what runs is told to stop");
        assert!(!b.is_closed() && g.is_open("c"), "other devices go on");
        // Opened again, old leave stays worthless.
        g.sync("ssh", &["a".to_string(), "b".to_string()].into());
        assert!(a.hold(&CancellationToken::new(), async { Ok(1) }).await.is_err());
        assert!(g.pass(&who(From::Mcp), "a").is_ok());
    }
}
