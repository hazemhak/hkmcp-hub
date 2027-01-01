//! Files through File Station. Paths start with the shared folder: `/video/film.mkv`.
use super::{
    super::{
        Ctx, Fail, text, texts,
        transfer::{self, Source},
    },
    Client, list, num, pick,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use futures::StreamExt;
use serde_json::{Map, Value, json};
use std::{collections::HashMap, sync::Arc, time::Duration};

const LIST_API: &str = "SYNO.FileStation.List";
const MORE: &[&str] = &["real_path", "size", "owner", "time", "perm", "type"];

/// Brings a path into one form. `..` is refused rather than resolved.
pub fn parse(p: &str) -> Result<String, Fail> {
    let bad = |why: &str| Err(Fail::invalid(format!("the path {why}")));
    let p = p.trim_end_matches('/');
    if p.len() > 4096 || p.chars().any(char::is_control) || p.contains('\\') {
        return bad("is too long or has characters that are not allowed");
    }
    if p.is_empty() {
        return Ok("/".into());
    }
    if !p.starts_with('/') {
        return bad("starts with the shared folder, such as /docker/app");
    }
    let parts: Vec<&str> = p.split('/').filter(|s| !s.is_empty()).collect();
    if parts.iter().any(|s| matches!(*s, "." | "..")) {
        return bad("must not contain . or ..");
    }
    Ok(format!("/{}", parts.join("/")))
}
pub(super) fn split(p: &str) -> (&str, &str) {
    let i = p.rfind('/').unwrap_or(0);
    (if i == 0 { "/" } else { &p[..i] }, &p[i + 1..])
}
pub(super) fn within(root: &str, p: &str) -> bool {
    root == "/" || p == root || p.strip_prefix(root).is_some_and(|r| r.starts_with('/'))
}
/// `/volume1/docker/app` as `/docker/app`. Nothing for what is in no shared folder.
pub(super) fn of_real(p: &str) -> Option<String> {
    let (volume, rest) = p.trim_start_matches('/').split_once('/')?;
    let number = volume.strip_prefix("volumeUSB").or_else(|| volume.strip_prefix("volumeSATA")).or_else(|| volume.strip_prefix("volume"))?;
    (!number.is_empty() && number.as_bytes()[0].is_ascii_digit() && !rest.starts_with('@')).then(|| format!("/{rest}"))
}
fn file_name(n: &str) -> Result<&str, Fail> {
    if n.is_empty() || n.len() > 255 || matches!(n, "." | "..") || n.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | '"')) {
        return Err(Fail::invalid("this name is not allowed"));
    }
    Ok(n)
}

/// The folders this request has to stay in, or nothing when there is no limit.
pub(super) fn roots(ctx: &Ctx<'_>) -> Option<Vec<String>> {
    let t = ctx.h.target.load();
    if ctx.admin() || ctx.reach.free(&t.config.allowed_paths) {
        return None;
    }
    Some(t.config.allowed_paths.iter().filter_map(|a| parse(a).ok()).collect())
}
pub(super) fn outside(ctx: &Ctx<'_>, p: &str) -> Fail {
    Fail::new("outside", format!("{p} is outside the allowed folders of {}. An administrator can add it to the device's settings.", ctx.h.target.load().name))
}
/// A path that the caller may use. Its text has to be inside an allowed folder, and so does the place on the disk that
/// the NAS reports for it, so that a link does not lead out.
pub(super) async fn allowed(ctx: &Ctx<'_>, c: &Client, p: &str) -> Result<String, Fail> {
    let p = parse(p)?;
    let Some(roots) = roots(ctx) else { return Ok(p) };
    let root = roots.iter().find(|r| within(r, &p)).ok_or_else(|| outside(ctx, &p))?;
    if p == "/" || *root == p {
        return Ok(p);
    }
    // What is not there yet is as safe as the closest folder that is.
    let mut look = p.clone();
    loop {
        let v = info(c, &[root, &look]).await?;
        let real = |i: usize| v.get(i).and_then(|f| f["additional"]["real_path"].as_str()).filter(|r| !r.is_empty());
        match (real(0), real(1)) {
            (Some(r), Some(f)) if f == format!("{}{}", r.trim_end_matches('/'), &look[if root == "/" { 0 } else { root.len() }..]) => return Ok(p),
            (Some(_), Some(_)) => return Err(Fail::new("outside", format!("{p} leads to another place through a link."))),
            (None, _) => return Err(Fail::new("not_found", format!("The allowed folder {root} does not exist on the NAS."))),
            _ => {}
        }
        look = split(&look).0.to_string();
        if !within(root, &look) || look == "/" {
            return Err(outside(ctx, &p));
        }
        if look == *root {
            return Ok(p);
        }
    }
}

/// What File Station knows about each path. A path that does not exist has no `additional` part.
async fn info(c: &Client, paths: &[&str]) -> Result<Vec<Value>, Fail> {
    let v = c.call(LIST_API, "getinfo", 2, &[("path", json!(paths)), ("additional", json!(MORE))]).await?;
    let all = list(&v, "files");
    // Answers come in the order of the question, but the name decides.
    Ok(paths.iter().enumerate().map(|(i, p)| all.iter().find(|f| f["path"] == *p).or(all.get(i)).cloned().unwrap_or_default()).collect())
}
fn there(f: &Value) -> bool {
    f["code"].is_null() && f["additional"]["real_path"].as_str().is_some_and(|r| !r.is_empty())
}
async fn one(c: &Client, p: &str) -> Result<Option<Value>, Fail> {
    match info(c, &[p]).await {
        Ok(v) => Ok(v.into_iter().next().filter(there)),
        Err(f) if f.code == "not_found" => Ok(None),
        Err(f) => Err(f),
    }
}
fn missing(p: &str) -> Fail {
    Fail::new("not_found", format!("{p} does not exist."))
}
fn view(f: &Value) -> Value {
    let m = &f["additional"];
    let ms = |k: &str| num(&m["time"][k]).filter(|t| *t > 0).map(|t| t * 1000);
    json!({"name": f["name"], "path": f["path"], "type": if f["isdir"] == true { "folder" } else { "file" }, "size": if f["isdir"] == true { None } else { num(&m["size"]) },
        "modified_at": ms("mtime"), "owner": m["owner"]["user"]})
}

/// Work that File Station does by itself: asks how far it is, and says so when it takes longer than a request should.
struct Work {
    api: &'static str,
    short: &'static str,
}
const WORK: &[Work] = &[
    Work { api: "SYNO.FileStation.CopyMove", short: "copy" },
    Work { api: "SYNO.FileStation.Delete", short: "delete" },
    Work { api: "SYNO.FileStation.Compress", short: "compress" },
    Work { api: "SYNO.FileStation.Extract", short: "extract" },
];
async fn work_state(c: &Client, w: &Work, id: &str) -> Result<Value, Fail> {
    let v = c.call(w.api, "status", 2, &[("taskid", json!(id))]).await?;
    // Some say what went wrong only here.
    if let Some(code) = num(&v["error"]["code"]).or_else(|| num(&v["errors"][0]["code"])) {
        return Err(super::fault(w.api, "status", &json!({"code": code})));
    }
    let percent = v["progress"].as_f64().filter(|p| (0.0..=1.0).contains(p)).map(|p| (p * 100.0).round());
    Ok(
        json!({"task_id": format!("{}:{id}", w.short), "finished": v["finished"] == true, "percent": percent, "done": num(&v["processed_size"]).or_else(|| num(&v["processed_num"])), "total": num(&v["total"]), "path": v["processing_path"].as_str().or(v["path"].as_str())}),
    )
}
async fn work(ctx: &Ctx<'_>, c: &Client, short: &'static str, params: &[(&str, Value)]) -> Result<Value, Fail> {
    let w = WORK.iter().find(|w| w.short == short).expect("in the table");
    let v = c.call(w.api, "start", 3, params).await?;
    let id = v["taskid"].as_str().ok_or_else(|| Fail::new("synology", "File Station started nothing."))?.to_string();
    let until = tokio::time::Instant::now() + Duration::from_secs(20).min(ctx.timeout);
    let mut pause = 100;
    loop {
        tokio::select! {
            () = tokio::time::sleep(Duration::from_millis(pause)) => pause = (pause * 3 / 2).min(1000),
            () = ctx.ct.cancelled() => {
                let _ = c.call(w.api, "stop", 3, &[("taskid", json!(id))]).await;
                return Err(Fail::new("cancelled", "The request was cancelled."));
            }
        }
        let s = work_state(c, w, &id).await?;
        if s["finished"] == true {
            return Ok(json!({"finished": true}));
        }
        if tokio::time::Instant::now() > until {
            let mut s = s;
            s["note"] = json!("The NAS is still working on it. Ask for its status with this id.");
            return Ok(s);
        }
    }
}

/// Opens a file for reading.
pub async fn open(ctx: &Ctx<'_>, c: &Client, path: &str) -> Result<Source, Fail> {
    let p = allowed(ctx, c, path).await?;
    let f = one(c, &p).await?.ok_or_else(|| missing(&p))?;
    if f["isdir"] == true {
        return Err(Fail::invalid(format!("{p} is a folder")));
    }
    let size = num(&f["additional"]["size"]).unwrap_or(0) as u64;
    let r = c.open_stream("SYNO.FileStation.Download", "download", 2, &[("path", json!([p])), ("mode", json!("download"))]).await?;
    Ok(Source { size, stream: transfer::of_response(r).boxed() })
}

/// Writes a file as a stream. Its size has to be known. Without `overwrite` an existing file is an error.
pub async fn store(ctx: &Ctx<'_>, c: &Client, path: &str, overwrite: bool, data: Source) -> Result<Value, Fail> {
    let p = allowed(ctx, c, path).await?;
    let (dir, name) = split(&p);
    file_name(name)?;
    if dir == "/" {
        return Err(Fail::invalid("A file needs a shared folder, such as /docker/name"));
    }
    match one(c, &p).await? {
        Some(f) if f["isdir"] == true => return Err(Fail::new("exists", format!("{p} is a folder."))),
        Some(_) if !overwrite => return Err(Fail::new("exists", format!("{p} exists already."))),
        Some(_) => {}
        None if one(c, dir).await?.is_none() => return Err(missing(dir)),
        None => {}
    }
    let size = data.size;
    // A stream can only be sent once, so the session is made sure of before.
    c.call("SYNO.FileStation.Info", "get", 2, &[]).await?;
    let (path, form) = c.form("SYNO.FileStation.Upload", "upload", 2, &[])?;
    let sid = form.iter().find(|f| f.0 == "_sid").map(|f| f.1.clone()).unwrap_or_default();
    let version = form.iter().find(|f| f.0 == "version").map(|f| f.1.clone()).unwrap_or_default();
    // The file has to be the last part.
    let part = reqwest::multipart::Part::stream_with_length(reqwest::Body::wrap_stream(data.stream), size)
        .file_name(name.to_string())
        .mime_str("application/octet-stream")
        .map_err(Fail::internal)?;
    let body = reqwest::multipart::Form::new()
        .percent_encode_noop()
        .text("path", dir.to_string())
        .text("create_parents", "false")
        .text("overwrite", if overwrite { "true" } else { "false" })
        .part("file", part);
    let send =
        c.request(&path).query(&[("api", "SYNO.FileStation.Upload"), ("version", &version), ("method", "upload"), ("_sid", &sid)]).multipart(body).send();
    let r = tokio::select! {
        r = send => r.map_err(|e| c.http.fail(e))?,
        () = ctx.ct.cancelled() => return Err(Fail::new("cancelled", "The transfer was cancelled.")),
    };
    c.answer("SYNO.FileStation.Upload", "upload", r).await?;
    let now = one(c, &p).await?.and_then(|f| num(&f["additional"]["size"])).unwrap_or(-1);
    if now != size as i64 {
        return Err(Fail::new("incomplete", format!("{p} has {now} bytes on the NAS instead of {size}.")));
    }
    Ok(json!({"path": p, "size": size}))
}

pub async fn must_be_folder(ctx: &Ctx<'_>, c: &Client, path: &str) -> Result<(), Fail> {
    let p = allowed(ctx, c, path).await?;
    match one(c, &p).await? {
        Some(f) if f["isdir"] == true => Ok(()),
        Some(_) => Err(Fail::invalid(format!("{p} is not a folder"))),
        None => Err(missing(&p)),
    }
}
pub async fn make_folder(ctx: &Ctx<'_>, c: &Client, path: &str) -> Result<Value, Fail> {
    let p = allowed(ctx, c, path).await?;
    let (dir, name) = split(&p);
    if dir == "/" {
        return Err(Fail::invalid("Shared folders are made in DSM, not here"));
    }
    if one(c, &p).await?.is_some() {
        return Err(Fail::new("exists", format!("{p} exists already.")));
    }
    c.call("SYNO.FileStation.CreateFolder", "create", 2, &[("folder_path", json!([dir])), ("name", json!([file_name(name)?])), ("force_parent", json!(false))])
        .await?;
    Ok(json!({"path": p, "created": true}))
}
/// Names and sizes of the files in a folder.
pub async fn sizes(ctx: &Ctx<'_>, c: &Client, path: &str) -> Result<HashMap<String, u64>, Fail> {
    Ok(all(ctx, c, path)
        .await?
        .iter()
        .filter(|f| f["isdir"] != true)
        .filter_map(|f| Some((f["name"].as_str()?.to_string(), num(&f["additional"]["size"])? as u64)))
        .collect())
}
/// Names of the folders in a folder.
pub async fn folders(ctx: &Ctx<'_>, c: &Client, path: &str) -> Result<Vec<String>, Fail> {
    Ok(all(ctx, c, path).await?.iter().filter(|f| f["isdir"] == true).filter_map(|f| f["name"].as_str().map(str::to_string)).collect())
}
async fn all(ctx: &Ctx<'_>, c: &Client, path: &str) -> Result<Vec<Value>, Fail> {
    let p = allowed(ctx, c, path).await?;
    let mut out = vec![];
    loop {
        let v = c
            .call(LIST_API, "list", 2, &[("folder_path", json!(p)), ("offset", json!(out.len())), ("limit", json!(1000)), ("additional", json!(["size"]))])
            .await?;
        let l = list(&v, "files");
        out.extend(l.iter().cloned());
        if l.is_empty() || out.len() as i64 >= num(&v["total"]).unwrap_or(0) {
            return Ok(out);
        }
    }
}

async fn listing(ctx: &Ctx<'_>, c: &Client, a: &Map<String, Value>) -> Result<Value, Fail> {
    let n = |k: &str, d: i64| a.get(k).and_then(Value::as_i64).unwrap_or(d);
    let (offset, limit) = (n("offset", 0), n("limit", 100));
    let p = parse(text(a, "path"))?;
    let sort = if text(a, "sort").is_empty() { "name" } else { text(a, "sort") };
    let mut q = vec![
        ("offset", json!(offset)),
        ("limit", json!(limit)),
        ("additional", json!(MORE)),
        ("sort_by", json!(sort)),
        ("sort_direction", json!(if sort == "name" { "asc" } else { "desc" })),
    ];
    if p == "/" {
        let limit_to = roots(ctx);
        q.retain(|x| x.0 != "sort_by");
        q[0].1 = json!(0);
        q[1].1 = json!(0);
        let v = c.call(LIST_API, "list_share", 2, &q).await?;
        let find = text(a, "filter").to_lowercase();
        let seen: Vec<Value> = list(&v, "shares")
            .iter()
            // A folder that holds an allowed one is shown, because it is the way there.
            .filter(|s| limit_to.as_ref().is_none_or(|r| s["path"].as_str().is_some_and(|p| r.iter().any(|r| within(r, p) || within(p, r)))))
            .map(view)
            .filter(|s| find.is_empty() || s["name"].as_str().is_some_and(|n| n.to_lowercase().contains(&find)))
            .collect();
        return Ok(json!({"path": "/", "total": seen.len(), "entries": seen}));
    }
    let p = allowed(ctx, c, &p).await?;
    q.push(("folder_path", json!(p)));
    if !text(a, "filter").is_empty() {
        q.push(("pattern", json!(format!("*{}*", text(a, "filter").replace(['*', '?', ','], "?")))));
    }
    let v = c.call(LIST_API, "list", 2, &q).await?;
    let l: Vec<Value> = list(&v, "files").iter().map(view).collect();
    let (total, next) = (num(&v["total"]).unwrap_or(0), offset + l.len() as i64);
    Ok(json!({"path": p, "total": total, "next_offset": (next < total && !l.is_empty()).then_some(next), "entries": l}))
}
async fn search(ctx: &Ctx<'_>, c: &Client, a: &Map<String, Value>) -> Result<Value, Fail> {
    const API: &str = "SYNO.FileStation.Search";
    let n = |k: &str, d: i64| a.get(k).and_then(Value::as_i64).unwrap_or(d);
    let p = allowed(ctx, c, text(a, "path")).await?;
    if p == "/" {
        return Err(Fail::invalid("Search in a shared folder, such as /docker"));
    }
    let name = text(a, "name");
    let pattern = if name.contains(['*', '?']) { name.to_string() } else { format!("*{name}*") };
    let v = c.call(API, "start", 2, &[("folder_path", json!([p])), ("recursive", json!(true)), ("pattern", json!(pattern))]).await?;
    let id = v["taskid"].as_str().ok_or_else(|| Fail::new("synology", "File Station started no search."))?.to_string();
    let until = tokio::time::Instant::now() + Duration::from_secs(25).min(ctx.timeout);
    let work = async {
        let mut pause = 150;
        loop {
            tokio::time::sleep(Duration::from_millis(pause)).await;
            pause = (pause * 3 / 2).min(1000);
            let v = c
                .call(
                    API,
                    "list",
                    2,
                    &[("taskid", json!(id)), ("offset", json!(n("offset", 0))), ("limit", json!(n("limit", 100))), ("additional", json!(MORE))],
                )
                .await?;
            if v["finished"] == true || tokio::time::Instant::now() > until {
                return Ok(v);
            }
        }
    };
    let r = tokio::select! {
        r = work => r,
        () = ctx.ct.cancelled() => Err(Fail::new("cancelled", "The request was cancelled.")),
    };
    // The NAS keeps a search until somebody ends it.
    let _ = c.call(API, "stop", 2, &[("taskid", json!(id))]).await;
    let _ = c.call(API, "clean", 2, &[("taskid", json!(id))]).await;
    let v: Value = r?;
    Ok(json!({"path": p, "complete": v["finished"] == true, "total": num(&v["total"]), "files": list(&v, "files").iter().map(view).collect::<Vec<_>>()}))
}

async fn target(ctx: &Ctx<'_>, c: &Client, a: &Map<String, Value>) -> Result<(String, String), Fail> {
    let p = allowed(ctx, c, text(a, "path")).await?;
    if split(&p).0 == "/" {
        return Err(Fail::new("refused_critical", "Whole shared folders are only changed in DSM."));
    }
    let to = if a.contains_key("to") { allowed(ctx, c, text(a, "to")).await? } else { String::new() };
    Ok((p, to))
}
async fn link(ctx: &Ctx<'_>, c: &Client, a: &Map<String, Value>) -> Result<Value, Fail> {
    let p = allowed(ctx, c, text(a, "path")).await?;
    if p == "/" {
        return Err(Fail::invalid("Choose a file or folder"));
    }
    let days = a.get("expires_days").and_then(Value::as_i64).unwrap_or(7);
    let end = (a.get("never_expires") != Some(&Value::Bool(true))).then(|| (chrono::Utc::now() + chrono::Duration::days(days)).format("%Y-%m-%d").to_string());
    let mut q = vec![("path", json!([p]))];
    if let Some(e) = &end {
        q.push(("date_expired", json!(e)));
    }
    if !text(a, "password").is_empty() {
        q.push(("password", json!(text(a, "password"))));
    }
    let v = c.call("SYNO.FileStation.Sharing", "create", 3, &q).await?;
    let l = &list(&v, "links").first().cloned().unwrap_or_default();
    if let Some(e) = num(&l["error"]).filter(|e| *e != 0) {
        return Err(super::fault("SYNO.FileStation.Sharing", "create", &json!({"code": e})));
    }
    Ok(json!({"link_id": l["id"], "url": l["url"], "path": p, "expires": end, "password": !text(a, "password").is_empty()}))
}

async fn run_inner(ctx: &Ctx<'_>, c: &Arc<Client>, op: &str, a: &Map<String, Value>) -> Result<Value, Fail> {
    let n = |k: &str, d: i64| a.get(k).and_then(Value::as_i64).unwrap_or(d);
    let over = a.get("overwrite") == Some(&Value::Bool(true));
    let cap = (ctx.n.settings.load().native.max_output_kb as usize * 1024).min(16 << 20);
    Ok(match op {
        "list_files" => listing(ctx, c, a).await?,
        "search_files" => search(ctx, c, a).await?,
        "file_info" => {
            let p = allowed(ctx, c, text(a, "path")).await?;
            let f = one(c, &p).await?.ok_or_else(|| missing(&p))?;
            let mut v = view(&f);
            v["real_path"] = f["additional"]["real_path"].clone();
            v["group"] = f["additional"]["owner"]["group"].clone();
            v["permissions"] = pick(&f["additional"]["perm"], &["posix", "is_acl_mode", "acl"]);
            v["created_at"] = json!(num(&f["additional"]["time"]["crtime"]).map(|t| t * 1000));
            v
        }
        "read_file" | "download_file" => {
            let s = open(ctx, c, text(a, "path")).await?;
            if s.size > cap as u64 {
                return Err(Fail::new(
                    "too_large",
                    format!(
                        "The file has {} KB, more than an answer may hold. Copy it to another device with infrastructure_transfer_file instead.",
                        s.size >> 10
                    ),
                ));
            }
            let data = s.collect(cap).await?;
            if op == "download_file" {
                json!({"path": text(a, "path"), "size": data.len(), "content_base64": STANDARD.encode(data)})
            } else {
                let content = String::from_utf8(data).map_err(|_| Fail::new("binary", "This is not a text file. Use download instead."))?;
                json!({"path": text(a, "path"), "size": content.len(), "content": content})
            }
        }
        "write_file" => store(ctx, c, text(a, "path"), over, Source::bytes(text(a, "content").as_bytes().to_vec())).await?,
        "upload_file" => {
            let data = STANDARD.decode(text(a, "content_base64").trim()).map_err(|_| Fail::invalid("content_base64 is not valid Base64"))?;
            store(ctx, c, text(a, "path"), over, Source::bytes(data)).await?
        }
        "create_folder" => make_folder(ctx, c, text(a, "path")).await?,
        "copy_file" | "move_file" => {
            let (p, to) = target(ctx, c, a).await?;
            if within(&p, &to) {
                return Err(Fail::invalid("A folder cannot go into itself"));
            }
            let end = format!("{}/{}", to.trim_end_matches('/'), split(&p).1);
            if !over && one(c, &end).await?.is_some() {
                return Err(Fail::new("exists", format!("{end} exists already.")));
            }
            let mut v = work(
                ctx,
                c,
                "copy",
                &[
                    ("path", json!([p])),
                    ("dest_folder_path", json!(to)),
                    ("overwrite", if over { json!(true) } else { Value::Null }),
                    ("remove_src", json!(op == "move_file")),
                    ("accurate_progress", json!(true)),
                ],
            )
            .await?;
            if v["finished"] == true && one(c, &end).await?.is_none() {
                return Err(Fail::new("synology", format!("The NAS answered, but {end} is not there.")));
            }
            v["path"] = json!(end);
            v
        }
        "rename_file" => {
            let (p, _) = target(ctx, c, a).await?;
            let name = file_name(text(a, "name"))?;
            let end = format!("{}/{name}", split(&p).0);
            if one(c, &end).await?.is_some() && !end.eq_ignore_ascii_case(&p) {
                return Err(Fail::new("exists", format!("{end} exists already.")));
            }
            c.call("SYNO.FileStation.Rename", "rename", 2, &[("path", json!([p])), ("name", json!([name]))]).await?;
            json!({"path": end})
        }
        "delete_file" => {
            let (p, _) = target(ctx, c, a).await?;
            let f = one(c, &p).await?.ok_or_else(|| missing(&p))?;
            let t = ctx.h.target.load();
            if t.config.allowed_paths.iter().any(|r| parse(r).is_ok_and(|r| r == p)) {
                return Err(Fail::new("refused_critical", "This is one of the allowed folders itself."));
            }
            let recursive = a.get("recursive") == Some(&Value::Bool(true));
            if f["isdir"] == true && !recursive {
                let v = c.call(LIST_API, "list", 2, &[("folder_path", json!(p)), ("limit", json!(1))]).await?;
                if num(&v["total"]).unwrap_or(1) > 0 {
                    return Err(Fail::new("not_empty", format!("{p} is not empty. Set recursive to delete it with everything in it.")));
                }
            }
            let mut v = work(ctx, c, "delete", &[("path", json!([p])), ("recursive", json!(true)), ("accurate_progress", json!(true))]).await?;
            if v["finished"] == true && one(c, &p).await?.is_some() {
                return Err(Fail::new("permission_denied", format!("{p} is still there. The account may not delete it.")));
            }
            v["path"] = json!(p);
            v
        }
        "compress" => {
            let mut from = vec![];
            for p in texts(a, "paths") {
                from.push(allowed(ctx, c, p).await?);
            }
            let to = allowed(ctx, c, text(a, "to")).await?;
            let format = match to.rsplit('.').next().map(str::to_lowercase).as_deref() {
                Some("zip") => "zip",
                Some("7z") => "7z",
                _ => return Err(Fail::invalid("The archive ends in .zip or .7z")),
            };
            if from.is_empty() || from.iter().any(|p| split(p).0 == "/") {
                return Err(Fail::invalid("Name files or folders inside a shared folder"));
            }
            if !over && one(c, &to).await?.is_some() {
                return Err(Fail::new("exists", format!("{to} exists already.")));
            }
            let mut v = work(
                ctx,
                c,
                "compress",
                &[("path", json!(from)), ("dest_file_path", json!(to)), ("level", json!("moderate")), ("mode", json!("add")), ("format", json!(format))],
            )
            .await?;
            v["path"] = json!(to);
            v
        }
        "extract" => {
            let (p, to) = target(ctx, c, a).await?;
            must_be_folder(ctx, c, &to).await?;
            // Without `overwrite` File Station skips what exists. Its names cannot lead out of the folder.
            let mut v = work(
                ctx,
                c,
                "extract",
                &[
                    ("file_path", json!(p)),
                    ("dest_folder_path", json!(to)),
                    ("overwrite", json!(over)),
                    ("keep_dir", json!(true)),
                    ("create_subfolder", json!(false)),
                ],
            )
            .await?;
            v["path"] = json!(to);
            v
        }
        "transfer_status" => {
            let (short, id) = text(a, "task_id").split_once(':').ok_or_else(|| Fail::invalid("this is not an id of such work"))?;
            let w = WORK.iter().find(|w| w.short == short).ok_or_else(|| Fail::invalid("this is not an id of such work"))?;
            let mut v = work_state(c, w, id).await?;
            if let (Some(r), Some(p)) = (roots(ctx), v["path"].as_str())
                && !r.iter().any(|r| within(r, p))
            {
                v["path"] = Value::Null;
            }
            v
        }
        "create_share_link" => link(ctx, c, a).await?,
        "list_share_links" => {
            let v = c.call("SYNO.FileStation.Sharing", "list", 3, &[("offset", json!(n("offset", 0))), ("limit", json!(n("limit", 100)))]).await?;
            let limit_to = roots(ctx);
            let l: Vec<Value> = list(&v, "links")
                .iter()
                .filter(|l| limit_to.as_ref().is_none_or(|r| l["path"].as_str().is_some_and(|p| r.iter().any(|r| within(r, p)))))
                .map(|l| json!({"link_id": l["id"], "url": l["url"], "path": l["path"], "folder": l["isFolder"], "owner": l["link_owner"], "state": l["status"], "expires": l["date_expired"].as_str().filter(|d| !d.is_empty() && *d != "0"), "password": l["has_password"]}))
                .collect();
            json!({"total": v["total"], "links": l})
        }
        "revoke_share_link" => {
            let id = text(a, "link_id");
            let v = c.call("SYNO.FileStation.Sharing", "getinfo", 3, &[("id", json!(id))]).await?;
            let p = v["path"].as_str().ok_or_else(|| Fail::new("not_found", "There is no such link."))?;
            if roots(ctx).is_some_and(|r| !r.iter().any(|r| within(r, p))) {
                return Err(outside(ctx, p));
            }
            c.call("SYNO.FileStation.Sharing", "delete", 3, &[("id", json!([id]))]).await?;
            json!({"link_id": id, "path": p, "revoked": true})
        }
        "folder_size" => {
            let p = allowed(ctx, c, text(a, "path")).await?;
            let v = c.call("SYNO.FileStation.DirSize", "start", 2, &[("path", json!([p]))]).await?;
            let id = v["taskid"].as_str().unwrap_or("").to_string();
            let until = tokio::time::Instant::now() + Duration::from_secs(25).min(ctx.timeout);
            loop {
                let v = c.call("SYNO.FileStation.DirSize", "status", 2, &[("taskid", json!(id))]).await?;
                let done = v["finished"] == true;
                if done || tokio::time::Instant::now() > until || ctx.ct.is_cancelled() {
                    if !done {
                        let _ = c.call("SYNO.FileStation.DirSize", "stop", 2, &[("taskid", json!(id))]).await;
                    }
                    break json!({"path": p, "size": num(&v["total_size"]), "files": num(&v["num_file"]), "folders": num(&v["num_dir"]), "complete": done});
                }
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
        }
        _ => return Err(Fail::invalid("unknown operation")),
    })
}

pub(super) async fn run(ctx: &Ctx<'_>, c: &Arc<Client>, op: &str, a: &Map<String, Value>) -> Option<Result<Value, Fail>> {
    let mine = matches!(
        op,
        "list_files"
            | "search_files"
            | "file_info"
            | "read_file"
            | "download_file"
            | "write_file"
            | "upload_file"
            | "create_folder"
            | "copy_file"
            | "move_file"
            | "rename_file"
            | "delete_file"
            | "compress"
            | "extract"
            | "transfer_status"
            | "create_share_link"
            | "list_share_links"
            | "revoke_share_link"
            | "folder_size"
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
    fn paths() {
        for (p, e) in [("/docker/app/", "/docker/app"), ("/", "/"), ("", "/"), ("//a//b", "/a/b"), ("/a b/ü.txt", "/a b/ü.txt")] {
            assert_eq!(parse(p).unwrap(), e);
        }
        for bad in ["docker", "/a/../b", "/..", "/a/./b", "/a\\b", "/a\nb", "volume1/x"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        assert!(
            within("/docker", "/docker/a")
                && within("/docker", "/docker")
                && !within("/docker", "/docker2")
                && !within("/docker/a", "/docker")
                && within("/", "/x")
        );
        assert_eq!((split("/a/b"), split("/a")), (("/a", "b"), ("/", "a")));
        assert_eq!(of_real("/volume1/docker/app").as_deref(), Some("/docker/app"));
        for no in ["/etc/passwd", "/volume1", "/volume1/@docker/x", "/volume/x", "/var/run/docker.sock"] {
            assert!(of_real(no).is_none(), "{no}");
        }
    }
}
