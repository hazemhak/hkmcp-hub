//! Unlocking and locking a computer, and signing people in on it. The password is on the computer and never comes here: this hub only signs a number
//! that the computer's sign-in screen made up a moment ago. See `protocol/src/unlock.rs`.
use super::{
    Computer, Computers,
    link::{Answer, Link},
    rules, unexpected,
};
use crate::{
    crypto,
    crypto::MasterKey,
    native::{Caller, Fail, From, approvals::Ask},
};
use ed25519_dalek::{Signer, SigningKey};
use hkcua_protocol::{
    Account, Info, Mood, ToAgent, Unlock,
    unlock::{text, text_for},
};
use serde_json::{Value, json};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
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

/// `person` of `COMPUTER\person`, in small letters.
fn short(name: &str) -> String {
    name.rsplit('\\').next().unwrap_or(name).to_lowercase()
}
/// Whether the agent runs for this account.
fn same_person(l: &Link, a: &Account) -> bool {
    l.info.load().user.to_lowercase() == short(&a.name)
}

impl Computers {
    /// Locks, unlocks or signs in, and writes the history.
    pub(super) async fn doors(&self, who: &Caller, c: &Computer, action: &str, account: Option<&str>, ct: &CancellationToken) -> Result<Value, Fail> {
        let started = Instant::now();
        let mut approval = String::new();
        let mut said = json!({});
        let (op, r) = match action {
            "unlock" => ("computer_unlock", self.unlock(who, c, ct, &mut approval).await),
            "sign_in" => ("computer_sign_in", self.sign_in(who, c, account, ct, &mut approval, &mut said).await),
            _ => ("computer_lock", self.lock(c, ct).await),
        };
        let error = r.as_ref().err().map(|f| format!("{}: {}", f.code, f.message));
        if matches!(&r, Err(f) if f.code == "approval_required") {
            approval = "waiting".into();
        }
        self.note(c, who, op, &said, started.elapsed(), &approval, error.as_deref()).await;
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

    /// The account that was asked for, by its name with or without the computer's.
    fn account(c: &Computer, all: &[Account], asked: Option<&str>) -> Result<Account, Fail> {
        let names = || all.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ");
        if all.is_empty() {
            return Err(Fail::new("sign_in_not_set_up", format!("No account is set up for signing in on {}. A person has to add one there.", c.name)));
        }
        let Some(asked) = asked.map(|a| a.trim().to_lowercase()).filter(|a| !a.is_empty()) else {
            return match all {
                [one] => Ok(one.clone()),
                _ => Err(Fail::invalid(format!("account is missing. {} has: {}", c.name, names()))),
            };
        };
        let whole = all.iter().filter(|a| a.name.to_lowercase() == asked || a.id.to_lowercase() == asked);
        let found: Vec<&Account> = whole.chain(all.iter().filter(|a| short(&a.name) == asked)).collect();
        match found[..] {
            [] => Err(Fail::new("not_found", format!("\"{asked}\" is not set up for signing in on {}. These are: {}", c.name, names()))),
            // A whole name comes first. Two people of different domains can have the same short one.
            [one, ..] if one.name.to_lowercase() == asked || one.id.to_lowercase() == asked || found.len() == 1 => Ok(one.clone()),
            _ => Err(Fail::invalid(format!("more than one account has this name. Write it like one of these: {}", names()))),
        }
    }

    /// One request to the service and the signature for it. False when the account is there already.
    async fn sign_in_once(s: &Link, secret: &MasterKey, computer: &str, account: &str, ct: &CancellationToken) -> Result<bool, Fail> {
        let id = crypto::new_id();
        let nonce = match s.ask(&id, ToAgent::SignIn { id: id.clone(), account: account.into() }, Duration::from_secs(60), ct, None).await {
            Ok(Answer::Challenge(n)) => n,
            Ok(_) => return Err(unexpected()),
            Err(f) if f.code == "not_locked" => return Ok(false),
            Err(f) => return Err(f),
        };
        let signature = key(secret, computer).sign(&text_for(computer, account, &nonce)).to_bytes().to_vec();
        let id = crypto::new_id();
        // The first time that somebody signs in, Windows prepares their desktop for a minute or two.
        match s.ask(&id, ToAgent::UnlockProof { id: id.clone(), signature }, Duration::from_secs(180), ct, None).await? {
            Answer::Did => Ok(true),
            _ => Err(unexpected()),
        }
    }

    /// Signs an account in at the computer's own screen: after a restart, or instead of another one. The computer's service
    /// does it, because no agent runs there before.
    async fn sign_in(
        &self,
        who: &Caller,
        c: &Computer,
        account: Option<&str>,
        ct: &CancellationToken,
        approval: &mut String,
        said: &mut Value,
    ) -> Result<Value, Fail> {
        if !c.rules.permissions.unlock {
            return Err(Fail::new(
                "not_allowed",
                format!("Signing in on {} is not allowed. An administrator can turn it on in the hub, under Permissions.", c.name),
            ));
        }
        let there = || {
            self.service(&c.id).ok_or_else(|| {
                if self.link(&c.id).is_some() {
                    Fail::new(
                        "sign_in_not_set_up",
                        format!("Signing in is not set up on {}. A person has to do it there once, in the window of the agent.", c.name),
                    )
                } else {
                    Fail::new("offline", format!("{} is not connected. It is off or asleep, or signing in was never set up there.", c.name))
                }
            })
        };
        let s = there()?;
        let a = Self::account(c, &s.info.load().accounts, account)?;
        *said = json!({"account": a.name});
        let refused = || {
            Fail::new(
                "unlock_refused",
                format!(
                    "Windows did not accept the password of {} that is stored on {}. A person has to enter the new one there, in the window of the agent.",
                    a.name, c.name
                ),
            )
        };
        if a.refused {
            return Err(refused());
        }
        // Stopped, paused or used: then nobody signs in. True when this account is there already.
        let free = |s: &Arc<Link>| -> Result<bool, Fail> {
            let Some(l) = self.link(&c.id) else { return Ok(false) };
            match l.usable(true) {
                Err(f) if f.code == "locked" => Ok(false),
                Err(f) => Err(f),
                Ok(()) => {
                    let front = s.info.load().accounts.iter().find(|x| x.front).map(|x| x.id.clone());
                    if front.as_deref() == Some(&*a.id) || front.is_none() && same_person(&l, &a) {
                        return Ok(true);
                    }
                    Err(Fail::new(
                        "in_use",
                        format!(
                            "{} is signed in on {} and the desktop is not locked. computer_control with the action lock locks it, then another account can sign in.",
                            l.info.load().user,
                            c.name
                        ),
                    ))
                }
            }
        };
        let already = || Ok(json!({"ok": true, "account": a.name, "note": "This account was signed in already."}));
        if free(&s)? {
            return already();
        }
        if who.from == From::Mcp && c.rules.unlock_approval {
            let params = json!({"computer": c.name, "action": "sign_in", "account": a.name});
            let hash = crypto::sha256_hex(json!(["sign in", c.id, a.id, c.rules, who.client_id, who.user_id]).to_string());
            let ask =
                Ask { manager: "computer", op: "computer_sign_in", target: c.name.clone(), risk: "high", params: params.as_object().expect("an object"), hash };
            *approval = self.native.ask(who, ask, ct).await?;
        }
        // A lot may have changed while the request waited.
        let s = there()?;
        let _turn = tokio::time::timeout(Duration::from_secs(30), s.turn.lock())
            .await
            .map_err(|_| Fail::new("busy", format!("Somebody is being signed in on {}. Try again shortly.", c.name)))?;
        if !self.find(who, &c.id).await?.rules.permissions.unlock {
            return Err(rules::not_allowed(&c.name, "signing in"));
        }
        if free(&s)? {
            return already();
        }
        // A sign-in screen that Windows is just building, as after a restart, drops a request. Then the next one is used.
        let until = Instant::now() + Duration::from_secs(60);
        loop {
            match Self::sign_in_once(&s, &self.native.key, &c.id, &a.id, ct).await {
                Ok(true) => break,
                Ok(false) => return already(),
                Err(f) if f.code == "sign_in_not_yet" && Instant::now() < until => tokio::select! {
                    () = tokio::time::sleep(Duration::from_millis(1500)) => {}
                    () = ct.cancelled() => return Err(super::cancelled()),
                },
                Err(f) => return Err(f),
            }
        }
        // The service starts the agent there.
        let until = Instant::now() + Duration::from_secs(60);
        while Instant::now() < until {
            if let Some(l) = self.link(&c.id).filter(|l| same_person(l, &a) && !matches!(l.status.load().mood, Mood::Locked)) {
                // The first message about its state comes a moment after the connection.
                if l.status.load().memory_total > 0 {
                    return Ok(json!({"ok": true, "account": a.name, "locks_again_after_secs": c.rules.relock_secs}));
                }
            }
            tokio::select! {
                () = tokio::time::sleep(Duration::from_millis(250)) => {}
                () = ct.cancelled() => return Err(super::cancelled()),
            }
        }
        Err(Fail::new(
            "timeout",
            format!(
                "{} is signed in on {}, but the agent did not connect from there. The computer locks again by itself when no agent starts.",
                a.name, c.name
            ),
        ))
    }

    /// Locking takes nothing away that a person could not get back, so whoever may use the computer may do it.
    async fn lock(&self, c: &Computer, ct: &CancellationToken) -> Result<Value, Fail> {
        // Without an agent the service can still lock a desktop that it signed in.
        if let (None, Some(s)) = (self.link(&c.id), self.service(&c.id)) {
            let id = crypto::new_id();
            return match s.ask(&id, ToAgent::Lock { id: id.clone() }, Duration::from_secs(10), ct, None).await? {
                Answer::Did => Ok(json!({"ok": true})),
                _ => Err(unexpected()),
            };
        }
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
    fn accounts_by_name() {
        let c = computer();
        let of = |n: &[&str]| n.iter().map(|n| Account { id: format!("S-{n}"), name: (*n).into(), ..Account::default() }).collect::<Vec<_>>();
        let (one, two, twins) = (of(&["PC\\Ada"]), of(&["PC\\Ada", "PC\\Bob"]), of(&["PC\\Ada", "WORK\\ada"]));
        let pick = |all: &[Account], n: Option<&str>| Computers::account(&c, all, n).map(|a| a.name).map_err(|f| f.code);
        assert_eq!(pick(&one, None).unwrap(), "PC\\Ada");
        assert_eq!(pick(&two, Some("bob")).unwrap(), "PC\\Bob");
        assert_eq!(pick(&twins, Some("work\\ADA")).unwrap(), "WORK\\ada");
        assert!(pick(&two, None).is_err() && pick(&twins, Some("ada")).is_err());
        assert_eq!(pick(&two, Some("eve")), Err("not_found"));
        assert_eq!(pick(&[], None), Err("sign_in_not_set_up"));
    }
    fn computer() -> Computer {
        Computer {
            id: "c".into(),
            name: "PC".into(),
            enabled: true,
            mcp_enabled: true,
            revoked: false,
            rules: rules::Rules::default(),
            info: Info::default(),
            created_by: String::new(),
            created_at: 0,
            last_seen_at: None,
        }
    }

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
