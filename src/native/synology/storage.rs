//! Disks, volumes, pools, shared folders, accounts, backups and snapshots.
use super::super::{Ctx, Fail};
use super::{
    super::{Caller, conn::Host, page, tasks::Plan, text},
    Client, list, num, pick, without_secrets,
};
use futures::{StreamExt, stream};
use serde_json::{Map, Value, json};
use std::sync::Arc;

pub(super) const HOT: i64 = 55;

/// Everything about disks, pools and volumes comes in one answer.
pub(super) async fn load(c: &Client) -> Result<Value, Fail> {
    c.kept("storage", 10, c.call("SYNO.Storage.CGI.Storage", "load_info", 1, &[])).await
}
fn disk(d: &Value) -> Value {
    json!({
        "id": d["id"], "name": d["longName"].as_str().or(d["name"].as_str()), "model": d["model"].as_str().map(str::trim), "vendor": d["vendor"].as_str().map(str::trim), "type": d["diskType"],
        "ssd": d["isSsd"], "size": num(&d["size_total"]), "state": d["status"], "smart": d["smart_status"], "temperature": num(&d["temp"]).filter(|t| *t > 0),
        "bad_sectors": d["exceed_bad_sector_thr"], "short_life": d["below_remain_life_thr"], "remaining_life": d["remain_life"].as_object().map_or_else(|| num(&d["remain_life"]), |r| r.get("value").and_then(num)).filter(|n| *n >= 0), "pool": d["used_by"],
    })
}
fn good(state: &Value) -> bool {
    matches!(
        state.as_str().unwrap_or(""),
        "normal" | "" | "not_use" | "sys_partition_normal" | "initialized" | "safe" | "healthy" | "background" | "data_scrubbing"
    )
}
fn size(v: &Value) -> (i64, i64) {
    (num(&v["size"]["total"]).unwrap_or(0), num(&v["size"]["used"]).unwrap_or(0))
}
pub(super) fn volumes(s: &Value) -> Vec<Value> {
    list(s, "volumes")
        .iter()
        .map(|v| {
            let (total, used) = size(v);
            json!({"id": v["id"], "name": v["display_name"].as_str().or(v["vol_path"].as_str()).or(v["id"].as_str()), "mount": v["vol_path"], "file_system": v["fs_type"], "type": v["device_type"], "pool": v["pool_path"], "state": v["status"],
                "total": total, "used": used, "available": (total - used).max(0), "percent": (total > 0).then(|| (used as f64 * 1000.0 / total as f64).round() / 10.0)})
        })
        .collect()
}
fn pools(s: &Value) -> Vec<Value> {
    list(s, "storagePools")
        .iter()
        .map(|p| {
            let (total, used) = size(p);
            json!({"id": p["id"], "raid": p["device_type"], "state": p["status"], "disks": p["disks"], "total": total, "used": used, "progress": p["progress"], "writable": p["is_writable"]})
        })
        .collect()
}
/// What a person should look at.
pub(super) fn alerts(s: &Value) -> Vec<Value> {
    let mut out = vec![];
    let mut say = |what: &str, name: &Value, text: String, level: &str| out.push(json!({"what": what, "name": name, "level": level, "text": text}));
    for d in list(s, "disks").iter().map(disk) {
        let state = d["state"].as_str().unwrap_or("");
        if !good(&d["state"]) {
            say("disk", &d["name"], format!("state: {state}"), "critical");
        }
        if !good(&d["smart"]) {
            say("disk", &d["name"], format!("S.M.A.R.T.: {}", d["smart"].as_str().unwrap_or("")), "critical");
        }
        if d["bad_sectors"] == true {
            say("disk", &d["name"], "more bad sectors than the limit".into(), "critical");
        }
        if d["short_life"] == true {
            say("disk", &d["name"], "its remaining life is below the limit".into(), "critical");
        }
        if let Some(t) = d["temperature"].as_i64().filter(|t| *t >= HOT) {
            say("disk", &d["name"], format!("{t} °C"), "warning");
        }
    }
    for p in pools(s) {
        if !good(&p["state"]) {
            say("pool", &p["id"], format!("state: {}", p["state"].as_str().unwrap_or("")), "critical");
        }
    }
    for v in volumes(s) {
        if !good(&v["state"]) {
            say("volume", &v["name"], format!("state: {}", v["state"].as_str().unwrap_or("")), "critical");
        }
        match v["percent"].as_f64() {
            Some(p) if p >= 95.0 => say("volume", &v["name"], format!("{p} % full"), "critical"),
            Some(p) if p >= 85.0 => say("volume", &v["name"], format!("{p} % full"), "warning"),
            _ => {}
        }
    }
    out
}

pub(super) async fn shares(c: &Client) -> Result<Vec<Value>, Fail> {
    let v = c
        .call(
            "SYNO.Core.Share",
            "list",
            1,
            &[
                ("shareType", json!("all")),
                ("additional", json!(["hidden", "encryption", "is_aclmode", "recyclebin", "share_quota"])),
                ("offset", json!(0)),
                ("limit", json!(-1)),
            ],
        )
        .await?;
    Ok(list(&v, "shares").iter().map(|s| json!({"name": s["name"], "path": format!("/{}", s["name"].as_str().unwrap_or("")), "description": s["desc"], "volume": s["vol_path"], "hidden": s["hidden"], "encrypted": num(&s["encryption"]).map(|n| n > 0), "recycle_bin": s["enable_recycle_bin"], "usb": s["is_usb_share"]})).collect())
}

/// An account or group name, which ends up in a list that DSM reads.
fn named(s: &str) -> Result<&str, Fail> {
    if s.is_empty() || s.len() > 64 || s.chars().any(|c| c.is_control() || "\"/\\[]:;|=,+*?<>'%@".contains(c)) || s.starts_with(['-', ' ']) || s.ends_with(' ')
    {
        return Err(Fail::invalid(format!("\"{s}\" is not a name that DSM allows")));
    }
    Ok(s)
}
async fn users(c: &Client) -> Result<Vec<Value>, Fail> {
    let v = c
        .call(
            "SYNO.Core.User",
            "list",
            1,
            &[("type", json!("local")), ("offset", json!(0)), ("limit", json!(-1)), ("additional", json!(["email", "description", "expired", "2fa_status"]))],
        )
        .await?;
    Ok(list(&v, "users").iter().map(|u| json!({"name": u["name"], "uid": u["uid"], "description": u["description"], "email": u["email"], "enabled": u["expired"] != "now", "two_factor": u["2fa_status"]})).collect())
}
async fn groups(c: &Client) -> Result<Vec<Value>, Fail> {
    let v = c.call("SYNO.Core.Group", "list", 1, &[("offset", json!(0)), ("limit", json!(-1)), ("name_only", json!(false)), ("type", json!("local"))]).await?;
    Ok(list(&v, "groups").iter().map(|g| pick(g, &["name", "gid", "description"])).collect())
}
/// Accounts that lead to the whole NAS, or that the hub itself uses, are left to people.
fn guarded(c: &Client, name: &str) -> Result<(), Fail> {
    if name.eq_ignore_ascii_case(&c.user) {
        return Err(Fail::new("refused_critical", "The hub itself signs in with this account. Change it in DSM."));
    }
    if ["admin", "guest"].iter().any(|n| name.eq_ignore_ascii_case(n)) {
        return Err(Fail::new("refused_critical", format!("{name} is a built-in account of DSM. Change it there.")));
    }
    Ok(())
}
async fn groups_of(c: &Client, user: &str, join: &[&str], leave: &[&str]) -> Result<(), Fail> {
    c.call("SYNO.Core.User.Group", "join", 1, &[("name", json!(user)), ("join_group", json!(join)), ("leave_group", json!(leave))]).await?;
    Ok(())
}
/// Groups whose members are administrators are changed in DSM only.
fn plain_group(g: &str) -> Result<&str, Fail> {
    if g.eq_ignore_ascii_case("administrators") {
        return Err(Fail::new("refused_critical", "Who is an administrator of the NAS is decided in DSM, not here."));
    }
    named(g)
}
async fn create_user(ctx: &Ctx<'_>, c: &Client, a: &Map<String, Value>) -> Result<Value, Fail> {
    let name = named(text(a, "user"))?;
    guarded(c, name)?;
    let wanted = super::super::texts(a, "groups");
    let join: Vec<&str> = wanted.iter().map(|g| plain_group(g)).collect::<Result<_, _>>()?;
    if users(c).await?.iter().any(|u| u["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(name))) {
        return Err(Fail::new("exists", format!("There is an account {name} already.")));
    }
    let (_, stored, password) = super::super::esxi::credential(ctx.n, text(a, "credential"), &format!("{name} on {}", c.http.name)).await?;
    c.call(
        "SYNO.Core.User",
        "create",
        1,
        &[
            ("name", json!(name)),
            ("password", json!(password)),
            ("description", json!(text(a, "description"))),
            ("email", json!(text(a, "email"))),
            ("expired", json!("normal")),
            ("cannot_chg_passwd", json!(false)),
            ("passwd_never_expire", json!(true)),
            ("notify_by_email", json!(false)),
            ("send_password", json!(false)),
        ],
    )
    .await?;
    let mut v = json!({"user": name, "created": true, "password_stored_as": stored});
    if !join.is_empty()
        && let Err(f) = groups_of(c, name, &join, &[]).await
    {
        v["warning"] = json!(format!("The account is there, but not in the groups: {}", f.message));
    }
    Ok(v)
}
async fn manage_user(c: &Client, a: &Map<String, Value>) -> Result<Value, Fail> {
    let name = named(text(a, "user"))?;
    guarded(c, name)?;
    let all = users(c).await?;
    let u = all
        .iter()
        .find(|u| u["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(name)))
        .ok_or_else(|| Fail::new("not_found", format!("There is no account {name}.")))?;
    let name = u["name"].as_str().unwrap_or(name);
    let set = |enabled: bool, description: Value, email: Value| {
        vec![
            ("name", json!(name)),
            ("new_name", json!(name)),
            ("description", description),
            ("email", email),
            ("expired", json!(if enabled { "normal" } else { "now" })),
        ]
    };
    let on = u["enabled"] == true;
    let action = text(a, "action");
    match action {
        "enable" | "disable" => drop(c.call("SYNO.Core.User", "set", 1, &set(action == "enable", u["description"].clone(), u["email"].clone())).await?),
        "update" => {
            let new = |k: &str| a.get(k).cloned().unwrap_or_else(|| u[k].clone());
            if !a.contains_key("description") && !a.contains_key("email") {
                return Err(Fail::invalid("say what to change: description or email"));
            }
            c.call("SYNO.Core.User", "set", 1, &set(on, new("description"), new("email"))).await?;
        }
        "delete" => drop(c.call("SYNO.Core.User", "delete", 1, &[("name", json!(name))]).await?),
        _ => {
            let g = plain_group(text(a, "group"))?;
            let (join, leave): (&[&str], &[&str]) = if action == "join_group" { (&[g], &[]) } else { (&[], &[g]) };
            groups_of(c, name, join, leave).await?;
        }
    }
    Ok(json!({"user": name, "action": action, "done": true}))
}

fn backup_id(t: &Value) -> Option<i64> {
    num(&t["task_id"]).or_else(|| num(&t["id"]))
}
async fn backups(c: &Client) -> Result<Vec<Value>, Fail> {
    let v = c.call("SYNO.Backup.Task", "list", 1, &[]).await?;
    Ok(list(&v, "task_list").iter().chain(list(&v, "tasks")).cloned().collect())
}
async fn backup(c: &Client, asked: &str) -> Result<(i64, Value), Fail> {
    let all = backups(c).await?;
    let t = all
        .iter()
        .find(|t| t["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(asked)) || backup_id(t).is_some_and(|i| i.to_string() == asked))
        .ok_or_else(|| Fail::new("not_found", format!("There is no backup task \"{asked}\".")))?;
    Ok((backup_id(t).ok_or_else(|| Fail::new("synology", "The backup task has no id."))?, t.clone()))
}
async fn backup_state(c: &Client, id: i64) -> Result<Value, Fail> {
    let more = json!(["last_bkp_time", "next_bkp_time", "last_bkp_result", "is_modified", "last_bkp_progress"]);
    c.call("SYNO.Backup.Task", "status", 1, &[("task_id", json!(id)), ("blOnline", json!(false)), ("additional", more)]).await
}
fn backup_view(t: &Value, s: Option<&Value>) -> Value {
    let none = Value::Null;
    let s = s.unwrap_or(&none);
    json!({"id": backup_id(t), "name": t["name"], "type": t["type"].as_str().or(t["data_type"].as_str()), "target_type": t["target_type"], "state": s["status"].as_str().or(s["state"].as_str()).or(t["status"].as_str()).or(t["state"].as_str()),
        "last_time": s["last_bkp_time"], "last_result": s["last_bkp_result"], "next_time": s["next_bkp_time"], "progress": s["progress"].as_object().map(|p| json!(p)).or_else(|| s.get("last_bkp_progress").cloned())})
}

async fn snapshots(c: &Client, share: &str, offset: i64, limit: i64) -> Result<Value, Fail> {
    c.call(
        "SYNO.Core.Share.Snapshot",
        "list",
        2,
        &[("name", json!(share)), ("additional", json!(["desc", "lock", "schedule_snapshot"])), ("offset", json!(offset)), ("limit", json!(limit))],
    )
    .await
}

async fn run_inner(ctx: &Ctx<'_>, c: &Arc<Client>, op: &str, a: &Map<String, Value>) -> Result<Value, Fail> {
    let n = |k: &str, d: i64| a.get(k).and_then(Value::as_i64).unwrap_or(d);
    Ok(match op {
        "list_disks" => json!({"disks": list(&load(c).await?, "disks").iter().map(disk).collect::<Vec<_>>()}),
        "disk_temperature" => {
            json!({"disks": list(&load(c).await?, "disks").iter().map(|d| json!({"name": disk(d)["name"], "celsius": num(&d["temp"]).filter(|t| *t > 0)})).collect::<Vec<_>>(), "warning_from": HOT})
        }
        "disk_health" => {
            let s = load(c).await?;
            let bad: Vec<Value> = alerts(&s).into_iter().filter(|x| x["what"] == "disk").collect();
            json!({"healthy": bad.is_empty(), "disks": list(&s, "disks").len(), "problems": bad})
        }
        "smart_status" => {
            let s = load(c).await?;
            let asked = text(a, "disk");
            let d = list(&s, "disks")
                .iter()
                .find(|d| [&d["id"], &d["name"], &d["longName"], &d["device"]].iter().any(|v| v.as_str().is_some_and(|v| v.eq_ignore_ascii_case(asked))))
                .ok_or_else(|| Fail::new("not_found", format!("There is no disk \"{asked}\".")))?;
            let mut v = c.call("SYNO.Core.Storage.Disk", "get_smart_info", 1, &[("device", d["device"].clone())]).await?;
            without_secrets(&mut v);
            json!({"disk": disk(d), "values": v})
        }
        "list_volumes" => json!({"volumes": volumes(&load(c).await?)}),
        "storage_pools" => json!({"pools": pools(&load(c).await?)}),
        "raid_status" => {
            json!({"pools": pools(&load(c).await?).iter().map(|p| { let mut v = pick(p, &["id", "raid", "state", "progress", "disks"]); v["healthy"] = json!(good(&p["state"])); v }).collect::<Vec<_>>()})
        }
        "storage_usage" => {
            json!({"volumes": volumes(&load(c).await?).iter().map(|v| pick(v, &["name", "total", "used", "available", "percent", "state"])).collect::<Vec<_>>()})
        }
        "storage_alerts" => {
            let l = alerts(&load(c).await?);
            json!({"ok": l.is_empty(), "alerts": l})
        }
        "list_shared_folders" => page("folders", shares(c).await?, a, 200),
        "list_users" => page("users", users(c).await?, a, 200),
        "list_groups" if !text(a, "group").is_empty() => {
            let g = named(text(a, "group"))?;
            let v = c.call("SYNO.Core.Group.Member", "list", 1, &[("group", json!(g)), ("ingroup", json!(true))]).await?;
            page("members", list(&v, "users").iter().map(|u| pick(u, &["name", "uid", "description"])).collect(), a, 200)
        }
        "list_groups" => page("groups", groups(c).await?, a, 200),
        "create_user" => create_user(ctx, c, a).await?,
        "manage_user" => manage_user(c, a).await?,
        "folder_permissions" => {
            let share = share_of(c, text(a, "share")).await?;
            let kind = if text(a, "kind") == "groups" { "local_group" } else { "local_user" };
            let v = c
                .call(
                    "SYNO.Core.Share.Permission",
                    "list",
                    1,
                    &[
                        ("name", json!(share)),
                        ("offset", json!(n("offset", 0))),
                        ("limit", json!(n("limit", 200))),
                        ("action", json!("enum")),
                        ("is_unite_permission", json!(false)),
                        ("with_inherit", json!(true)),
                        ("user_group_type", json!(kind)),
                    ],
                )
                .await?;
            let access = |p: &Value| {
                if p["is_deny"] == true {
                    "deny"
                } else if p["is_writable"] == true {
                    "write"
                } else if p["is_readonly"] == true {
                    "read"
                } else if p["is_custom"] == true {
                    "custom"
                } else {
                    "none"
                }
            };
            let l: Vec<Value> = list(&v, "items").iter().map(|p| json!({"name": p["name"], "access": access(p), "from_groups": p["inherit"].as_str().filter(|i| *i != "-"), "administrator": p["is_admin"]})).collect();
            json!({"share": share, "kind": if kind == "local_group" { "groups" } else { "users" }, "total": v["total"], "permissions": l})
        }
        "set_folder_permission" => {
            let share = share_of(c, text(a, "share")).await?;
            let (name, group, access) = (named(text(a, "name"))?, text(a, "kind") == "groups", text(a, "access"));
            if name.eq_ignore_ascii_case("administrators") || name.eq_ignore_ascii_case(&c.user) {
                return Err(Fail::new("refused_critical", "Change the rights of administrators and of the hub's own account in DSM."));
            }
            let known = if group { groups(c).await? } else { users(c).await? };
            if !known.iter().any(|x| x["name"] == name) {
                return Err(Fail::new("not_found", format!("There is no {} {name}.", if group { "group" } else { "account" })));
            }
            let p = json!([{"name": name, "is_readonly": access == "read", "is_writable": access == "write", "is_deny": access == "deny", "is_custom": false}]);
            c.call(
                "SYNO.Core.Share.Permission",
                "set",
                1,
                &[("name", json!(share)), ("user_group_type", json!(if group { "local_group" } else { "local_user" })), ("permissions", p)],
            )
            .await?;
            json!({"share": share, "name": name, "access": access, "done": true})
        }
        "list_backup_tasks" => {
            let all = backups(c).await?;
            let l: Vec<Value> = stream::iter(all.into_iter().map(|t| async move {
                let s = match backup_id(&t) {
                    Some(i) => backup_state(c, i).await.ok(),
                    None => None,
                };
                backup_view(&t, s.as_ref())
            }))
            .buffered(4)
            .collect()
            .await;
            json!({"tasks": l})
        }
        "backup_status" => {
            let (id, t) = backup(c, text(a, "task")).await?;
            backup_view(&t, Some(&backup_state(c, id).await?))
        }
        "start_backup" => {
            let (id, t) = backup(c, text(a, "task")).await?;
            c.call("SYNO.Backup.Task", "backup", 1, &[("task_id", json!(id))]).await?;
            json!({"task": t["name"], "started": true, "note": "Ask for its status to see how far it is."})
        }
        "backup_history" => {
            let (id, t) = backup(c, text(a, "task")).await?;
            let v = c
                .call("SYNO.Backup.Version", "list", 2, &[("task_id", json!(id)), ("offset", json!(n("offset", 0))), ("limit", json!(n("limit", 50)))])
                .await?;
            let l = [list(&v, "version_info_list"), list(&v, "version_list"), list(&v, "versions")].into_iter().find(|l| !l.is_empty()).unwrap_or(&[]);
            json!({"task": t["name"], "total": v["total"], "versions": l})
        }
        "backup_destination" => {
            let (id, t) = backup(c, text(a, "task")).await?;
            let mut v = c.call("SYNO.Backup.Repository", "get", 1, &[("task_id", json!(id))]).await?;
            without_secrets(&mut v);
            json!({"task": t["name"], "destination": v})
        }
        "list_snapshots" => {
            let share = share_of(c, text(a, "share")).await?;
            let v = snapshots(c, &share, n("offset", 0), n("limit", 100)).await?;
            json!({"share": share, "total": v["total"], "snapshots": list(&v, "snapshots")})
        }
        "snapshot_status" => {
            let all: Vec<String> = shares(c).await?.iter().filter_map(|s| s["name"].as_str().map(str::to_string)).collect();
            let l: Vec<Value> = stream::iter(all.into_iter().map(|s| async move {
                match snapshots(c, &s, 0, -1).await {
                    Ok(v) => {
                        // Their names are times, so the largest is the newest.
                        let newest = list(&v, "snapshots").iter().filter_map(|x| x["time"].as_str()).max().map(str::to_string);
                        json!({"share": s, "snapshots": num(&v["total"]).unwrap_or(list(&v, "snapshots").len() as i64), "newest": newest})
                    }
                    Err(f) => json!({"share": s, "error": f.message}),
                }
            }))
            .buffered(4)
            .collect()
            .await;
            json!({"folders": l})
        }
        "update_package" => update_package(ctx.n, ctx.caller, ctx.h, c, text(a, "package")).await?,
        _ => return Err(Fail::invalid("unknown operation")),
    })
}
/// The shared folder with its exact name.
async fn share_of(c: &Client, asked: &str) -> Result<String, Fail> {
    let asked = asked.trim_matches('/');
    shares(c)
        .await?
        .iter()
        .filter_map(|s| s["name"].as_str())
        .find(|s| s.eq_ignore_ascii_case(asked))
        .map(str::to_string)
        .ok_or_else(|| Fail::new("not_found", format!("There is no shared folder \"{asked}\".")))
}

/// Updates from Synology's own list only, and looks at the version afterwards instead of believing the answer.
async fn update_package(n: &Arc<super::super::Native>, who: &Caller, h: &Arc<Host>, c: &Arc<Client>, asked: &str) -> Result<Value, Fail> {
    let p = super::system::package(c, asked).await?;
    let id = p["id"].as_str().unwrap_or("").to_string();
    let offers = super::system::offers(c).await?;
    let new = offers
        .get(&id)
        .cloned()
        .ok_or_else(|| Fail::new("unsupported", "Synology's Package Center has no such package. Packages of others are updated in DSM."))?;
    let old = p["version"].as_str().unwrap_or("").to_string();
    if new == old {
        return Ok(json!({"package": id, "version": old, "note": "It is up to date."}));
    }
    let volume = c
        .call("SYNO.Core.Package.Setting.Volume", "get", 1, &[])
        .await
        .ok()
        .and_then(|v| v["default_vol"].as_str().map(str::to_string))
        .unwrap_or_else(|| "/volume1".into());
    let plan = Plan {
        kind: "synology_update",
        title: format!("Update {id} on {}", c.http.name),
        hosts: std::slice::from_ref(h),
        input: json!({"package": id, "from": old, "to": new}),
    };
    let c = c.clone();
    n.begin(who, plan, move |p| async move {
        p.step("Downloading and installing", 5).await?;
        let r = c
            .call(
                "SYNO.Core.Package.Installation",
                "upgrade",
                1,
                &[
                    ("name", json!(id)),
                    ("blqinst", json!(true)),
                    ("volume_path", json!(volume)),
                    ("is_syno", json!(true)),
                    ("beta", json!(false)),
                    ("installrunpackage", json!(true)),
                ],
            )
            .await?;
        let task = r["taskid"].as_str().or(r["task_id"].as_str()).unwrap_or("").to_string();
        let until = tokio::time::Instant::now() + std::time::Duration::from_secs(1800);
        loop {
            p.check()?;
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            // The package list tells the truth. The state of the work only tells how far it is.
            let now = super::system::package(&c, &id).await.ok().and_then(|x| x["version"].as_str().map(str::to_string));
            if now.as_ref().is_some_and(|v| *v != old) {
                return Ok(json!({"package": id, "from": old, "version": now}));
            }
            if !task.is_empty()
                && let Ok(s) = c.call("SYNO.Core.Package.Installation", "status", 1, &[("task_id", json!(task))]).await
                && let Some(f) = s["progress"].as_f64()
            {
                p.percent(5 + (f.clamp(0.0, 1.0) * 85.0) as i64);
            }
            if tokio::time::Instant::now() > until {
                return Err(Fail::new("timeout", format!("{id} still has the version {old} after 30 minutes. Look into Package Center.")));
            }
        }
    })
    .await
}

pub(super) async fn run(ctx: &Ctx<'_>, c: &Arc<Client>, op: &str, a: &Map<String, Value>) -> Option<Result<Value, Fail>> {
    let mine = matches!(
        op,
        "list_disks"
            | "disk_temperature"
            | "disk_health"
            | "smart_status"
            | "list_volumes"
            | "storage_pools"
            | "raid_status"
            | "storage_usage"
            | "storage_alerts"
            | "list_shared_folders"
            | "list_users"
            | "list_groups"
            | "create_user"
            | "manage_user"
            | "folder_permissions"
            | "set_folder_permission"
            | "list_backup_tasks"
            | "backup_status"
            | "start_backup"
            | "backup_history"
            | "backup_destination"
            | "list_snapshots"
            | "snapshot_status"
            | "update_package"
    );
    if !mine {
        return None;
    }
    Some(Box::pin(run_inner(ctx, c, op, a)).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn problems_are_found() {
        let s = json!({
            "disks": [
                {"id": "sata1", "longName": "Drive 1", "status": "normal", "smart_status": "normal", "temp": 41, "size_total": "4000787030016"},
                {"id": "sata2", "longName": "Drive 2", "status": "normal", "smart_status": "normal", "temp": 60, "exceed_bad_sector_thr": true},
            ],
            "storagePools": [{"id": "reuse_1", "device_type": "raid_5", "status": "degrade", "size": {"total": "10", "used": "5"}, "disks": ["sata1"]}],
            "volumes": [{"id": "volume_1", "vol_path": "/volume1", "status": "normal", "size": {"total": "1000", "used": "960"}}, {"id": "volume_2", "status": "normal", "size": {"total": "1000", "used": "100"}}],
        });
        let l: Vec<String> =
            alerts(&s).iter().map(|x| format!("{} {} {}", x["what"].as_str().unwrap(), x["name"].as_str().unwrap(), x["level"].as_str().unwrap())).collect();
        assert_eq!(l, ["disk Drive 2 critical", "disk Drive 2 warning", "pool reuse_1 critical", "volume /volume1 critical"]);
        assert_eq!(disk(&s["disks"][0])["size"], 4_000_787_030_016i64);
        assert_eq!((volumes(&s)[0]["percent"].as_f64(), volumes(&s)[0]["available"].as_i64()), (Some(96.0), Some(40)));
    }

    #[test]
    fn names() {
        for ok in ["anna", "anna.b", "Anna B"] {
            named(ok).unwrap();
        }
        for bad in ["", "-x", "a/b", "a\"b", "a\nb", "x@y", "a "] {
            assert!(named(bad).is_err(), "{bad}");
        }
        assert!(plain_group("Administrators").is_err() && plain_group("media").is_ok());
    }
}
