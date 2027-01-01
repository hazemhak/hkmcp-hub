//! Containers, images and Compose projects of Container Manager.
use super::{
    super::{Ctx, Fail, page, tasks::Plan, text},
    Client, files, list, num,
};
use crate::logs::redact;
use serde_json::{Map, Value, json};
use std::{sync::Arc, time::Duration};

const CONTAINER: &str = "SYNO.Docker.Container";
const IMAGE: &str = "SYNO.Docker.Image";
const PROJECT: &str = "SYNO.Docker.Project";
/// Hosts of images that take no name of a registry.
const HUB: &str = "https://registry.hub.docker.com";

async fn containers(c: &Client) -> Result<Vec<Value>, Fail> {
    Ok(list(&c.call(CONTAINER, "list", 1, &[("limit", json!(-1)), ("offset", json!(0)), ("type", json!("all"))]).await?, "containers").to_vec())
}
fn name_of(x: &Value) -> &str {
    x["name"].as_str().unwrap_or("").trim_start_matches('/')
}
fn running(x: &Value) -> bool {
    x["State"]["Running"] == true || x["status"] == "running"
}
fn container_view(x: &Value) -> Value {
    json!({"name": name_of(x), "image": x["image"], "state": x["status"].as_str().or(x["State"]["Status"].as_str()), "running": running(x), "health": x["State"]["Health"]["Status"],
        "started_at": x["State"]["StartedAt"], "exit_code": if running(x) { Value::Null } else { x["State"]["ExitCode"].clone() }, "project": x["Labels"]["com.docker.compose.project"], "package": x["is_package"]})
}
async fn container(c: &Client, asked: &str) -> Result<Value, Fail> {
    containers(c)
        .await?
        .into_iter()
        .find(|x| name_of(x) == asked.trim_start_matches('/') || x["id"] == asked)
        .ok_or_else(|| Fail::new("not_found", format!("There is no container \"{asked}\".")))
}
fn shown(d: &Value) -> Value {
    let (conf, host) = (&d["Config"], &d["HostConfig"]);
    // Only the names: what an environment holds is often a password.
    let env: Vec<&str> = list(conf, "Env").iter().filter_map(|e| e.as_str()).map(|e| e.split('=').next().unwrap_or("")).collect();
    json!({
        "image": conf["Image"], "command": conf["Cmd"], "entrypoint": conf["Entrypoint"], "environment_names": env, "working_directory": conf["WorkingDir"],
        "ports": host["PortBindings"], "folders": d["Mounts"].as_array().map(|m| m.iter().map(|x| json!({"from": x["Source"], "to": x["Destination"], "writable": x["RW"]})).collect::<Vec<_>>()).or_else(|| Some(list(host, "Binds").to_vec())),
        "networks": d["NetworkSettings"]["Networks"].as_object().map(|o| o.iter().map(|(k, v)| json!({"name": k, "ip": v["IPAddress"]})).collect::<Vec<_>>()),
        "restart": host["RestartPolicy"]["Name"], "privileged": host["Privileged"], "network_mode": host["NetworkMode"], "memory_limit": num(&host["Memory"]).filter(|m| *m > 0),
    })
}
async fn control(c: &Client, a: &Map<String, Value>, method: &str) -> Result<Value, Fail> {
    let x = container(c, text(a, "container")).await?;
    let name = name_of(&x).to_string();
    c.call_for(CONTAINER, method, 1, &[("name", json!(name))], Duration::from_secs(120)).await?;
    let now = container(c, &name).await?;
    if running(&now) == (method == "stop") {
        return Err(Fail::new(
            "wrong_state",
            format!("The NAS answered, but the container is {}. Its log may say why.", now["status"].as_str().unwrap_or("in another state")),
        ));
    }
    Ok(container_view(&now))
}

/// `registry/name:tag` in parts: the registry, the repository and the tag.
fn image_parts(s: &str) -> Result<(String, String, String), Fail> {
    let bad = || Fail::invalid(format!("\"{s}\" is not the name of an image"));
    if s.is_empty()
        || s.contains('@')
        || !s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | ':' | '.' | '-' | '_'))
        || s.starts_with(['-', '/', '.'])
    {
        return Err(bad());
    }
    let (name, tag) = match s.rsplit_once(':') {
        Some((n, t)) if !t.contains('/') => (n, t),
        _ => (s, "latest"),
    };
    let (registry, repo) = match name.split_once('/') {
        Some((r, rest)) if r.contains(['.', ':']) || r == "localhost" => {
            (if matches!(r, "docker.io" | "index.docker.io") { HUB.to_string() } else { format!("https://{r}") }, rest)
        }
        _ => (HUB.to_string(), name),
    };
    if repo.is_empty() || tag.is_empty() {
        return Err(bad());
    }
    Ok((registry, repo.into(), tag.into()))
}
async fn has_image(c: &Client, repo: &str, tag: &str) -> Result<Option<Value>, Fail> {
    let v = c.call(IMAGE, "list", 1, &[("limit", json!(-1)), ("offset", json!(0)), ("show_dsm", json!(false))]).await?;
    Ok(list(&v, "images")
        .iter()
        .find(|i| i["repository"].as_str().is_some_and(|r| r == repo || r.ends_with(&format!("/{repo}"))) && list(i, "tags").iter().any(|t| t == tag))
        .cloned())
}
async fn pull(ctx: &Ctx<'_>, c: &Arc<Client>, a: &Map<String, Value>) -> Result<Value, Fail> {
    let (registry, repo, tag) = image_parts(text(a, "image"))?;
    let before = has_image(c, &repo, &tag).await?;
    let plan = Plan {
        kind: "synology_pull",
        title: format!("Download {repo}:{tag} on {}", c.http.name),
        hosts: std::slice::from_ref(ctx.h),
        input: json!({"image": text(a, "image")}),
    };
    let c = c.clone();
    ctx.n
        .begin(ctx.caller, plan, move |p| async move {
            p.step("Downloading", 5).await?;
            let v = c.call(IMAGE, "pull_start", 1, &[("repository", json!(repo)), ("tag", json!(tag)), ("registry", json!(registry))]).await?;
            let id = v["task_id"].as_str().unwrap_or("").to_string();
            let until = tokio::time::Instant::now() + Duration::from_secs(3600);
            loop {
                p.check()?;
                tokio::time::sleep(Duration::from_secs(2)).await;
                let s = c.call(IMAGE, "pull_status", 1, &[("task_id", json!(id))]).await?;
                if let Some(f) = s["progress"].as_f64().or(s["percent"].as_f64()) {
                    p.percent(5 + (if f <= 1.0 { f * 90.0 } else { f.min(100.0) * 0.9 }) as i64);
                }
                if s["finished"] == true || s["status"] == "finished" || s["is_finished"] == true {
                    break;
                }
                if tokio::time::Instant::now() > until {
                    return Err(Fail::new("timeout", "The download did not end within an hour."));
                }
            }
            // The list decides, not the answer.
            let now = has_image(&c, &repo, &tag).await?.ok_or_else(|| Fail::new("synology", format!("The NAS could not download {repo}:{tag}. Check its name.")))?;
            Ok(json!({"image": format!("{repo}:{tag}"), "id": now["id"], "size": now["size"], "changed": before.as_ref().is_none_or(|b| b["id"] != now["id"]), "note": "Containers use it after they are made again."}))
        })
        .await
}

// ---- compose ----

/// What a compose file may not do, unless an administrator allowed it for the device.
struct Rules<'a> {
    privileged: bool,
    /// Folders that containers may see. Nothing when there is no limit.
    roots: Option<&'a [String]>,
    /// The project's own folder, for relative paths.
    home: &'a str,
}
/// Reads a compose file and looks for everything that would give a container rights over the NAS itself. Returns the
/// names of its services.
fn check_compose(src: &str, r: &Rules<'_>) -> Result<Vec<String>, Fail> {
    let no = |why: String| Fail::new("refused_compose", why);
    let doc: serde_yaml_ng::Value = serde_yaml_ng::from_str(src).map_err(|e| Fail::invalid(format!("The compose file cannot be read: {e}")))?;
    let mut doc = doc;
    doc.apply_merge().map_err(|e| Fail::invalid(format!("The compose file cannot be read: {e}")))?;
    let doc: Value = serde_json::to_value(&doc).map_err(|_| Fail::invalid("The compose file has keys that are not text"))?;
    let services = doc["services"].as_object().filter(|s| !s.is_empty()).ok_or_else(|| Fail::invalid("The compose file has no services"))?;
    if !doc["include"].is_null() {
        return Err(no("include reads other files that cannot be checked. Put everything into one file.".into()));
    }
    let path = |what: &str, p: &str| -> Result<(), Fail> {
        if p.contains('$') {
            return Err(no(format!("{what}: {p} depends on a variable, so it cannot be checked. Write the folder out.")));
        }
        let inner = if let Some(rest) = p.strip_prefix("./").or((p == ".").then_some("")) {
            format!("{}/{rest}", r.home.trim_end_matches('/'))
        } else if p.starts_with('/') {
            match files::of_real(p) {
                Some(s) => s,
                None if r.privileged => return Ok(()),
                None => {
                    return Err(no(format!(
                        "{what}: {p} is a folder of DSM itself. Containers only get folders inside shared folders, such as /volume1/docker/app."
                    )));
                }
            }
        } else {
            return Err(no(format!("{what}: write {p} as a full path such as /volume1/docker/app, or start it with ./")));
        };
        let inner = files::parse(&inner).map_err(|f| no(format!("{what}: {}", f.message)))?;
        if inner == "/" || files::split(&inner).0 == "/" && !r.privileged && r.roots.is_some() && r.roots.is_some_and(|l| !l.contains(&inner)) {
            return Err(no(format!("{what}: {p} is not inside an allowed folder.")));
        }
        match r.roots {
            Some(l) if !l.iter().any(|x| files::within(x, &inner)) => Err(no(format!("{what}: {p} is outside the allowed folders of this device."))),
            _ => Ok(()),
        }
    };
    let text_list = |v: &Value| -> Vec<String> {
        match v {
            Value::Array(l) => l.iter().map(|x| x.as_str().map_or_else(|| x.to_string(), str::to_string)).collect(),
            Value::String(s) => vec![s.clone()],
            _ => vec![],
        }
    };
    for (name, s) in services {
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) {
            return Err(Fail::invalid(format!("\"{name}\" is not a name for a service")));
        }
        let Some(o) = s.as_object() else { return Err(Fail::invalid(format!("The service {name} is empty"))) };
        if !o.contains_key("image") && !o.contains_key("build") {
            return Err(Fail::invalid(format!("The service {name} needs an image")));
        }
        for k in ["extends", "credential_spec", "provider", "develop"] {
            if o.contains_key(k) {
                return Err(no(format!("{name}: {k} cannot be checked, so it is not allowed.")));
            }
        }
        if !r.privileged {
            // Anything but a plain "false" counts as yes, because it may be a variable.
            if o.get("privileged").is_some_and(|v| *v != json!(false)) {
                return Err(no(format!("{name}: privileged gives the container the whole NAS. An administrator can allow it in the device's settings.")));
            }
            for k in [
                "cap_add",
                "devices",
                "device_cgroup_rules",
                "security_opt",
                "cgroup_parent",
                "userns_mode",
                "cgroup",
                "sysctls",
                "gpus",
                "runtime",
                "use_api_socket",
                "group_add",
                "volumes_from",
                "post_start",
                "pre_stop",
            ] {
                let harmless = k == "security_opt"
                    && text_list(&o.get(k).cloned().unwrap_or_default())
                        .iter()
                        .all(|v| matches!(v.replace('=', ":").as_str(), "no-new-privileges:true" | "no-new-privileges"));
                if o.get(k).is_some_and(|v| !v.is_null() && *v != json!([])) && !harmless {
                    return Err(no(format!(
                        "{name}: {k} gives the container rights over the NAS itself. An administrator can allow it in the device's settings."
                    )));
                }
            }
            for k in ["pid", "ipc", "uts", "network_mode"] {
                let v = o.get(k).and_then(Value::as_str).unwrap_or("");
                if v == "host" || v.contains('$') || v.starts_with("container:") {
                    return Err(no(format!(
                        "{name}: {k}: {v} joins the container with the NAS or with others. An administrator can allow it in the device's settings."
                    )));
                }
            }
        }
        for v in list(s, "volumes") {
            match v {
                Value::String(t) => {
                    let from = t.split(':').next().unwrap_or("");
                    // A name without a slash is a volume that Docker looks after.
                    if from.contains('$') || t.contains(':') && from.contains(['/', '.', '~']) {
                        path(name, from)?;
                    }
                }
                Value::Object(m) => {
                    let kind = m.get("type").and_then(Value::as_str).unwrap_or("bind");
                    if kind == "bind" {
                        path(name, m.get("source").and_then(Value::as_str).unwrap_or("$"))?;
                    } else if !matches!(kind, "volume" | "tmpfs") && !r.privileged {
                        return Err(no(format!("{name}: a volume of the type {kind} is not allowed.")));
                    }
                }
                _ => return Err(Fail::invalid(format!("{name}: a volume cannot be read"))),
            }
        }
        let mut more: Vec<String> = match o.get("env_file") {
            Some(Value::Array(l)) => l.iter().map(|x| x.as_str().or(x["path"].as_str()).unwrap_or("$").to_string()).collect(),
            Some(v) => text_list(v),
            None => vec![],
        };
        match o.get("build") {
            Some(Value::String(b)) => more.push(b.clone()),
            Some(Value::Object(b)) => {
                if b.keys().any(|k| !matches!(k.as_str(), "context" | "dockerfile" | "args" | "target")) {
                    return Err(no(format!("{name}: build may only have context, dockerfile, args and target.")));
                }
                more.push(b.get("context").and_then(Value::as_str).unwrap_or(".").to_string());
            }
            _ => {}
        }
        for p in more {
            path(name, if p.starts_with(['/', '.']) || p.contains('$') { p.clone() } else { format!("./{p}") }.as_str())?;
        }
    }
    for (k, v) in doc["volumes"].as_object().into_iter().flatten() {
        // The local driver can bind any folder through its options.
        if v["driver_opts"].as_object().is_some_and(|o| !o.is_empty()) && !r.privileged {
            return Err(no(format!("The volume {k} has driver_opts, which can reach folders outside the allowed ones.")));
        }
    }
    for (k, v) in doc["networks"].as_object().into_iter().flatten() {
        // The network of the NAS itself also goes by its name.
        let name = v["name"].as_str().unwrap_or(k);
        if !r.privileged && (name == "host" || name.contains('$') || v["driver"].as_str().is_some_and(|d| d == "host" || d.contains('$'))) {
            return Err(no(format!(
                "The network {k} joins containers with the NAS or cannot be checked. An administrator can allow it in the device's settings."
            )));
        }
    }
    for kind in ["secrets", "configs"] {
        for (k, v) in doc[kind].as_object().into_iter().flatten() {
            if let Some(f) = v["file"].as_str() {
                path(k, if f.starts_with(['/', '.']) { f.to_string() } else { format!("./{f}") }.as_str())?;
            }
        }
    }
    Ok(services.keys().cloned().collect())
}

async fn projects(c: &Client) -> Result<Vec<Value>, Fail> {
    let v = c.call(PROJECT, "list", 1, &[]).await?;
    // An object with the ids as names.
    Ok(v.as_object().map(|o| o.values().filter(|p| p.is_object()).cloned().collect()).or_else(|| v.as_array().cloned()).unwrap_or_default())
}
fn project_view(p: &Value) -> Value {
    json!({"id": p["id"], "name": p["name"], "state": p["status"], "path": p["share_path"].as_str().map(str::to_string).or_else(|| files::of_real(p["path"].as_str().unwrap_or(""))), "containers": list(p, "containerIds").len(), "changed_at": p["updated_at"], "package": p["is_package"]})
}
async fn project(c: &Client, asked: &str) -> Result<Value, Fail> {
    projects(c)
        .await?
        .into_iter()
        .find(|p| p["id"] == asked || p["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(asked)))
        .ok_or_else(|| Fail::new("not_found", format!("There is no project \"{asked}\".")))
}
async fn project_control(ctx: &Ctx<'_>, c: &Client, a: &Map<String, Value>, op: &str) -> Result<Value, Fail> {
    let p = project(c, text(a, "project")).await?;
    if p["is_package"] == true {
        return Err(Fail::new("refused_critical", "This project belongs to a package. Start and stop the package instead."));
    }
    let id = p["id"].clone();
    if op != "stop_project" && !ctx.admin() {
        // Its file may have been changed since, also with the tools for files.
        let home = p["share_path"].as_str().map(str::to_string).or_else(|| files::of_real(p["path"].as_str().unwrap_or(""))).unwrap_or_default();
        let content = c.call(PROJECT, "get", 1, &[("id", id.clone())]).await?["content"].as_str().map(str::to_string);
        let content = content.ok_or_else(|| {
            Fail::new(
                "refused_compose",
                "The compose file of this project could not be read, so it was not checked. An administrator can start the project in the dashboard.",
            )
        })?;
        let roots = files::roots(ctx);
        check_compose(&content, &Rules { privileged: ctx.h.target.load().config.privileged_containers, roots: roots.as_deref(), home: &home })?;
    }
    let steps: &[&str] = match op {
        "start_project" => &["start"],
        "stop_project" => &["stop"],
        _ => &["stop", "start"],
    };
    for s in steps {
        c.call_for(PROJECT, s, 1, &[("id", id.clone())], Duration::from_secs(300)).await?;
    }
    Ok(project_view(&project(c, id.as_str().unwrap_or("")).await?))
}

/// The state of every container of a project, from Docker itself.
async fn members(c: &Client, project: &str) -> Result<Vec<Value>, Fail> {
    Ok(containers(c)
        .await?
        .iter()
        .filter(|x| x["Labels"]["com.docker.compose.project"].as_str().is_some_and(|p| p.eq_ignore_ascii_case(project)))
        .map(container_view)
        .collect())
}

async fn deploy(ctx: &Ctx<'_>, c: &Arc<Client>, a: &Map<String, Value>, new: bool) -> Result<Value, Fail> {
    let content = text(a, "compose").to_string();
    if content.contains("[redacted]") {
        // The file was read here before, where secrets are taken out. Saving it would destroy them on the NAS.
        return Err(Fail::invalid(
            "The compose file still has [redacted] in place of a secret. Write the real value, or a variable that the .env file of the project sets",
        ));
    }
    let t = ctx.h.target.load_full();
    let (name, home, id) = if new {
        let name = text(a, "name").to_string();
        if name.is_empty()
            || !name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_'))
            || !name.as_bytes()[0].is_ascii_alphanumeric()
        {
            return Err(Fail::invalid("The name of a project has small letters, digits, - and _"));
        }
        if projects(c).await?.iter().any(|p| p["name"] == name.as_str()) {
            return Err(Fail::new("exists", format!("There is a project {name} already. Update it instead.")));
        }
        let home = files::allowed(ctx, c, text(a, "path")).await?;
        if files::split(&home).0 == "/" {
            return Err(Fail::invalid("Use a folder inside a shared folder, such as /docker/app"));
        }
        (name, home, None)
    } else {
        let p = project(c, text(a, "project")).await?;
        if p["is_package"] == true {
            return Err(Fail::new("refused_critical", "This project belongs to a package."));
        }
        let home = project_view(&p)["path"].as_str().unwrap_or("").to_string();
        let home = files::allowed(ctx, c, &home).await?;
        (p["name"].as_str().unwrap_or("").to_string(), home, Some(p["id"].clone()))
    };
    let roots = files::roots(ctx);
    let services = check_compose(&content, &Rules { privileged: t.config.privileged_containers, roots: roots.as_deref(), home: &home })?;
    if new && files::must_be_folder(ctx, c, &home).await.is_err() {
        files::make_folder(ctx, c, &home).await?;
    }
    let plan = Plan {
        kind: "synology_compose",
        title: format!("{} {name} on {}", if new { "Deploy" } else { "Update" }, t.name),
        hosts: std::slice::from_ref(ctx.h),
        input: json!({"project": name, "services": services}),
    };
    let c = c.clone();
    ctx.n
        .begin(ctx.caller, plan, move |p| async move {
            let (id, old) = match id {
                Some(id) => {
                    p.step("Saving the new file", 5).await?;
                    let old = c.call(PROJECT, "get", 1, &[("id", id.clone())]).await?["content"].as_str().map(str::to_string);
                    c.call(PROJECT, "update", 1, &[("id", id.clone()), ("content", json!(content))]).await?;
                    (id, old)
                }
                None => {
                    p.step("Creating the project", 5).await?;
                    let v = c
                        .call(
                            PROJECT,
                            "create",
                            1,
                            &[
                                ("name", json!(name)),
                                ("share_path", json!(home)),
                                ("content", json!(content)),
                                ("enable_service_portal", json!(false)),
                                ("service_portal_protocol", json!("http")),
                            ],
                        )
                        .await?;
                    let id = match v["id"].as_str() {
                        Some(i) => json!(i),
                        None => project(&c, &name).await?["id"].clone(),
                    };
                    (id, None)
                }
            };
            p.step("Downloading the images and starting the containers", 20).await?;
            let built = c.call_for(PROJECT, "build", 1, &[("id", id.clone())], Duration::from_secs(1800)).await;
            // Some versions answer before they are done.
            let until = tokio::time::Instant::now() + Duration::from_secs(if built.is_ok() { 300 } else { 5 });
            let mut seen;
            loop {
                p.check()?;
                seen = members(&c, &name).await?;
                if seen.len() >= services.len() && seen.iter().all(|x| x["running"] == true) {
                    return Ok(json!({"project": name, "id": id, "folder": home, "containers": seen}));
                }
                if tokio::time::Instant::now() > until {
                    break;
                }
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
            let why = built.err().map_or_else(|| "Not every container is running.".to_string(), |f| f.message);
            let mut report = json!({"project": name, "id": id, "containers": seen});
            if old.is_some() {
                report["note"] = json!("The new compose file is in place. The former one can be put back with the same operation.");
            }
            Err(Fail::new("synology", format!("The project did not start completely: {why}")).with(report))
        })
        .await
}

/// A compose file with what looks like a secret taken out, line by line.
fn hidden(src: &str) -> String {
    src.lines().map(redact).collect::<Vec<_>>().join("\n")
}

async fn run_inner(ctx: &Ctx<'_>, c: &Arc<Client>, op: &str, a: &Map<String, Value>) -> Result<Value, Fail> {
    Ok(match op {
        "list_containers" => {
            let want = text(a, "state");
            let l = containers(c).await?.iter().filter(|x| want.is_empty() || running(x) == (want == "running")).map(container_view).collect();
            page("containers", l, a, 200)
        }
        "container_info" => {
            let x = container(c, text(a, "container")).await?;
            let d = c.call(CONTAINER, "get", 1, &[("name", json!(name_of(&x)))]).await?;
            let mut v = container_view(&x);
            v["details"] = shown(if d["details"].is_object() { &d["details"] } else { &d });
            v
        }
        "container_stats" => {
            let v = c.call("SYNO.Docker.Container.Resource", "get", 1, &[]).await?;
            let want = text(a, "container");
            let l: Vec<Value> = list(&v, "resources").iter().filter(|r| want.is_empty() || name_of(r) == want).map(|r| json!({"name": name_of(r), "cpu_percent": r["cpu"], "memory": num(&r["memory"]), "memory_percent": r["memoryPercent"].as_f64().map(|p| (p * 10.0).round() / 10.0)})).collect();
            if !want.is_empty() && l.is_empty() {
                return Err(Fail::new("not_found", format!("There is no container \"{want}\".")));
            }
            json!({"containers": l})
        }
        "container_logs" => {
            let x = container(c, text(a, "container")).await?;
            let n = a.get("limit").and_then(Value::as_i64).unwrap_or(100);
            let q = [
                ("name", json!(name_of(&x))),
                ("from", json!("")),
                ("to", json!("")),
                ("level", json!("")),
                ("keyword", json!(text(a, "filter"))),
                ("sort_dir", json!("DESC")),
                ("offset", json!(0)),
                ("limit", json!(n)),
            ];
            let v = c.call("SYNO.Docker.Container.Log", "get", 1, &q).await?;
            json!({"container": name_of(&x), "total": v["total"], "lines": list(&v, "logs").iter().map(|l| json!({"time": l["created"], "stream": l["stream"], "text": redact(l["text"].as_str().unwrap_or("").trim_end())})).collect::<Vec<_>>()})
        }
        "start_container" => control(c, a, "start").await?,
        "stop_container" => control(c, a, "stop").await?,
        "restart_container" => control(c, a, "restart").await?,
        "list_images" => {
            let v = c.call(IMAGE, "list", 1, &[("limit", json!(-1)), ("offset", json!(0)), ("show_dsm", json!(false))]).await?;
            page("images", list(&v, "images").iter().map(|i| json!({"id": i["id"], "repository": i["repository"], "tags": i["tags"], "size": num(&i["size"]), "created_at": num(&i["created"]).map(|t| t * 1000), "newer_available": i["upgradable"]})).collect(), a, 200)
        }
        "pull_image" => pull(ctx, c, a).await?,
        "list_networks" => {
            let v = c.call("SYNO.Docker.Network", "list", 1, &[]).await?;
            let l = [list(&v, "network"), list(&v, "networks")].concat();
            json!({"networks": l.iter().map(|n| json!({"name": n["name"], "driver": n["driver"], "subnet": n["subnet"], "gateway": n["gateway"], "containers": n["containers"]})).collect::<Vec<_>>()})
        }
        "list_projects" => json!({"projects": projects(c).await?.iter().map(project_view).collect::<Vec<_>>()}),
        "project_status" => {
            let p = project(c, text(a, "project")).await?;
            let mut v = project_view(&p);
            v["containers"] = json!(members(c, p["name"].as_str().unwrap_or("")).await?);
            if a.get("with_file") == Some(&Value::Bool(true)) {
                let d = c.call(PROJECT, "get", 1, &[("id", p["id"].clone())]).await?;
                v["compose"] = d["content"].as_str().map(|s| json!(hidden(s))).unwrap_or_default();
            }
            v
        }
        "start_project" | "stop_project" | "restart_project" => project_control(ctx, c, a, op).await?,
        "deploy_compose" => deploy(ctx, c, a, true).await?,
        "update_compose" => deploy(ctx, c, a, false).await?,
        _ => return Err(Fail::invalid("unknown operation")),
    })
}

pub(super) async fn run(ctx: &Ctx<'_>, c: &Arc<Client>, op: &str, a: &Map<String, Value>) -> Option<Result<Value, Fail>> {
    let mine = matches!(
        op,
        "list_containers"
            | "container_info"
            | "container_stats"
            | "container_logs"
            | "start_container"
            | "stop_container"
            | "restart_container"
            | "list_images"
            | "pull_image"
            | "list_networks"
            | "list_projects"
            | "project_status"
            | "start_project"
            | "stop_project"
            | "restart_project"
            | "deploy_compose"
            | "update_compose"
    );
    if !mine {
        return None;
    }
    Some(Box::pin(run_inner(ctx, c, op, a)).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(body: &str) -> Result<Vec<String>, Fail> {
        let roots = vec!["/docker".to_string()];
        check_compose(&format!("services:\n  web:\n    image: nginx:1.29\n{body}"), &Rules { privileged: false, roots: Some(&roots), home: "/docker/app" })
    }

    #[test]
    fn plain_files_pass() {
        for ok in [
            "",
            "    ports: ['8080:80']\n    environment: {A: b}\n    restart: unless-stopped\n",
            "    volumes:\n      - ./data:/data\n      - /volume1/docker/app/conf:/conf:ro\n      - cache:/cache\n      - /anonymous\nvolumes:\n  cache:\n",
            "    volumes:\n      - type: bind\n        source: /volume2/docker/x\n        target: /x\n      - type: tmpfs\n        target: /t\n",
            "    security_opt: ['no-new-privileges:true']\n    privileged: false\n    networks: [front]\nnetworks:\n  front:\n",
            "    env_file: settings.env\n",
        ] {
            assert_eq!(check(ok).unwrap_or_else(|f| panic!("{ok}: {}", f.message)), ["web"]);
        }
    }

    #[test]
    fn rights_over_the_nas_are_refused() {
        for bad in [
            "    privileged: true\n",
            "    privileged: ${YES}\n",
            "    cap_add: [SYS_ADMIN]\n",
            "    devices: ['/dev/sda:/dev/sda']\n",
            "    pid: host\n",
            "    network_mode: host\n",
            "    security_opt: ['seccomp:unconfined']\n",
            "    security_opt: ['no-new-privileges:false']\n",
            "    userns_mode: host\n",
            "    volumes: ['/var/run/docker.sock:/var/run/docker.sock']\n",
            "    volumes: ['/:/host']\n",
            "    volumes: ['/volume1:/all']\n",
            "    volumes: ['/volume1/@docker:/d']\n",
            "    volumes: ['/volume1/homes:/homes']\n",
            "    volumes: ['./../../homes:/homes']\n",
            "    volumes: ['../other:/o']\n",
            "    volumes: ['~/x:/o']\n",
            "    volumes: ['${WHERE}:/o']\n",
            "    volumes: ['${ALL}']\n",
            "    volumes_from: ['container:other']\n",
            "    post_start: [{command: id, privileged: true}]\n",
            "    networks: [x]\nnetworks:\n  x: {external: true, name: host}\n",
            "    networks: [host]\nnetworks:\n  host: {external: true}\n",
            "    volumes: [{type: bind, source: /etc, target: /etc}]\n",
            "    volumes: [{source: /etc, target: /etc}]\n",
            "    env_file: /etc/shadow\n",
            "    extends: {file: other.yml, service: x}\n",
            "    build: {context: ., privileged: true}\n",
            "    build: /volume1/homes/x\n",
            "volumes:\n  x:\n    driver_opts: {type: none, o: bind, device: /etc}\n",
            "secrets:\n  x:\n    file: /etc/shadow\n",
            "include: [other.yml]\n",
        ] {
            assert_eq!(check(bad).map_err(|f| f.code), Err("refused_compose"), "{bad}");
        }
        // The same through an anchor and a merge.
        let merged = "x-a: &a\n  privileged: true\nservices:\n  web:\n    <<: *a\n    image: x\n";
        let r = Rules { privileged: false, roots: None, home: "/docker/app" };
        assert_eq!(check_compose(merged, &r).map_err(|f| f.code), Err("refused_compose"));
        for broken in ["", "services: {}", "services:\n  web: {}\n", "a: [", "services:\n  'a b':\n    image: x\n"] {
            assert_eq!(check_compose(broken, &r).map_err(|f| f.code), Err("invalid_request"), "{broken}");
        }
        let open = Rules { privileged: true, roots: None, home: "/docker/app" };
        assert!(check_compose("services:\n  web:\n    image: x\n    privileged: true\n    volumes: ['/var/run/docker.sock:/x']\n", &open).is_ok());
    }

    #[test]
    fn images() {
        let p = |s: &str| image_parts(s).map(|(a, b, c)| format!("{a} {b} {c}")).map_err(|f| f.code);
        assert_eq!(p("nginx").unwrap(), format!("{HUB} nginx latest"));
        assert_eq!(p("linuxserver/plex:1.40").unwrap(), format!("{HUB} linuxserver/plex 1.40"));
        assert_eq!(p("ghcr.io/a/b:v1").unwrap(), "https://ghcr.io a/b v1");
        assert_eq!(p("nas.local:5000/x").unwrap(), "https://nas.local:5000 x latest");
        for bad in ["", "-x", "a b", "a;b", "ghcr.io/", "x:"] {
            assert!(p(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn secrets_in_files_are_hidden() {
        let s = hidden("services:\n  db:\n    environment:\n      MYSQL_ROOT_PASSWORD: hunter22\n      TZ: UTC");
        assert!(!s.contains("hunter22") && s.contains("TZ: UTC"), "{s}");
    }

    #[test]
    fn environment_shows_names_only() {
        let v = shown(&json!({"Config": {"Env": ["DB_PASS=abc", "TZ=UTC"]}}));
        assert_eq!(v["environment_names"], json!(["DB_PASS", "TZ"]));
        assert!(!v.to_string().contains("abc"));
    }
}
