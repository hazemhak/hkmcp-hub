//! What may happen on one computer, and what a person has to approve first.
use crate::{bail, error::anyhow_lite::Result, native::Fail};
use hkcua_protocol::{Action, Info, Need, Permissions, Picture, Policy, Profile, Request};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Approval {
    Never,
    /// Only for the actions in `sensitive`.
    #[default]
    Sensitive,
    Always,
}

/// An administrator's rules for one computer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Rules {
    pub permissions: Permissions,
    pub allowed_apps: Vec<String>,
    pub blocked_apps: Vec<String>,
    pub allow_shells: bool,
    pub pause_on_user: bool,
    pub user_quiet_ms: u32,
    pub indicator: bool,
    pub profile: Profile,
    /// Used with the profile `custom`.
    pub picture: Picture,
    pub approval: Approval,
    pub sensitive: BTreeSet<String>,
    /// A person has to approve each time an app unlocks the computer, whatever `approval` says.
    pub unlock_approval: bool,
    /// A computer that was unlocked from here is locked again after this long without work.
    pub relock_secs: u32,
}
impl Default for Rules {
    fn default() -> Self {
        let p = Policy::default();
        Self {
            permissions: p.permissions,
            allowed_apps: vec![],
            blocked_apps: vec![],
            allow_shells: false,
            pause_on_user: p.pause_on_user,
            user_quiet_ms: p.user_quiet_ms,
            indicator: p.indicator,
            profile: Profile::Balanced,
            picture: Picture::default(),
            approval: Approval::Sensitive,
            sensitive: ["close_app_force", "clipboard_get", "browser_eval"].map(String::from).into(),
            unlock_approval: true,
            relock_secs: p.relock_secs,
        }
    }
}

/// An action as the list of sensitive ones names it.
fn sensitive_name(a: &Action) -> &'static str {
    if matches!(a, Action::CloseApp { force: true, .. }) { "close_app_force" } else { a.name() }
}

impl Rules {
    pub fn policy(&self) -> Policy {
        Policy {
            permissions: self.permissions,
            allowed_apps: self.allowed_apps.clone(),
            blocked_apps: self.blocked_apps.clone(),
            allow_shells: self.allow_shells,
            pause_on_user: self.pause_on_user,
            user_quiet_ms: self.user_quiet_ms,
            indicator: self.indicator,
            picture: if self.profile == Profile::Custom { self.picture } else { self.profile.picture() },
            relock_secs: self.relock_secs,
        }
    }
    pub fn validate(&mut self) -> Result<()> {
        for l in [&mut self.allowed_apps, &mut self.blocked_apps] {
            for a in l.iter_mut() {
                *a = a.trim().to_lowercase();
                if a.is_empty() || a.len() > 100 || a.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) || a.chars().any(char::is_control) {
                    bail!("\"{a}\" is not a program name. Write it like notepad.exe");
                }
                if !a.contains('.') {
                    a.push_str(".exe");
                }
            }
            l.sort();
            l.dedup();
        }
        if !(500..=600_000).contains(&self.user_quiet_ms) {
            bail!("The quiet time must be between 0.5 and 600 seconds");
        }
        if !(15..=3600).contains(&self.relock_secs) {
            bail!("The time until the computer locks again must be between 15 seconds and an hour");
        }
        let p = &self.picture;
        if !(p.max_side == 0 || (320..=7680).contains(&p.max_side)) || !(20..=100).contains(&p.quality) || !(1..=60).contains(&p.fps) {
            bail!("The picture size must be 0 or 320 to 7680, the quality 20 to 100, and 1 to 60 pictures a second");
        }
        if let Some(x) = self.sensitive.iter().find(|s| *s != "close_app_force" && !Action::NAMES.contains(&s.as_str())) {
            bail!("\"{x}\" is not an action");
        }
        Ok(())
    }

    /// Refuses actions that the hub or the owner of the computer does not allow. The agent checks again, also the
    /// programs, which only it can see.
    pub fn permit(&self, info: &Info, r: &Request) -> Result<(), Fail> {
        let both = self.permissions.and(info.permissions);
        let mut bad = None;
        r.walk(|a| {
            if !both.allows(a.need()) {
                bad.get_or_insert(a.need());
            }
        });
        let Some(n) = bad else { return Ok(()) };
        Err(not_allowed(
            &info.name,
            match n {
                Need::Input => "using mouse and keyboard",
                Need::Apps => "starting and closing programs",
                Need::Clipboard => "using the clipboard",
                Need::Browser => "controlling the browser",
                _ => "looking at the screen",
            },
        ))
    }

    /// Whether a person has to approve this first, and how risky it is.
    pub fn asks(&self, r: &Request) -> Option<&'static str> {
        let mut found = false;
        r.walk(|a| found |= self.sensitive.contains(sensitive_name(a)));
        match self.approval {
            Approval::Never => None,
            _ if found => Some("high"),
            Approval::Always => Some("medium"),
            Approval::Sensitive => None,
        }
    }
}

pub fn not_allowed(name: &str, what: &str) -> Fail {
    Fail::new("not_allowed", format!("{what} is not allowed on {name}. An administrator can change it in the hub, and the owner at the computer."))
}

/// Actions as the history shows them: without what was typed, which can be a password.
pub fn shown(r: &Request) -> Value {
    fn hide(v: &mut Value) {
        match v {
            Value::Array(a) => a.iter_mut().for_each(hide),
            Value::Object(o) => {
                let typed = matches!(o.get("action").and_then(Value::as_str), Some("type" | "set_value" | "clipboard_set" | "browser_eval"));
                for (k, v) in o.iter_mut() {
                    match v {
                        Value::String(s) if typed && matches!(k.as_str(), "text" | "value" | "script") => {
                            *v = json!(format!("({} characters)", s.chars().count()))
                        }
                        Value::Array(_) | Value::Object(_) => hide(v),
                        _ => {}
                    }
                }
                // Everything that says nothing.
                o.retain(|_, v| !(v.is_null() || *v == json!(false) || *v == json!([])));
            }
            _ => {}
        }
    }
    let mut v = json!(r.actions);
    hide(&mut v);
    json!({"mode": r.mode, "actions": v})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(v: Value) -> Request {
        serde_json::from_value(json!({"actions": v})).unwrap()
    }

    #[test]
    fn typed_text_is_not_kept() {
        let r = request(json!([
            {"action": "type", "text": "hunter2", "target": {"name": "Password"}},
            {"action": "if", "test": {"window": "X"}, "then": [{"action": "clipboard_set", "text": "hunter2"}, {"action": "browser_eval", "script": "hunter2"}]},
            {"action": "set_value", "target": "Code", "value": "hunter2"}
        ]));
        let s = shown(&r).to_string();
        assert!(!s.contains("hunter2") && s.contains("(7 characters)") && s.contains("Password"), "{s}");
    }

    #[test]
    fn both_sides_have_to_allow_and_nesting_hides_nothing() {
        let deep =
            request(json!([{"action": "repeat", "times": 1, "steps": [{"action": "if", "test": {"window": "X"}, "else": [{"action": "clipboard_get"}]}]}]));
        let (mut rules, mut info) = (Rules::default(), Info::default());
        rules.permit(&info, &deep).unwrap();
        assert_eq!(rules.asks(&deep), Some("high"));
        info.permissions.clipboard = false;
        assert_eq!(rules.permit(&info, &deep).unwrap_err().code, "not_allowed");
        info.permissions.clipboard = true;
        rules.permissions.clipboard = false;
        assert_eq!(rules.permit(&info, &deep).unwrap_err().code, "not_allowed");
        let click = request(json!([{"action": "click", "target": "Save"}]));
        assert_eq!(rules.asks(&click), None);
        rules.approval = Approval::Always;
        assert_eq!(rules.asks(&click), Some("medium"));
        rules.approval = Approval::Never;
        assert_eq!(rules.asks(&deep), None);
    }

    #[test]
    fn program_names() {
        let mut r = Rules { blocked_apps: vec![" Notepad ".into(), "notepad.exe".into()], ..Rules::default() };
        r.validate().unwrap();
        assert_eq!(r.blocked_apps, ["notepad.exe"]);
        assert!(Rules { blocked_apps: vec!["C:\\x.exe".into()], ..Rules::default() }.validate().is_err());
        assert!(Rules { sensitive: ["nope".to_string()].into(), ..Rules::default() }.validate().is_err());
    }
}
