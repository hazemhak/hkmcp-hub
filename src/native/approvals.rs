//! Requests that wait for a person. An approval fits one exact request and works once.
use super::{Caller, Fail, Native, ops::Op, target::Target};
use crate::{crypto, error::anyhow_lite::Result, settings::now_ms};
use serde_json::{Map, Value, json};
use std::{sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;

/// The same text for the same value, whatever order the keys came in.
fn canonical(v: &Value) -> String {
    match v {
        Value::Object(m) => {
            let mut k: Vec<_> = m.keys().collect();
            k.sort();
            format!("{{{}}}", k.iter().map(|k| format!("{}:{}", json!(k), canonical(&m[*k]))).collect::<Vec<_>>().join(","))
        }
        Value::Array(a) => format!("[{}]", a.iter().map(canonical).collect::<Vec<_>>().join(",")),
        v => v.to_string(),
    }
}

pub fn fingerprint(op: &Op, args: &Map<String, Value>, targets: &[Arc<Target>], who: &Caller, bind: &str) -> String {
    let mut t: Vec<String> = targets.iter().map(|t| t.revision()).collect();
    t.sort();
    crypto::sha256_hex(canonical(&json!([op.name, args, t, who.client_id, who.user_id, bind])))
}

impl Native {
    /// Waits for an administrator's decision about exactly this request. Returns who approved it.
    pub async fn approval(
        &self,
        who: &Caller,
        op: &Op,
        targets: &[Arc<Target>],
        args: &Map<String, Value>,
        bind: &str,
        ct: &CancellationToken,
    ) -> Result<String, Fail> {
        let s = self.settings.load().native.clone();
        let hash = fingerprint(op, args, targets, who, bind);
        let db = |e: sqlx::Error| Fail::internal(e);
        let until = tokio::time::Instant::now() + Duration::from_secs(s.approval_wait_secs);
        let mut news = self.decided.subscribe();
        let mut id: Option<(String, i64)> = None;
        loop {
            let now = now_ms();
            // One statement, so that two calls cannot both use the same approval.
            let used: Option<(String, Option<String>)> = sqlx::query_as(
                "UPDATE native_approvals SET state='used',used_at=? WHERE id=(SELECT id FROM native_approvals WHERE hash=? AND state='approved' AND expires_at>? ORDER BY created_at LIMIT 1) RETURNING id,decided_by",
            )
            .bind(now)
            .bind(&hash)
            .bind(now)
            .fetch_optional(&self.db)
            .await
            .map_err(db)?;
            if let Some((_, by)) = used {
                self.changed();
                return Ok(format!("approved by {}", by.unwrap_or_default()));
            }
            let open: Option<(String, String, i64)> =
                sqlx::query_as("SELECT id,state,expires_at FROM native_approvals WHERE hash=? AND state IN ('pending','rejected') AND expires_at>? ORDER BY created_at DESC LIMIT 1")
                    .bind(&hash)
                    .bind(now)
                    .fetch_optional(&self.db)
                    .await
                    .map_err(db)?;
            match open {
                Some((_, state, _)) if state == "rejected" => {
                    return Err(Fail::new(
                        "rejected",
                        "An administrator rejected this request. Do not ask for the same thing again; talk to the person you work for.",
                    ));
                }
                Some((i, _, e)) => id = Some((i, e)),
                // It was pending a moment ago, so another call with the same request has used it.
                None if id.is_some() => break,
                None => {
                    let waiting: i64 =
                        sqlx::query_scalar("SELECT count(*) FROM native_approvals WHERE state='pending' AND expires_at>? AND client=? AND user=?")
                            .bind(now)
                            .bind(&who.client)
                            .bind(&who.user)
                            .fetch_one(&self.db)
                            .await
                            .map_err(db)?;
                    if waiting >= 20 {
                        return Err(Fail::new("too_many_approvals", "Too many requests of this client are waiting for approval already."));
                    }
                    let (i, e) = (crypto::new_id(), now + s.approval_minutes as i64 * 60_000);
                    let sealed = self.key.seal(&format!("approval:{i}"), &serde_json::to_vec(args).unwrap_or_default()).map_err(Fail::internal)?;
                    let names: Vec<&str> = targets.iter().map(|t| t.name.as_str()).collect();
                    let sudo = args.get("sudo") == Some(&Value::Bool(true));
                    sqlx::query(
                        "INSERT INTO native_approvals(id,created_at,expires_at,manager,target,op,user,client,risk,params,hash) VALUES(?,?,?,?,?,?,?,?,?,?,?)",
                    )
                    .bind(&i)
                    .bind(now)
                    .bind(e)
                    .bind(op.manager.as_str())
                    .bind(names.join(", "))
                    .bind(op.name)
                    .bind(&who.user)
                    .bind(&who.client)
                    .bind(if sudo { json!("high") } else { json!(op.risk) }.as_str())
                    .bind(sealed)
                    .bind(&hash)
                    .execute(&self.db)
                    .await
                    .map_err(db)?;
                    tracing::info!(target: "native", "{} asks for approval: {} on {}", who.client, op.name, names.join(", "));
                    self.changed();
                    id = Some((i, e));
                }
            }
            tokio::select! {
                r = tokio::time::timeout_at(until, news.changed()) => if !matches!(r, Ok(Ok(()))) { break },
                () = ct.cancelled() => break,
            }
        }
        let (id, expires) = id.unwrap_or_default();
        Err(Fail::new(
            "approval_required",
            "An administrator has to approve this in the HKMCP Hub dashboard first. Tell the person you work for. Once it is approved, call this tool again with exactly the same parameters.",
        )
        .with(json!({"approval_id": id, "expires_at": expires})))
    }

    /// Records a decision. Only the dashboard calls this, for a signed-in administrator.
    pub async fn decide(&self, id: &str, approve: bool, by: &str) -> Result<bool> {
        let now = now_ms();
        let until = now + self.settings.load().native.approval_minutes as i64 * 60_000;
        let r = sqlx::query("UPDATE native_approvals SET state=?,decided_by=?,decided_at=?,expires_at=? WHERE id=? AND state='pending' AND expires_at>?")
            .bind(if approve { "approved" } else { "rejected" })
            .bind(by)
            .bind(now)
            .bind(until)
            .bind(id)
            .bind(now)
            .execute(&self.db)
            .await?;
        self.decided.send_modify(|n| *n += 1);
        self.changed();
        Ok(r.rows_affected() == 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{From, Manager, ops::find};

    #[test]
    fn an_approval_fits_one_request() {
        let o = |v: Value| v.as_object().cloned().unwrap();
        let mut t = Target::blank(Manager::Ssh);
        t.id = "a".into();
        let who = Caller { from: From::Mcp, user_id: "u".into(), user: "u".into(), client_id: "key:1".into(), client: "k".into(), confirmed: false };
        let f = |op: &str, a: Value, t: &Target, w: &Caller, b: &str| fingerprint(find(op).unwrap(), &o(a), &[Arc::new(t.clone())], w, b);
        let base = f("ssh_execute", json!({"command": "id", "server_id": "a"}), &t, &who, "");
        assert_eq!(base, f("ssh_execute", json!({"server_id": "a", "command": "id"}), &t, &who, ""));
        let other = Caller { client_id: "key:2".into(), ..who.clone() };
        let mut edited = t.clone();
        edited.updated_at = 5;
        let mut rekeyed = t.clone();
        rekeyed.host_key = Some("x".into());
        for x in [
            f("ssh_execute", json!({"command": "id ", "server_id": "a"}), &t, &who, ""),
            f("ssh_job_start", json!({"command": "id", "server_id": "a"}), &t, &who, ""),
            f("ssh_execute", json!({"command": "id", "server_id": "a"}), &t, &other, ""),
            f("ssh_execute", json!({"command": "id", "server_id": "a"}), &edited, &who, ""),
            f("ssh_execute", json!({"command": "id", "server_id": "a"}), &rekeyed, &who, ""),
            f("ssh_execute", json!({"command": "id", "server_id": "a"}), &t, &who, "preset text"),
        ] {
            assert_ne!(base, x);
        }
    }
}
