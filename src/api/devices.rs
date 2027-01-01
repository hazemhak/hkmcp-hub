//! Every device of every service in one list, and the switch that lets AI apps use it.
use super::*;
use crate::{
    computer, devices,
    devices::SOURCES,
    native::{Manager, Profile, Rule},
};
use serde::Deserialize;
use std::collections::HashMap;

pub fn routes(a: &mut Api) {
    a.tag = "devices";
    a.get("/devices", VIEWER, "Devices of all services, and whether AI apps may use them", list);
    a.post::<Access, _, _>("/devices/access", ADMIN, "device.access", "Let AI apps use devices, or stop that", access);
    a.post::<(), _, _>("/devices/notice/dismiss", ADMIN, "device.notice", "Close the notice about what the update did with AI access", dismiss);
}

async fn list(c: Ctx) -> ApiResult<Json<Value>> {
    let s = &c.hub.gateway.shared;
    let last: HashMap<String, i64> = sqlx::query_as("SELECT target_id,max(ts) FROM native_activity WHERE mcp=1 AND target_id IS NOT NULL GROUP BY target_id")
        .fetch_all(&c.hub.db)
        .await?
        .into_iter()
        .collect();
    let groups: HashMap<String, String> = sqlx::query_as("SELECT id,rule FROM native_groups").fetch_all(&c.hub.db).await?.into_iter().collect();
    let mut all = vec![];
    for (t, _) in s.native.load_targets().await? {
        let group = t.group_id.as_ref().and_then(|g| groups.get(g)).and_then(|r| serde_json::from_str::<Rule>(r).ok()).and_then(|r| r.profile);
        let state = s.native.host(&t.id).map(|h| h.status.lock().unwrap().state);
        all.push(json!({
            "id": t.id, "name": t.name, "service": t.manager.as_str(), "host": t.host, "local": t.local, "enabled": t.enabled, "state": state, "mcp_enabled": t.mcp, "last_mcp_at": last.get(&t.id),
            "permissions": if t.config.full_control { json!("full_control") } else { json!(t.rule.profile.or(group).unwrap_or(Profile::Monitoring)) },
        }));
    }
    for x in s.computers.all().await? {
        let l = s.computers.link(&x.id);
        let p = x.rules.permissions;
        all.push(json!({
            "id": x.id, "name": x.name, "service": "computer", "host": l.as_ref().filter(|_| c.user.role >= Role::Operator).map(|l| l.ip.clone()), "local": false, "enabled": x.enabled && !x.revoked,
            "state": if l.is_some() { "connected" } else { "disconnected" }, "mcp_enabled": x.mcp_enabled, "last_mcp_at": last.get(&x.id),
            "permissions": if p.input { "control" } else { "view" },
        }));
    }
    let on = |service: &str| match Manager::parse(service) {
        Some(m) => s.native.on(m),
        None => c.hub.gateway.server(computer::SERVER_ID).is_some_and(|s| s.up.def.enabled),
    };
    let notice: Option<String> =
        if c.admin() { sqlx::query_scalar("SELECT value FROM settings WHERE key='device_access_notice'").fetch_optional(&c.hub.db).await? } else { None };
    Ok(Json(json!({
        "devices": all,
        "services": SOURCES.iter().map(|x| json!({"id": x.service, "label": x.label, "on": on(x.service)})).collect::<Vec<_>>(),
        "notice": notice.and_then(|n| serde_json::from_str::<Value>(&n).ok()),
    })))
}

#[derive(Deserialize, JsonSchema)]
struct Access {
    ids: Vec<String>,
    enabled: bool,
}
async fn access(c: Ctx, Body(b): Body<Access>) -> ApiResult<Response> {
    if b.ids.is_empty() || b.ids.len() > 1000 {
        return Err(ApiError::bad("Choose 1 to 1000 devices"));
    }
    let names = devices::set(&c.hub.gateway, &b.ids, b.enabled).await?;
    Ok(audited(format!("AI access {}: {}", if b.enabled { "on" } else { "off" }, names.join(", ")), json!({"changed": names.len()})))
}
async fn dismiss(c: Ctx) -> ApiResult<Json<Value>> {
    sqlx::query("DELETE FROM settings WHERE key='device_access_notice'").execute(&c.hub.db).await?;
    Ok(done())
}
