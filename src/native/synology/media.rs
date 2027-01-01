//! Cameras, Synology Drive, Synology Photos and Download Station.
use super::{
    super::{Ctx, Fail, page, text},
    Client, files, list, num, pick,
    system::when,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Map, Value, json};
use std::sync::Arc;

/// A picture for an AI app. What speaks MCP turns it into a real image.
fn picture(kind: &str, data: &[u8], about: Value) -> Result<Value, Fail> {
    if !matches!(kind, "image/jpeg" | "image/png" | "image/webp" | "image/gif") {
        return Err(Fail::new("synology", format!("The NAS sent {kind} instead of a picture.")));
    }
    Ok(json!({"about": about, "size": data.len(), "_image": {"mime": kind, "data": STANDARD.encode(data)}}))
}

// ---- cameras ----

const CAMERA: &str = "SYNO.SurveillanceStation.Camera";
const RECORDING: &str = "SYNO.SurveillanceStation.Recording";

fn camera_state(n: i64) -> &'static str {
    match n {
        1 => "normal",
        2 => "deleted",
        3 => "disconnected",
        4 => "unavailable",
        5 => "ready",
        6 => "inaccessible",
        7 => "turned off",
        8 => "not recognized",
        9 => "being set up",
        10 => "recording server disconnected",
        11 => "migrating",
        13 => "storage removed",
        14 => "stopping",
        15 => "connection failed",
        16 => "not authorized",
        17 => "stream error",
        18 => "no video",
        _ => "other",
    }
}
async fn cameras(c: &Client) -> Result<Vec<Value>, Fail> {
    let q = [
        ("offset", json!(0)),
        ("limit", json!(-1)),
        ("basic", json!(true)),
        ("streamInfo", json!(true)),
        ("privCamType", json!(1)),
        ("blIncludeDeletedCam", json!(false)),
    ];
    Ok(list(&c.call(CAMERA, "List", 9, &q).await?, "cameras").to_vec())
}
fn camera_name(x: &Value) -> &str {
    x["newName"].as_str().or(x["name"].as_str()).unwrap_or("")
}
fn camera_view(x: &Value) -> Value {
    json!({"id": x["id"], "name": camera_name(x), "vendor": x["vendor"], "model": x["model"], "enabled": x["enabled"], "state": num(&x["status"]).or(num(&x["camStatus"])).map(camera_state), "recording": num(&x["recStatus"]).map(|n| n > 0)})
}
async fn camera(c: &Client, asked: &str) -> Result<Value, Fail> {
    cameras(c)
        .await?
        .into_iter()
        .find(|x| camera_name(x).eq_ignore_ascii_case(asked) || num(&x["id"]).is_some_and(|i| i.to_string() == asked))
        .ok_or_else(|| Fail::new("not_found", format!("There is no camera \"{asked}\".")))
}
async fn recordings(c: &Client, a: &Map<String, Value>, motion: bool) -> Result<Value, Fail> {
    let n = |k: &str, d: i64| a.get(k).and_then(Value::as_i64).unwrap_or(d);
    let mut q = vec![("offset", json!(n("offset", 0))), ("limit", json!(n("limit", 50)))];
    if !text(a, "camera").is_empty() {
        q.push(("cameraIds", json!(num(&camera(c, text(a, "camera")).await?["id"]).unwrap_or(0).to_string())));
    }
    for (k, field) in [("from", "fromTime"), ("until", "toTime")] {
        if let Some(t) = when(text(a, k))? {
            q.push((field, json!(t)));
        }
    }
    let v = c.call(RECORDING, "List", 6, &q).await?;
    let all = [list(&v, "recordings"), list(&v, "events")].concat();
    // 2 is a recording that motion started.
    let why = |r: &Value| num(&r["reason"]).or(num(&r["recordingMode"])).or(num(&r["mode"]));
    let time = |v: &Value| num(v).map(|t| t * 1000);
    let l: Vec<Value> = all
        .iter()
        .filter(|r| !motion || why(r) == Some(2))
        .map(|r| {
            json!({"recording_id": r["id"], "camera": r["cameraName"].as_str().or(r["camera_name"].as_str()), "from": time(&r["startTime"]).or(time(&r["start_time"])), "until": time(&r["stopTime"]).or(time(&r["stop_time"])),
                "size_mb": num(&r["sizeByte"]).or(num(&r["event_size_bytes"])).map(|b| b >> 20), "motion": why(r).map(|n| n == 2), "locked": r["locked"]})
        })
        .collect();
    let mut out = json!({"total": v["total"], "recordings": l});
    if motion {
        out["note"] = if !all.is_empty() && all.iter().all(|r| why(r).is_none()) {
            json!("This version of Surveillance Station does not say why it recorded.")
        } else {
            json!("Total counts every recording of this time.")
        };
    }
    Ok(out)
}
async fn surveillance(ctx: &Ctx<'_>, c: &Client, op: &str, a: &Map<String, Value>) -> Result<Value, Fail> {
    Ok(match op {
        "list_cameras" => json!({"cameras": cameras(c).await?.iter().map(camera_view).collect::<Vec<_>>()}),
        "camera_status" => {
            let x = camera(c, text(a, "camera")).await?;
            let mut v = camera_view(&x);
            v["address"] = x["ip"].as_str().or(x["host"].as_str()).into();
            v["stream"] = pick(&x, &["resolution", "fps", "videoCodec", "audioCodec", "recordTime", "preRecordTime", "postRecordTime"]);
            v
        }
        "camera_snapshot" => {
            let x = camera(c, text(a, "camera")).await?;
            let (kind, data) = c.bytes(CAMERA, "GetSnapshot", 9, &[("id", x["id"].clone()), ("profileType", json!(1))], 8 << 20).await?;
            picture(&kind, &data, json!({"camera": camera_name(&x), "at": crate::settings::now_ms()}))?
        }
        "list_recordings" | "search_recordings" => recordings(c, a, false).await?,
        "motion_events" => recordings(c, a, true).await?,
        "download_recording" => {
            let n = |k: &str, d: i64| a.get(k).and_then(Value::as_i64).unwrap_or(d);
            let cap = (ctx.n.settings.load().native.max_output_kb as usize * 1024).clamp(4 << 20, 16 << 20);
            let q = [
                ("id", json!(n("recording_id", 0))),
                ("mountId", json!(0)),
                ("offsetTimeMs", json!(n("start_secs", 0) * 1000)),
                ("playTimeMs", json!(n("length_secs", 10) * 1000)),
            ];
            let (kind, data) = c
                .bytes(RECORDING, "Download", 6, &q, cap)
                .await
                .map_err(|f| if f.code == "too_large" { Fail::new("too_large", "This part is too large for an answer. Ask for a shorter one.") } else { f })?;
            json!({"recording_id": n("recording_id", 0), "type": kind, "size": data.len(), "content_base64": STANDARD.encode(data)})
        }
        "camera_events" => {
            let n = |k: &str, d: i64| a.get(k).and_then(Value::as_i64).unwrap_or(d);
            let mut q = vec![("start", json!(n("offset", 0))), ("limit", json!(n("limit", 100)))];
            if !text(a, "camera").is_empty() {
                q.push(("cameraIds", json!(num(&camera(c, text(a, "camera")).await?["id"]).unwrap_or(0).to_string())));
            }
            if !text(a, "filter").is_empty() {
                q.push(("keyword", json!(text(a, "filter"))));
            }
            for (k, field) in [("from", "from"), ("until", "to")] {
                if let Some(t) = when(text(a, k))? {
                    q.push((field, json!(t)));
                }
            }
            let v = c.call("SYNO.SurveillanceStation.Log", "List", 3, &q).await?;
            let l = [list(&v, "log"), list(&v, "logs")].concat();
            json!({"total": v["total"], "events": l.iter().map(|e| json!({"time": num(&e["time"]).or(num(&e["log_time"])).map(|t| t * 1000), "level": e["type"].as_i64().or(e["level"].as_i64()), "who": e["user"], "text": e["event"].as_str().or(e["log"].as_str()).or(e["content"].as_str())})).collect::<Vec<_>>()})
        }
        _ => {
            let i = c.call("SYNO.SurveillanceStation.Info", "GetInfo", 8, &[]).await?;
            let s = c.call("SYNO.SurveillanceStation.Share", "ListRecShare", 1, &[]).await.unwrap_or_default();
            let shares = [list(&s, "shares"), list(&s, "data")].concat();
            json!({"version": i["version"], "cameras": i["cameraNumber"], "licenses": i["liscenseNumber"].as_i64().or(i["licenseNumber"].as_i64()), "camera_limit": i["maxCameraSupport"],
                "folders": shares.iter().map(|x| pick(x, &["name", "path", "volume", "vol_path", "size", "used", "available"])).collect::<Vec<_>>()})
        }
    })
}

// ---- drive ----

const DRIVE: &str = "SYNO.SynologyDrive.Files";

/// Where something in Drive is among the shared folders, for the limits of the caller.
fn drive_place(p: &str) -> Option<String> {
    let p = files::parse(p).ok()?;
    let mut parts = p.trim_start_matches('/').splitn(2, '/');
    let (first, rest) = (parts.next()?, parts.next().unwrap_or(""));
    match first {
        "mydrive" => Some(format!("/home/Drive/{rest}").trim_end_matches('/').to_string()),
        "team-folders" if !rest.is_empty() => Some(format!("/{rest}")),
        _ => None,
    }
}
fn drive_seen(ctx: &Ctx<'_>, f: &Value) -> bool {
    let Some(roots) = files::roots(ctx) else { return true };
    let at = f["display_path"].as_str().or(f["path"].as_str()).and_then(drive_place);
    at.is_some_and(|p| roots.iter().any(|r| files::within(r, &p)))
}
fn drive_view(f: &Value) -> Value {
    json!({"id": f["file_id"], "name": f["name"], "path": f["display_path"].as_str().or(f["path"].as_str()), "type": if f["type"] == "dir" { "folder" } else { "file" }, "size": num(&f["size"]), "modified_at": num(&f["modified_time"]).map(|t| t * 1000),
        "owner": f["owner"]["display_name"].as_str().or(f["owner"]["name"].as_str()), "shared": f["shared"], "starred": f["starred"]})
}
async fn drive_file(ctx: &Ctx<'_>, c: &Client, asked: &str) -> Result<Value, Fail> {
    let p = match asked.strip_prefix("id:") {
        Some(i) if !i.is_empty() && i.bytes().all(|b| b.is_ascii_digit()) => asked.to_string(),
        Some(_) => return Err(Fail::invalid("An id has only digits")),
        None => files::parse(asked)?,
    };
    let f = c.call(DRIVE, "get", 3, &[("path", json!(p))]).await?;
    if !drive_seen(ctx, &f) {
        return Err(files::outside(ctx, asked));
    }
    Ok(f)
}
async fn drive(ctx: &Ctx<'_>, c: &Client, op: &str, a: &Map<String, Value>) -> Result<Value, Fail> {
    let n = |k: &str, d: i64| a.get(k).and_then(Value::as_i64).unwrap_or(d);
    let range = [("offset", json!(n("offset", 0))), ("limit", json!(n("limit", 100)))];
    let with = |mut q: Vec<(&'static str, Value)>| {
        q.extend(range.iter().cloned());
        q
    };
    let items = |v: &Value| -> Value {
        json!({"total": num(&v["total"]), "files": list(v, "items").iter().filter(|f| drive_seen(ctx, f)).map(drive_view).collect::<Vec<_>>()})
    };
    Ok(match op {
        "drive_list_files" => {
            let f = drive_file(ctx, c, text(a, "path")).await?;
            let p = f["file_id"].as_str().map_or_else(|| text(a, "path").to_string(), |i| format!("id:{i}"));
            items(
                &c.call(DRIVE, "list", 2, &with(vec![("path", json!(p)), ("filter", json!({})), ("sort_by", json!("name")), ("sort_direction", json!("asc"))]))
                    .await?,
            )
        }
        "drive_search" => items(
            &c.call(DRIVE, "search", 3, &with(vec![("keyword", json!(text(a, "text"))), ("sort_by", json!("name")), ("sort_direction", json!("asc"))])).await?,
        ),
        "drive_file_info" => {
            let f = drive_file(ctx, c, text(a, "path")).await?;
            let mut v = drive_view(&f);
            v["created_at"] = json!(num(&f["created_time"]).map(|t| t * 1000));
            v["versions"] = f["revisions"].clone();
            v["labels"] = json!(list(&f, "labels").iter().map(|l| l["name"].clone()).collect::<Vec<_>>());
            v["rights"] = f["capabilities"].clone();
            v
        }
        "drive_versions" => {
            let f = drive_file(ctx, c, text(a, "path")).await?;
            let id = format!("id:{}", f["file_id"].as_str().unwrap_or(""));
            let v = c.call("SYNO.SynologyDrive.Revisions", "list", 2, &with(vec![("path", json!(id))])).await?;
            let l = [list(&v, "items"), list(&v, "revisions")].concat();
            json!({"file": drive_view(&f), "total": num(&v["total"]), "versions": l.iter().map(|r| pick(r, &["version_id", "revision", "ver_id", "modified_time", "mtime", "size", "modified_by", "is_current"])).collect::<Vec<_>>()})
        }
        "drive_share_links" if !text(a, "path").is_empty() => {
            let f = drive_file(ctx, c, text(a, "path")).await?;
            json!({"file": drive_view(&f), "link": f["permanent_link"], "shared_with": list(&f, "shared_with").iter().map(|s| pick(s, &["name", "display_name", "role", "type"])).collect::<Vec<_>>()})
        }
        "drive_share_links" => items(&c.call(DRIVE, "shared_with_others", 3, &with(vec![])).await?),
        _ => {
            let s = c.call("SYNO.SynologyDrive", "get_status", 1, &[]).await?;
            let d = c.call("SYNO.SynologyDrive.Connection", "summary", 2, &[]).await.unwrap_or_default();
            let sync = c.call("SYNO.SynologyDriveShareSync.Connection", "list", 1, &[]).await.unwrap_or_default();
            let mut v = json!({"server": s, "connections": d, "share_sync": sync});
            super::without_secrets(&mut v);
            v
        }
    })
}

// ---- photos ----

fn shared_space(a: &Map<String, Value>) -> bool {
    text(a, "space") == "shared"
}
/// Photos are kept in two places, and a limited caller needs the one it asks about.
fn photos_allowed(ctx: &Ctx<'_>, shared: bool) -> Result<(), Fail> {
    let at = if shared { "/photo" } else { "/home/Photos" };
    match files::roots(ctx) {
        Some(r) if !r.iter().any(|r| files::within(r, at)) => Err(files::outside(ctx, at)),
        _ => Ok(()),
    }
}
fn photo_view(p: &Value) -> Value {
    json!({"photo_id": p["id"], "name": p["filename"], "type": p["type"], "size": num(&p["filesize"]), "taken_at": num(&p["time"]).map(|t| t * 1000), "resolution": p["additional"]["resolution"], "folder_id": p["folder_id"]})
}
async fn photos(ctx: &Ctx<'_>, c: &Client, op: &str, a: &Map<String, Value>) -> Result<Value, Fail> {
    let n = |k: &str, d: i64| a.get(k).and_then(Value::as_i64).unwrap_or(d);
    let shared = shared_space(a);
    photos_allowed(ctx, shared)?;
    let (item, thumb, down) = if shared {
        ("SYNO.FotoTeam.Browse.Item", "SYNO.FotoTeam.Thumbnail", "SYNO.FotoTeam.Download")
    } else {
        ("SYNO.Foto.Browse.Item", "SYNO.Foto.Thumbnail", "SYNO.Foto.Download")
    };
    let (offset, limit) = (n("offset", 0), n("limit", 50));
    let range = [("offset", json!(offset)), ("limit", json!(limit))];
    let show = |v: &Value| {
        let l = list(v, "list");
        json!({"photos": l.iter().map(photo_view).collect::<Vec<_>>(), "next_offset": (l.len() as i64 == limit).then_some(offset + limit)})
    };
    let one = |more: Value| async move {
        let v = c.call(item, "get", 5, &[("id", json!([n("photo_id", 0)])), ("additional", more)]).await?;
        list(&v, "list").first().cloned().ok_or_else(|| Fail::new("not_found", "There is no such photo."))
    };
    Ok(match op {
        "photos_search" => {
            let mut q = vec![("keyword", json!(text(a, "text"))), ("additional", json!(["resolution"]))];
            q.extend(range);
            show(&c.call(if shared { "SYNO.FotoTeam.Search.Search" } else { "SYNO.Foto.Search.Search" }, "list_item", 6, &q).await?)
        }
        "photos_list" => {
            let mut q = vec![("additional", json!(["resolution"])), ("sort_by", json!("takentime")), ("sort_direction", json!("desc"))];
            q.extend(range);
            if let Some(i) = a.get("album_id") {
                q.push(("album_id", i.clone()));
            }
            show(&c.call(item, "list", 5, &q).await?)
        }
        "photos_albums" => {
            let v = c.call("SYNO.Foto.Browse.Album", "list", 3, &range).await?;
            json!({"albums": list(&v, "list").iter().map(|x| json!({"album_id": x["id"], "name": x["name"], "photos": x["item_count"], "shared": x["shared"], "from": num(&x["start_time"]).map(|t| t * 1000), "until": num(&x["end_time"]).map(|t| t * 1000)})).collect::<Vec<_>>()})
        }
        "photos_metadata" => {
            let p = one(json!(["resolution", "exif", "tag", "description", "gps", "address", "person", "rating"])).await?;
            let mut v = photo_view(&p);
            let m = &p["additional"];
            v["camera"] = m["exif"].clone();
            v["description"] = m["description"].clone();
            v["tags"] = json!(list(m, "tag").iter().map(|t| t["name"].clone()).collect::<Vec<_>>());
            v["people"] = json!(list(m, "person").iter().filter_map(|t| t["name"].as_str()).filter(|t| !t.is_empty()).collect::<Vec<_>>());
            v["place"] = pick(&m["address"], &["country", "state", "city", "district", "landmark"]);
            v["gps"] = m["gps"].clone();
            v["rating"] = m["rating"].clone();
            v
        }
        "photos_thumbnail" => {
            let p = one(json!(["thumbnail"])).await?;
            let key = p["additional"]["thumbnail"]["cache_key"].clone();
            let unit = p["additional"]["thumbnail"]["unit_id"].clone();
            let size = if text(a, "size").is_empty() { "m" } else { text(a, "size") };
            let id = if unit.is_null() { p["id"].clone() } else { unit };
            let (kind, data) = c.bytes(thumb, "get", 2, &[("id", id), ("cache_key", key), ("type", json!("unit")), ("size", json!(size))], 8 << 20).await?;
            picture(&kind, &data, photo_view(&p))?
        }
        _ => {
            let p = one(json!(["thumbnail"])).await?;
            let unit = p["additional"]["thumbnail"]["unit_id"].clone();
            let id = if unit.is_null() { p["id"].clone() } else { unit };
            let (kind, data) =
                c.bytes(down, "download", 2, &[("unit_id", json!([id])), ("cache_key", p["additional"]["thumbnail"]["cache_key"].clone())], 16 << 20).await?;
            json!({"photo": photo_view(&p), "type": kind, "size": data.len(), "content_base64": STANDARD.encode(data)})
        }
    })
}

// ---- downloads ----

const TASK: &str = "SYNO.DownloadStation.Task";

fn download_view(t: &Value) -> Value {
    let (size, done) = (num(&t["size"]).unwrap_or(0), num(&t["additional"]["transfer"]["size_downloaded"]).unwrap_or(0));
    json!({"download_id": t["id"], "name": t["title"], "type": t["type"], "state": t["status"], "size": size, "downloaded": done, "percent": (size > 0).then(|| (done as f64 * 1000.0 / size as f64).round() / 10.0),
        "bytes_per_second": num(&t["additional"]["transfer"]["speed_download"]), "folder": t["additional"]["detail"]["destination"].as_str().map(|d| format!("/{}", d.trim_start_matches('/'))), "error": t["status_extra"]["error_detail"]})
}
fn download_id(s: &str) -> Result<&str, Fail> {
    // Several ids are divided by commas, so one must not have any.
    if s.is_empty() || !s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-')) {
        Err(Fail::invalid("this is not the id of a download"))
    } else {
        Ok(s)
    }
}
async fn downloads(ctx: &Ctx<'_>, c: &Client, op: &str, a: &Map<String, Value>) -> Result<Value, Fail> {
    let more = ("additional", json!("detail,transfer"));
    let roots = files::roots(ctx);
    let seen = |t: &Value| roots.as_ref().is_none_or(|r| t["folder"].as_str().is_some_and(|p| r.iter().any(|r| files::within(r, p))));
    let get = |id: String| {
        let more = more.clone();
        async move {
            let v = c.call(TASK, "getinfo", 3, &[("id", json!(id)), more]).await?;
            list(&v, "tasks").first().filter(|t| t["status"].is_string()).map(download_view).ok_or_else(|| Fail::new("not_found", "There is no such download."))
        }
    };
    match op {
        "download_list" => {
            let v = c.call(TASK, "list", 3, &[("offset", json!(0)), ("limit", json!(-1)), more]).await?;
            return Ok(page("downloads", list(&v, "tasks").iter().map(download_view).filter(seen).collect(), a, 200));
        }
        "download_add" => {
            let url = text(a, "url").trim();
            let low = url.to_lowercase();
            if !["http://", "https://", "ftp://", "ftps://", "magnet:?"].iter().any(|p| low.starts_with(p))
                || url.chars().any(|c| c.is_control() || c.is_whitespace())
            {
                return Err(Fail::invalid("The address starts with http://, https://, ftp:// or magnet:"));
            }
            let mut q = vec![("uri", json!(url))];
            if !text(a, "to").is_empty() {
                let to = files::allowed(ctx, c, text(a, "to")).await?;
                files::must_be_folder(ctx, c, &to).await?;
                q.push(("destination", json!(to.trim_start_matches('/'))));
            } else if roots.is_some() {
                return Err(Fail::invalid("Say which allowed folder it goes to"));
            }
            c.call(TASK, "create", 3, &q).await?;
            return Ok(json!({"added": true, "note": "Ask for the list to see it."}));
        }
        _ => {}
    }
    let id = download_id(text(a, "download_id"))?.to_string();
    let t = get(id.clone()).await?;
    if !seen(&t) {
        return Err(Fail::new("outside", "This download goes to a folder outside the allowed ones."));
    }
    let method = match op {
        "download_status" => return Ok(t),
        "download_pause" => "pause",
        "download_resume" => "resume",
        _ => "delete",
    };
    let mut q = vec![("id", json!(id))];
    if method == "delete" {
        q.push(("force_complete", json!(false)));
    }
    let v = c.call(TASK, method, 3, &q).await?;
    if let Some(e) = v.as_array().and_then(|l| l.first()).and_then(|r| num(&r["error"])).filter(|e| *e != 0) {
        return Err(super::fault(TASK, method, &json!({"code": e})));
    }
    if method == "delete" { Ok(json!({"download_id": id, "name": t["name"], "removed": true})) } else { get(id).await }
}

pub(super) async fn run(ctx: &Ctx<'_>, c: &Arc<Client>, op: &str, a: &Map<String, Value>) -> Option<Result<Value, Fail>> {
    Some(match op {
        "list_cameras"
        | "camera_status"
        | "camera_snapshot"
        | "list_recordings"
        | "search_recordings"
        | "download_recording"
        | "camera_events"
        | "motion_events"
        | "surveillance_storage" => Box::pin(surveillance(ctx, c, op, a)).await,
        _ if op.starts_with("drive_") => Box::pin(drive(ctx, c, op, a)).await,
        _ if op.starts_with("photos_") => Box::pin(photos(ctx, c, op, a)).await,
        _ if op.starts_with("download_") => Box::pin(downloads(ctx, c, op, a)).await,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drive_places() {
        assert_eq!(drive_place("/mydrive/a/b").as_deref(), Some("/home/Drive/a/b"));
        assert_eq!(drive_place("/mydrive").as_deref(), Some("/home/Drive"));
        assert_eq!(drive_place("/team-folders/work/x").as_deref(), Some("/work/x"));
        for no in ["/team-folders", "/views/x", "/mydrive/../x", "x"] {
            assert!(drive_place(no).is_none(), "{no}");
        }
    }

    #[test]
    fn only_pictures_are_pictures() {
        assert!(picture("text/html", b"x", json!({})).is_err());
        assert_eq!(picture("image/jpeg", b"x", json!({})).unwrap()["_image"]["mime"], "image/jpeg");
    }

    #[test]
    fn downloads_are_read() {
        let v = download_view(
            &json!({"id": "dbid_1", "title": "x", "status": "downloading", "size": "200", "additional": {"transfer": {"size_downloaded": "50"}, "detail": {"destination": "downloads/a"}}}),
        );
        assert_eq!((v["percent"].as_f64(), v["folder"].as_str()), (Some(25.0), Some("/downloads/a")));
        assert!(download_id("a,b").is_err() && download_id("dbid_1").is_ok());
    }
}
