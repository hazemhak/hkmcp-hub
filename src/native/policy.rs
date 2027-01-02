//! Who may run which operation where, and which need approval.
use super::{
    Fail, Manager, Profile,
    ops::{Approval, Category, Level, Op},
    target::Target,
};
use crate::{bail, error::anyhow_lite::Result};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

/// Permissions of a server, a group or a client. Entries name an operation or a whole category, as `category:files`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Rule {
    pub profile: Option<Profile>,
    /// What the Custom profile includes.
    pub ops: BTreeSet<String>,
    pub deny: BTreeSet<String>,
    /// Needs approval although it would not by default.
    pub approve: BTreeSet<String>,
    /// Runs without approval although it would need one by default.
    pub auto: BTreeSet<String>,
}

fn names(set: &BTreeSet<String>, op: &Op) -> bool {
    !set.is_empty() && (set.contains(op.name) || set.contains(&format!("category:{}", op.category.as_str())))
}

impl Rule {
    pub fn validate(&self) -> Result<()> {
        for e in self.ops.iter().chain(&self.deny).chain(&self.approve).chain(&self.auto) {
            let known = match e.strip_prefix("category:") {
                Some(c) => Category::ALL.iter().any(|x| x.as_str() == c),
                None => super::ops::find(e).is_some(),
            };
            if !known && !super::ops::gone(e) {
                bail!("\"{e}\" is not a known permission");
            }
        }
        Ok(())
    }
}

/// What a permission profile cannot waive.
pub fn always(op: &Op, args: &serde_json::Map<String, Value>) -> bool {
    op.approval == Approval::Always || args.get("sudo") == Some(&Value::Bool(true))
}

fn includes(profile: Profile, ops: &BTreeSet<String>, op: &Op) -> bool {
    match profile {
        Profile::Monitoring => op.level == Level::Monitoring,
        Profile::Operator => op.level <= Level::Operator,
        Profile::Administrator => true,
        Profile::Custom => names(ops, op),
    }
}

/// Where a call comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum From {
    Mcp,
    /// Signed-in dashboard users, by role.
    Viewer,
    Operator,
    Admin,
}

#[derive(Debug, Clone)]
pub struct Caller {
    pub from: From,
    pub user_id: String,
    pub user: String,
    /// `key:<id>`, `app:<name>` or `user:<id>`.
    pub client_id: String,
    pub client: String,
    /// An administrator saw the warning in the dashboard and confirmed.
    pub confirmed: bool,
}

/// What one MCP client may do. Missing means no extra limits.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClientRule {
    pub mode: Option<super::Mode>,
    pub rule: Rule,
    pub targets: Option<BTreeSet<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grant {
    pub reach: Reach,
    pub approval: bool,
    /// The server is under full control of this client, so nothing asks first.
    pub control: bool,
}

/// How far the allowed folders, services and applications of a server limit an operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// Only what is listed.
    Listed,
    /// Everything, unless a list was made.
    Unlisted,
    /// Everything, lists or not.
    All,
}
impl Reach {
    /// Whether nothing limits a list with these entries.
    pub fn free<T>(self, list: &[T]) -> bool {
        self == Self::All || (self == Self::Unlisted && list.is_empty())
    }
}

pub struct Rules<'a> {
    pub off: &'a [Category],
    pub group: Option<&'a Rule>,
    pub client: Option<&'a ClientRule>,
}

impl Rules<'_> {
    /// Whether the caller may know about this target at all.
    pub fn sees(&self, caller: &Caller, t: &Target) -> bool {
        (caller.from != From::Mcp || t.mcp) && self.client.and_then(|c| c.targets.as_ref()).is_none_or(|l| l.contains(&t.id))
    }

    /// Whether the client can ever use this operation. Used for operations without a target and for tool lists.
    pub fn client_allows(&self, caller: &Caller, op: &Op) -> bool {
        if self.off.contains(&op.category) {
            return false;
        }
        match caller.from {
            From::Admin | From::Operator => true,
            From::Viewer => op.level == Level::Monitoring && op.read,
            From::Mcp => self.client.is_none_or(|c| !names(&c.rule.deny, op) && c.rule.profile.is_none_or(|p| includes(p, &c.rule.ops, op))),
        }
    }

    fn profile(&self, t: &Target) -> (Profile, BTreeSet<String>) {
        match (t.rule.profile, self.group) {
            (Some(p), _) => (p, t.rule.ops.clone()),
            (None, Some(Rule { profile: Some(p), ops, .. })) => (*p, ops.clone()),
            _ => (Profile::Monitoring, BTreeSet::new()),
        }
    }

    pub fn permit(&self, caller: &Caller, t: &Target, op: &Op, args: &serde_json::Map<String, Value>) -> Result<Grant, Fail> {
        let no = |why: &str| Err(Fail::new("not_allowed", format!("{} is not allowed on {}: {why}", op.name, t.name)));
        if self.off.contains(&op.category) {
            return no("this kind of operation is turned off for the whole manager");
        }
        // Administrators set these rules, so in the dashboard only the confirmation applies to them.
        if caller.from == From::Admin {
            return Ok(Grant { reach: Reach::Unlisted, approval: op.wants_approval(args), control: false });
        }
        if !self.sees(caller, t) || !self.client_allows(caller, op) {
            return no("this client may not do that");
        }
        let cap = self.client.and_then(|c| c.rule.profile).filter(|_| caller.from == From::Mcp);
        let unlimited = cap.is_none_or(|p| p == Profile::Administrator);
        // An administrator gave this machine away. Only the limits of the client itself and of the whole manager are left.
        if t.config.full_control && t.manager.can_be_given_away() && caller.from == From::Mcp {
            return Ok(Grant { reach: if unlimited { Reach::All } else { Reach::Listed }, approval: false, control: true });
        }
        let denied = names(&t.rule.deny, op) || self.group.is_some_and(|g| names(&g.deny, op));
        let (profile, ops) = self.profile(t);
        if denied || !includes(profile, &ops, op) {
            return no(&format!("its permission profile is {}", profile.name()));
        }
        let reach = if profile == Profile::Administrator && unlimited { Reach::Unlisted } else { Reach::Listed };
        let forced = names(&t.rule.approve, op) || self.group.is_some_and(|g| names(&g.approve, op)) || self.client.is_some_and(|c| names(&c.rule.approve, op));
        let waived = names(&t.rule.auto, op) || (t.rule.profile.is_none() && self.group.is_some_and(|g| names(&g.auto, op)));
        let approval = forced || always(op, args) || (op.wants_approval(args) && !waived);
        Ok(Grant { reach, approval, control: false })
    }
}

impl Profile {
    pub fn name(self) -> &'static str {
        match self {
            Self::Monitoring => "Monitoring",
            Self::Operator => "Operator",
            Self::Administrator => "Administrator",
            Self::Custom => "Custom",
        }
    }
}

/// Rules of one manager must not name the other one's operations, which would silently do nothing.
pub fn fits(rule: &Rule, m: Manager) -> bool {
    rule.ops.iter().chain(&rule.deny).chain(&rule.approve).chain(&rule.auto).all(|e| e.starts_with("category:") || e.starts_with(m.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::ops::{OPS, find};
    use serde_json::json;

    fn target(profile: Option<Profile>) -> Target {
        Target { id: "t".into(), name: "box".into(), rule: Rule { profile, ..Default::default() }, mcp: true, ..Target::blank(Manager::Ssh) }
    }
    fn mcp() -> Caller {
        Caller { from: From::Mcp, user_id: "u".into(), user: "u".into(), client_id: "key:1".into(), client: "k".into(), confirmed: false }
    }
    const NONE: Rules = Rules { off: &[], group: None, client: None };

    #[test]
    fn new_servers_only_allow_monitoring() {
        let (t, a) = (target(None), serde_json::Map::new());
        for o in OPS.iter() {
            let r = NONE.permit(&mcp(), &t, o, &a);
            assert_eq!(r.is_ok(), o.level == Level::Monitoring, "{}", o.name);
            if r.is_ok() {
                assert!(o.read, "{} changes something", o.name);
            }
        }
        assert!(NONE.permit(&mcp(), &t, find("ssh_execute").unwrap(), &a).is_err());
    }

    #[test]
    fn without_ai_access_nothing_is_allowed() {
        let mut t = target(Some(Profile::Administrator));
        t.config.full_control = true;
        t.mcp = false;
        for o in OPS.iter().filter(|o| o.manager == Manager::Ssh) {
            assert!(NONE.permit(&mcp(), &t, o, &Default::default()).is_err(), "{}", o.name);
        }
        assert!(!NONE.sees(&mcp(), &t));
        let admin = Caller { from: From::Admin, ..mcp() };
        assert!(NONE.sees(&admin, &t) && NONE.permit(&admin, &t, find("ssh_execute").unwrap(), &Default::default()).is_ok());
    }

    #[test]
    fn limits_only_ever_narrow() {
        let a = serde_json::Map::new();
        let op = |n| find(n).unwrap();
        let t = target(Some(Profile::Administrator));
        let g = NONE.permit(&mcp(), &t, op("ssh_execute"), &a).unwrap();
        assert!(g.reach == Reach::Unlisted && g.approval && !g.control);
        // A client's own profile caps what a server allows, and never adds to it.
        let c = ClientRule { rule: Rule { profile: Some(Profile::Operator), ..Default::default() }, ..Default::default() };
        let r = Rules { client: Some(&c), ..NONE };
        assert!(r.permit(&mcp(), &t, op("ssh_execute"), &a).is_err());
        assert_eq!(r.permit(&mcp(), &t, op("ssh_read_file"), &a).unwrap().reach, Reach::Listed);
        let c = ClientRule { rule: Rule { profile: Some(Profile::Administrator), ..Default::default() }, ..Default::default() };
        assert!(Rules { client: Some(&c), ..NONE }.permit(&mcp(), &target(None), op("ssh_execute"), &a).is_err());
        let c = ClientRule { targets: Some(BTreeSet::new()), ..Default::default() };
        assert!(Rules { client: Some(&c), ..NONE }.permit(&mcp(), &t, op("ssh_system_status"), &a).is_err());
        assert!(Rules { off: &[Category::Commands], ..NONE }.permit(&mcp(), &t, op("ssh_execute"), &a).is_err());
        let mut t = t;
        t.rule.deny.insert("category:files".into());
        assert!(NONE.permit(&mcp(), &t, op("ssh_read_file"), &a).is_err());
        // The group's profile applies where the server has none of its own.
        let group = Rule { profile: Some(Profile::Operator), deny: ["ssh_delete".to_string()].into(), ..Default::default() };
        let r = Rules { group: Some(&group), ..NONE };
        assert!(r.permit(&mcp(), &target(None), op("ssh_read_file"), &a).is_ok());
        assert!(r.permit(&mcp(), &target(Some(Profile::Monitoring)), op("ssh_read_file"), &a).is_err());
        assert!(r.permit(&mcp(), &target(Some(Profile::Administrator)), op("ssh_delete"), &a).is_err());
    }

    #[test]
    fn some_approvals_cannot_be_waived() {
        let args = |v: Value| v.as_object().cloned().unwrap();
        let mut t = target(Some(Profile::Administrator));
        t.rule.auto = ["category:commands", "category:power", "category:files"].map(String::from).into();
        let p = |n: &str, a: Value| NONE.permit(&mcp(), &t, find(n).unwrap(), &args(a)).unwrap().approval;
        assert!(!p("ssh_execute", json!({"command": "id"})));
        assert!(p("ssh_execute", json!({"command": "id", "sudo": true})));
        assert!(p("ssh_reboot", json!({})));
        assert!(!p("ssh_write_file", json!({"overwrite": true})));
        t.rule.auto.clear();
        let p = |n: &str, a: Value| NONE.permit(&mcp(), &t, find(n).unwrap(), &args(a)).unwrap().approval;
        assert!(p("ssh_write_file", json!({"overwrite": true})));
        assert!(!p("ssh_write_file", json!({})));
        t.rule.approve = ["ssh_write_file".to_string()].into();
        assert!(NONE.permit(&mcp(), &t, find("ssh_write_file").unwrap(), &args(json!({}))).unwrap().approval);
    }

    #[test]
    fn full_control_asks_for_nothing() {
        let args = |v: Value| v.as_object().cloned().unwrap();
        // Off by default, and it beats every other rule of the server.
        let mut t = target(None);
        assert!(!t.config.full_control);
        t.config.full_control = true;
        t.rule.approve = ["category:commands".to_string()].into();
        t.rule.deny = ["category:files".to_string()].into();
        for o in OPS.iter().filter(|o| o.manager == Manager::Ssh) {
            for a in [json!({}), json!({"sudo": true, "overwrite": true})] {
                let g = NONE.permit(&mcp(), &t, o, &args(a)).unwrap();
                assert!(g.control && !g.approval && g.reach == Reach::All, "{}", o.name);
            }
        }
        // The same on a Windows computer, a restart included, and not on other devices.
        t.manager = Manager::Windows;
        for o in OPS.iter().filter(|o| o.manager == Manager::Windows) {
            let g = NONE.permit(&mcp(), &t, o, &args(json!({"overwrite": true}))).unwrap();
            assert!(g.control && !g.approval && g.reach == Reach::All, "{}", o.name);
        }
        t.manager = Manager::Synology;
        assert!(NONE.permit(&mcp(), &t, find("windows_powershell").unwrap(), &Default::default()).is_err());
        t.manager = Manager::Ssh;
        // It is for apps. People with the Operator role still need the profile, and administrators still confirm.
        let who = |from| Caller { from, ..mcp() };
        let (sh, a) = (find("ssh_execute").unwrap(), Default::default());
        assert!(NONE.permit(&who(From::Operator), &t, sh, &a).is_err() && NONE.permit(&who(From::Viewer), &t, sh, &a).is_err());
        assert!(NONE.permit(&who(From::Admin), &t, sh, &a).unwrap().approval);
        // The limits of one client and of the whole manager stay.
        let c = ClientRule { rule: Rule { profile: Some(Profile::Operator), ..Default::default() }, ..Default::default() };
        let r = Rules { client: Some(&c), ..NONE };
        assert!(r.permit(&mcp(), &t, sh, &a).is_err());
        assert_eq!(r.permit(&mcp(), &t, find("ssh_read_file").unwrap(), &a).unwrap().reach, Reach::Listed);
        let c = ClientRule { targets: Some(BTreeSet::new()), ..Default::default() };
        assert!(Rules { client: Some(&c), ..NONE }.permit(&mcp(), &t, sh, &a).is_err());
        assert!(Rules { off: &[Category::Commands], ..NONE }.permit(&mcp(), &t, sh, &a).is_err());
        // Never on Windows, whatever is stored.
        let w = Target { config: t.config.clone(), mcp: true, ..Target::blank(Manager::Windows) };
        assert!(NONE.permit(&mcp(), &w, find("windows_powershell").unwrap(), &a).is_err());
        assert!(w.validate().is_err());
    }

    #[test]
    fn custom_includes_what_it_lists() {
        let mut t = target(Some(Profile::Custom));
        t.rule.ops = ["category:monitoring", "ssh_execute"].map(String::from).into();
        let ok = |n| NONE.permit(&mcp(), &t, find(n).unwrap(), &Default::default());
        assert!(ok("ssh_cpu_usage").is_ok() && ok("ssh_job_start").is_err() && ok("ssh_list_services").is_err());
        assert_eq!(ok("ssh_execute").unwrap().reach, Reach::Listed);
        assert!(Rule { deny: ["category:nope".to_string()].into(), ..Default::default() }.validate().is_err());
        assert!(Rule { deny: ["ssh_nope".to_string()].into(), ..Default::default() }.validate().is_err());
    }
}
