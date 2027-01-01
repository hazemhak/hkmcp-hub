//! Unlocking and locking a computer. The password is on the computer and never comes here: this hub only signs a number
//! that the computer's sign-in screen made up a moment ago. See `protocol/src/unlock.rs`.
use super::{Computer, Computers, link::Answer, rules, unexpected};
use crate::{
    crypto,
    crypto::MasterKey,
    native::{Caller, Fail, From, approvals::Ask},
};
use ed25519_dalek::{Signer, SigningKey};
use hkcua_protocol::{Info, ToAgent, Unlock, unlock::text};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

/// Every computer has a key of its own, made from the hub's master key and the computer's id. A computer that is paired
/// again gets a new id, so what was set up before does not count any more.
fn key(master: &MasterKey, computer: &str) -> SigningKey {
    let mut seed = [0; 32];
    hex::decode_to_slice(master.derive_hex(&format!("computer unlock:{computer}")), &mut seed).expect("64 hex characters");
    SigningKey::from_bytes(&seed)
}
pub fn public_key(master: &MasterKey, computer: &str) -> String {
    hex::encode(key(master, computer).verifying_key().to_bytes())
}

/// Whether an app may ask for it: allowed here and at the computer, and set up there.
pub fn possible(c: &Computer, info: &Info) -> bool {
    c.rules.permissions.and(info.permissions).unlock && info.unlock == Unlock::Ready
}

impl Computers {
    pub(super) async fn lock_or_unlock(&self, who: &Caller, c: &Computer, unlock: bool, ct: &CancellationToken) -> Result<Value, Fail> {
        let started = Instant::now();
        let mut approval = String::new();
        let r = if unlock { self.unlock(who, c, ct, &mut approval).await } else { self.lock(c, ct).await };
        let error = r.as_ref().err().map(|f| format!("{}: {}", f.code, f.message));
        if matches!(&r, Err(f) if f.code == "approval_required") {
            approval = "waiting".into();
        }
        self.note(c, who, if unlock { "computer_unlock" } else { "computer_lock" }, &json!({}), started.elapsed(), &approval, error.as_deref()).await;
        r
    }

    async fn unlock(&self, who: &Caller, c: &Computer, ct: &CancellationToken, approval: &mut String) -> Result<Value, Fail> {
        let l = self.online(c)?;
        let info = l.info.load_full();
        if !c.rules.permissions.unlock {
            return Err(Fail::new(
                "not_allowed",
                format!("Unlocking {} is not allowed. An administrator can turn it on in the hub, under Permissions.", c.name),
            ));
        }
        match info.unlock {
            Unlock::Ready if info.permissions.unlock => {}
            Unlock::Refused => {
                return Err(Fail::new(
                    "unlock_refused",
                    format!(
                        "Windows did not accept the password that is stored on {}. A person has to enter the new one there, in the window of the agent.",
                        c.name
                    ),
                ));
            }
            Unlock::Unsupported => {
                return Err(Fail::new(
                    "unlock_not_set_up",
                    format!("The agent on {} cannot unlock it. It needs version 0.14 or newer, on a computer with an Intel or AMD processor.", c.name),
                ));
            }
            _ => {
                return Err(Fail::new(
                    "unlock_not_set_up",
                    format!("Unlocking is not set up on {}. A person has to do it there once, in the window of the agent.", c.name),
                ));
            }
        }
        // Stopped, paused, or used by a person: then nobody unlocks it.
        match l.usable(true) {
            Err(f) if f.code != "locked" => return Err(f),
            // What it said last may be older than a lock a moment ago, so it is asked.
            Ok(()) => {
                let id = crypto::new_id();
                match l.ask(&id, ToAgent::Unlock { id: id.clone() }, Duration::from_secs(20), ct, None).await {
                    Err(f) if f.code == "not_locked" => return Ok(json!({"ok": true, "note": "It was not locked."})),
                    r => drop(r?),
                }
            }
            Err(_) => {}
        }
        if who.from == From::Mcp && c.rules.unlock_approval {
            let params = json!({"computer": c.name, "action": "unlock"});
            let hash = crypto::sha256_hex(json!(["unlock", c.id, c.rules, who.client_id, who.user_id]).to_string());
            let ask =
                Ask { manager: "computer", op: "computer_unlock", target: c.name.clone(), risk: "high", params: params.as_object().expect("an object"), hash };
            *approval = self.native.ask(who, ask, ct).await?;
        }
        let _turn = tokio::time::timeout(Duration::from_secs(30), l.turn.lock())
            .await
            .map_err(|_| Fail::new("busy", format!("{} is busy. Try again shortly.", c.name)))?;
        // The person may have stopped the computer, or taken the permission away, while the request waited.
        let now = self.find(who, &c.id).await?;
        if !possible(&now, &l.info.load()) {
            return Err(rules::not_allowed(&c.name, "unlocking"));
        }
        if let Err(f) = l.usable(true)
            && f.code != "locked"
        {
            return Err(f);
        }
        let id = crypto::new_id();
        let nonce = match l.ask(&id, ToAgent::Unlock { id: id.clone() }, Duration::from_secs(20), ct, None).await {
            Ok(Answer::Challenge(n)) => n,
            Ok(_) => return Err(unexpected()),
            Err(f) if f.code == "not_locked" => return Ok(json!({"ok": true, "note": "It was not locked."})),
            Err(f) => return Err(f),
        };
        let signature = key(&self.native.key, &c.id).sign(&text(&c.id, &nonce)).to_bytes().to_vec();
        let id = crypto::new_id();
        match l.ask(&id, ToAgent::UnlockProof { id: id.clone(), signature }, Duration::from_secs(40), ct, None).await? {
            Answer::Did => Ok(json!({"ok": true, "locks_again_after_secs": c.rules.relock_secs})),
            _ => Err(unexpected()),
        }
    }

    /// Locking takes nothing away that a person could not get back, so whoever may use the computer may do it.
    async fn lock(&self, c: &Computer, ct: &CancellationToken) -> Result<Value, Fail> {
        let l = self.online(c)?;
        if !l.info.load().features.iter().any(|f| f == "lock") {
            return Err(Fail::new("not_found", format!("The agent on {} is too old for this. Update it first.", c.name)));
        }
        let id = crypto::new_id();
        match l.ask(&id, ToAgent::Lock { id: id.clone() }, Duration::from_secs(10), ct, None).await? {
            Answer::Did => Ok(json!({"ok": true})),
            _ => Err(unexpected()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::Verifier;

    #[test]
    fn every_computer_has_its_own_key() {
        let m = MasterKey::from_hex(&"07".repeat(32)).unwrap();
        assert_eq!(public_key(&m, "a"), public_key(&m, "a"));
        assert_ne!(public_key(&m, "a"), public_key(&m, "b"));
        let s = key(&m, "a").sign(&text("a", &[1; 32]));
        assert!(key(&m, "a").verifying_key().verify(&text("a", &[1; 32]), &s).is_ok());
        assert!(key(&m, "a").verifying_key().verify(&text("a", &[2; 32]), &s).is_err());
    }
}
