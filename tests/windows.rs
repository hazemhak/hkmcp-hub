//! The Windows Manager on a real Windows computer: this one, first through Windows itself and then over SSH.
//! What changes the computer uses a program, a task and a folder of its own, and only runs on GitHub's throwaway machines.
#![cfg(windows)]
mod common;
#[path = "common/desk.rs"]
mod desk;
use common::*;
use reqwest::Method;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

async fn try_run(hub: &TestHub, op: &str, id: &str, params: Value) -> Result<Value, Value> {
    let mut p = json!({"computer_id": id});
    p.as_object_mut().unwrap().extend(params.as_object().cloned().unwrap());
    let t = Instant::now();
    let (s, v) = hub.admin.call(Method::POST, "/native/run", Some(json!({"op": op, "params": p, "confirm": true}))).await;
    let short: String = v.to_string().chars().take(400).collect();
    println!("{:>6} ms  {op}  {short}", t.elapsed().as_millis());
    if s == 200 { Ok(v) } else { Err(v["error"].clone()) }
}
async fn run(hub: &TestHub, op: &str, id: &str, params: Value) -> Value {
    let v = try_run(hub, op, id, params).await.unwrap_or_else(|e| panic!("{op}: {e}"));
    // What Windows PowerShell 5.1 makes of a missing value. The dashboard cannot show it.
    assert!(!v.to_string().contains(":{}"), "{op}: {v}");
    v
}
fn list<'a>(v: &'a Value, k: &str) -> &'a Vec<Value> {
    v[k].as_array().unwrap_or_else(|| panic!("no {k} in {v}"))
}

async fn everything(hub: &TestHub, id: &str) {
    run(hub, "windows_connect", id, json!({})).await;
    let v = hub.admin.get(&format!("/native/targets/{id}")).await;
    let f = &v["facts"];
    println!("{f:#}\nlimits: {}", v["limits"]);
    assert!(f["os"].as_str().is_some_and(|o| o.contains("Windows")) && f["build"].as_str().is_some_and(|b| b.contains('.')), "{f}");
    assert!(f["memory"].as_u64().unwrap() > 1 << 30 && f["powershell"].is_string(), "{f}");
    let v = run(hub, "windows_system_status", id, json!({})).await;
    assert!(
        v["memory"]["percent"].as_f64().unwrap() > 0.0
            && v["cpu"]["percent"].is_number()
            && !list(&v, "disks").is_empty()
            && v["uptime"]["seconds"].as_i64().unwrap() > 0,
        "{v}"
    );
    for op in [
        "windows_system_info",
        "windows_cpu_usage",
        "windows_memory_usage",
        "windows_disk_usage",
        "windows_gpu_info",
        "windows_uptime",
        "windows_pending_reboot",
        "windows_update_history",
    ] {
        run(hub, op, id, json!({})).await;
    }
    assert!(!list(&run(hub, "windows_network_info", id, json!({})).await, "adapters").is_empty());
    let v = run(hub, "windows_list_processes", id, json!({"sort": "memory", "limit": 5})).await;
    let p = &list(&v, "processes")[0];
    run(hub, "windows_process_info", id, json!({"pid": p["pid"]})).await;
    let v = run(hub, "windows_list_services", id, json!({"filter": "EventLog"})).await;
    assert!(list(&v, "services").iter().any(|s| s["name"] == "EventLog" && s["state"] == "running"), "{v}");
    assert_eq!(run(hub, "windows_service_info", id, json!({"service": "EventLog"})).await["state"], "running");
    assert!(run(hub, "windows_list_applications", id, json!({})).await["total"].as_u64().unwrap() > 3);
    let v = run(hub, "windows_event_logs", id, json!({"log": "System", "limit": 5})).await;
    assert!(!list(&v, "events").is_empty(), "{v}");
    run(hub, "windows_recent_errors", id, json!({})).await;
    let v = run(hub, "windows_list_tasks", id, json!({})).await;
    let t = &list(&v, "tasks")[0];
    run(hub, "windows_task_info", id, json!({"task": t["path"]})).await;
    // What Windows depends on is refused even for administrators.
    let v = run(hub, "windows_list_processes", id, json!({"filter": "lsass"})).await;
    let e = try_run(hub, "windows_stop_process", id, json!({"pid": list(&v, "processes")[0]["pid"], "name": "lsass"})).await.unwrap_err();
    assert_eq!(e["code"], "refused_critical", "{e}");
    let e = try_run(hub, "windows_service_info", id, json!({"service": "no-such-service"})).await.unwrap_err();
    assert_eq!(e["code"], "not_found", "{e}");

    // PowerShell.
    let ps = async |c: &str| run(hub, "windows_powershell", id, json!({"command": c})).await;
    let v = ps("Write-Output 'héllo مرحبا'; Write-Host h; Write-Warning w; cmd /c 'echo c & exit 5'").await;
    assert_eq!(v["exit_code"], 5, "{v}");
    assert!(v["stdout"].as_str().unwrap().contains("héllo مرحبا") && v["stderr"].as_str().unwrap().contains("WARNING: w"), "{v}");
    let pid = ps("$x = 1; $PID").await["stdout"].clone();
    let v = ps("\"$x\"; $PID").await;
    assert_eq!(v["stdout"].as_str().unwrap().trim(), pid.as_str().unwrap().trim(), "the session was not reused, or kept a variable: {v}");
    let v = run(hub, "windows_powershell", id, json!({"command": "Get-Service EventLog | Select-Object Name, Status", "json": true})).await;
    assert_eq!(v["result"]["Name"], "EventLog", "{v}");
    let t = Instant::now();
    let v = run(hub, "windows_powershell", id, json!({"command": "ping -n 60 127.0.0.1", "timeout_secs": 2})).await;
    assert!(v["timed_out"] == true && t.elapsed() < Duration::from_secs(20), "{v}");
    let v = ps("(Get-Process ping -ErrorAction SilentlyContinue | Measure-Object).Count").await;
    println!("ping processes after the time limit: {}", v["stdout"]);

    // Files.
    let dir = tempfile::tempdir().unwrap();
    let d = std::path::absolute(dir.path()).unwrap().display().to_string();
    let drives = run(hub, "windows_list_drives", id, json!({})).await;
    assert!(list(&drives, "drives").iter().any(|x| x["name"].as_str().is_some_and(|n| n.starts_with("C:"))), "{drives}");
    let file = format!("{d}\\ملف 'x' [1] 文件.txt");
    run(hub, "windows_write_file", id, json!({"path": file, "content": "one\r\n"})).await;
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "one\r\n");
    assert_eq!(run(hub, "windows_read_file", id, json!({"path": file})).await["content"], "one\r\n");
    assert_eq!(try_run(hub, "windows_write_file", id, json!({"path": file, "content": "two"})).await.unwrap_err()["code"], "exists");
    let v = run(hub, "windows_write_file", id, json!({"path": file, "content": "two", "overwrite": true, "backup": true})).await;
    assert_eq!(std::fs::read_to_string(v["backup"].as_str().unwrap()).unwrap(), "one\r\n");
    let v = run(hub, "windows_list_directory", id, json!({"path": d})).await;
    assert_eq!(v["total"], 2, "{v}");
    run(hub, "windows_file_action", id, json!({"action": "create_directory", "path": format!("{d}\\a\\b")})).await;
    run(hub, "windows_file_action", id, json!({"action": "copy", "path": file, "to": format!("{d}\\a\\c.txt")})).await;
    run(hub, "windows_file_action", id, json!({"action": "move", "path": format!("{d}\\a\\c.txt"), "to": format!("{d}\\a\\b\\d.txt")})).await;
    run(hub, "windows_file_action", id, json!({"action": "rename", "path": format!("{d}\\a\\b\\d.txt"), "name": "e.txt"})).await;
    let v = run(hub, "windows_search_files", id, json!({"path": d, "name": "E.TXT"})).await;
    assert_eq!(list(&v, "entries").len(), 1, "{v}");
    assert_eq!(run(hub, "windows_file_info", id, json!({"path": format!("{d}\\a\\b\\e.txt")})).await["size"], 3);
    assert_eq!(try_run(hub, "windows_read_file", id, json!({"path": format!("{d}\\none.txt")})).await.unwrap_err()["code"], "not_found");
    assert_eq!(try_run(hub, "windows_delete_file", id, json!({"path": format!("{d}\\a")})).await.unwrap_err()["code"], "not_empty");
    run(hub, "windows_delete_file", id, json!({"path": format!("{d}\\a"), "recursive": true})).await;
    assert!(!std::path::Path::new(&d).join("a").exists());
    // Streams both ways.
    let big: Vec<u8> = (0..5_000_001u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
    let at = |k: &str| {
        format!(
            "{}/api/v1/native/targets/{id}/{k}?path={}",
            hub.base(),
            percent_encoding::utf8_percent_encode(&format!("{d}\\big.bin"), percent_encoding::NON_ALPHANUMERIC)
        )
    };
    let r = hub.admin.http.post(at("upload")).header("x-csrf-token", &hub.admin.csrf).body(big.clone()).send().await.unwrap();
    assert_eq!(r.status(), 200, "{}", r.text().await.unwrap());
    assert!(std::fs::read(format!("{d}\\big.bin")).unwrap() == big);
    assert!(hub.admin.http.get(at("download")).send().await.unwrap().bytes().await.unwrap() == big);
    // Short names, streams and device names are other ways to the same or to worse places.
    for bad in ["C:\\PROGRA~1", "C:\\x.txt:hidden", "\\\\.\\C:", "C:\\a\\..\\b", "relative.txt"] {
        let e = try_run(hub, "windows_file_info", id, json!({"path": bad})).await;
        println!("{bad}: {e:?}");
    }
    let (s, v) =
        hub.admin.call(Method::POST, &format!("/native/targets/{id}/permissions"), Some(json!({"rule": {"profile": "operator"}, "allowed_paths": [d]}))).await;
    assert_eq!(s, 200, "{v}");
    let c = hub.mcp("", &hub.key(json!({"name": format!("k{id}")})).await).await;
    let ask = async |p: &str| say(&c, "windows_files", json!({"action": "info", "computer_id": id, "path": p})).await;
    std::os::windows::fs::symlink_dir("C:\\Windows", format!("{d}\\out")).unwrap();
    assert!(!ask(&format!("{d}\\big.bin")).await.contains("\"error\""));
    for p in ["C:\\Windows\\win.ini".to_string(), format!("{d}\\out\\win.ini"), format!("{d}x")] {
        assert!(ask(&p).await.contains("\"outside\""), "{p}: {}", ask(&p).await);
    }

    if std::env::var("GITHUB_ACTIONS").is_err() {
        return;
    }
    // A program of our own is started and stopped, and so is a task.
    let ping = "C:\\Windows\\System32\\PING.EXE";
    let v = run(hub, "windows_start_application", id, json!({"path": ping, "arguments": ["-n", "600", "127.0.0.1"]})).await;
    let e = try_run(hub, "windows_stop_process", id, json!({"pid": v["pid"], "name": "notepad"})).await.unwrap_err();
    assert_eq!(e["code"], "changed", "{e}");
    run(hub, "windows_stop_process", id, json!({"pid": v["pid"], "name": "PING"})).await;
    let task = format!("hub-test-{}", &id[..8]);
    run(hub, "windows_powershell", id, json!({"command": format!("schtasks /create /tn {task} /sc once /st 00:00 /tr 'cmd /c exit 0' /f")})).await;
    let path = format!("\\{task}");
    run(hub, "windows_task_action", id, json!({"task": path, "action": "disable"})).await;
    assert_eq!(run(hub, "windows_task_info", id, json!({"task": path})).await["enabled"], false);
    run(hub, "windows_task_action", id, json!({"task": path, "action": "enable"})).await;
    run(hub, "windows_task_action", id, json!({"task": path, "action": "run"})).await;
    run(hub, "windows_powershell", id, json!({"command": format!("schtasks /delete /tn {task} /f")})).await;
    // The print spooler is not needed on a build machine.
    if run(hub, "windows_service_info", id, json!({"service": "Spooler"})).await["state"] == "running" {
        run(hub, "windows_service_action", id, json!({"service": "Spooler", "action": "restart"})).await;
        assert_eq!(run(hub, "windows_service_action", id, json!({"service": "Spooler", "action": "stop"})).await["state"], "stopped");
        run(hub, "windows_set_service_startup", id, json!({"service": "Spooler", "startup": "manual"})).await;
        assert_eq!(run(hub, "windows_service_info", id, json!({"service": "Spooler"})).await["startup"], "manual");
    }
    // These depend on what the machine has and on Microsoft's servers, so any clear answer will do.
    for op in ["windows_check_app_updates", "windows_check_updates"] {
        if let Err(e) = try_run(hub, op, id, json!({})).await {
            assert_ne!(e["code"], "internal", "{op}: {e}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn this_computer() {
    let hub = TestHub::new().await;
    hub.admin.post("/servers/native-windows/enabled", json!({"enabled": true})).await;
    let t = json!({"manager": "windows", "name": "here", "mcp_enabled": true, "local": true});
    older(&hub, t.clone()).await;
    hub.admin.post("/native/test", t.clone()).await;
    let id = hub.admin.post("/native/targets", t).await["id"].as_str().unwrap().to_string();
    everything(&hub, &id).await;
}

/// Over SSH, where the machine has been prepared: HKMCP_TEST_WINSSH_KEY names a private key that may sign in.
#[tokio::test(flavor = "multi_thread")]
async fn over_ssh() {
    let Ok(key) = std::env::var("HKMCP_TEST_WINSSH_KEY") else {
        eprintln!("skipped: HKMCP_TEST_WINSSH_KEY is not set");
        return;
    };
    let hub = TestHub::new().await;
    hub.admin.post("/servers/native-windows/enabled", json!({"enabled": true})).await;
    let mut t = json!({"manager": "windows", "name": "there", "mcp_enabled": true, "host": "127.0.0.1", "username": std::env::var("USERNAME").unwrap(), "auth": "key",
        "secret": {"key": std::fs::read_to_string(key).unwrap()}});
    let (_, v) = hub.admin.call(Method::POST, "/native/test", Some(t.clone())).await;
    assert_eq!(v["error"]["code"], "host_key_unknown", "{v}");
    t["host_key"] = v["error"]["key"].clone();
    let v = hub.admin.post("/native/test", t.clone()).await;
    println!("{v:#}");
    let id = hub.admin.post("/native/targets", t.clone()).await["id"].as_str().unwrap().to_string();
    everything(&hub, &id).await;

    older(&hub, t).await;
}

/// The desktop of an account that was made for this test, with HKMCP_TEST_RDP_PASSWORD. The computer signs in to itself.
#[tokio::test(flavor = "multi_thread")]
async fn remote_desktop() {
    use desk::*;
    let (Ok(key), Ok(password)) = (std::env::var("HKMCP_TEST_WINSSH_KEY"), std::env::var("HKMCP_TEST_RDP_PASSWORD")) else {
        eprintln!("skipped: HKMCP_TEST_WINSSH_KEY and HKMCP_TEST_RDP_PASSWORD are not set");
        return;
    };
    const ACCOUNT: &str = "hkmcp-desk";
    let hub = TestHub::new().await;
    hub.settings(|s| s["logs"]["level"] = json!("debug")).await;
    hub.admin.post("/servers/native-windows/enabled", json!({"enabled": true})).await;
    let mut t = json!({"manager": "windows", "name": "desk", "host": "127.0.0.1", "username": std::env::var("USERNAME").unwrap(), "auth": "key",
        "secret": {"key": std::fs::read_to_string(key).unwrap()}});
    t["host_key"] = hub.admin.call(Method::POST, "/native/test", Some(t.clone())).await.1["error"]["key"].clone();
    let id = hub.admin.post("/native/targets", t).await["id"].as_str().unwrap().to_string();
    let path = format!("/native/targets/{id}/desktop");

    let v = hub.admin.post(&format!("{path}/state"), json!({})).await;
    println!("before: {v}");
    let v = hub.admin.post(&format!("{path}/state"), json!({"turn_on": true})).await;
    println!("after: {v}");
    assert!(v["supported"] == true && v["on"] == true && v["listens"] == true, "{v}");
    let port = v["port"].clone();
    let save = async |password: &str| {
        let b = json!({"enabled": true, "port": port, "username": ACCOUNT, "password": password});
        assert_eq!(hub.admin.call(Method::PUT, &path, Some(b)).await.0, 200);
    };
    let (cookie, csrf) = session(&hub.admin, PASSWORD).await;
    let open = async |more| Desk::open(&hub.admin, &cookie, &id, &csrf, more).await;
    save("not the password").await;
    let mut d = open(json!({})).await;
    assert!(d.until(60, |d| d.over.is_object()).await);
    assert_eq!(d.over["code"], "auth_failed", "{}", d.over);
    save(&password).await;

    let began = Instant::now();
    let mut d = open(json!({"width": 1280, "height": 800, "sound": true})).await;
    let came = d.until(60, |d| d.over.is_object() || d.whole()).await;
    assert!(came && d.over.is_null(), "{} after {} pictures", d.over, d.pictures);
    assert_eq!((d.width, d.height), (1280, 800));
    println!("SPEED whole screen after {} ms, {} bytes", began.elapsed().as_millis(), d.bytes);
    // The first sign-in of an account makes its folders, which takes a while.
    let running = async |name: &str| {
        let c = format!(
            "@(Get-CimInstance Win32_Process -Filter \"Name='{name}'\" | Where-Object {{ (Invoke-CimMethod -InputObject $_ -MethodName GetOwner).User -eq '{ACCOUNT}' }}).Count"
        );
        run(&hub, "windows_powershell", &id, json!({"command": c, "timeout_secs": 30})).await["stdout"].as_str().unwrap().trim().parse::<u32>().unwrap() > 0
    };
    let mut up = false;
    for _ in 0..60 {
        d.until(3, |_| false).await;
        up = running("explorer.exe").await;
        if up {
            break;
        }
    }
    d.keep("windows-signed-in");
    assert!(up, "nobody is signed in: {}", d.over);
    d.until(20, |_| false).await;
    d.keep("windows-desktop");

    // One run on GitHub takes long, so it goes on after a problem and names all of them at the end.
    let mut wrong: Vec<String> = vec![];
    let mut check = |ok: bool, what: String| {
        if !ok {
            println!("WRONG {what}");
            wrong.push(what);
        }
    };
    // Keys, letters of any language, and the clipboard both ways.
    let mut there = false;
    for _ in 0..4 {
        d.press(&["MetaLeft", "KeyR"]).await;
        d.until(3, |_| false).await;
        d.send(json!([{"k": "text", "text": "notepad\n"}])).await;
        d.until(6, |_| false).await;
        there = running("notepad.exe").await;
        if there {
            break;
        }
    }
    d.keep("windows-notepad");
    check(there, format!("Notepad did not start: {}", d.over));
    let long: String = (0..60).map(|n| format!("word{n} ")).collect();
    d.send(json!([{"k": "text", "text": format!("Grüße سلام 🙂 {long}")}])).await;
    d.press(&["ShiftLeft", "KeyA"]).await;
    d.send(json!([{"k": "clip", "text": "from the\nbrowser"}])).await;
    d.until(2, |_| false).await;
    d.press(&["ControlLeft", "KeyV"]).await;
    d.until(2, |_| false).await;
    d.press(&["ControlLeft", "KeyA"]).await;
    d.press(&["ControlLeft", "KeyC"]).await;
    let text = format!("Grüße سلام 🙂 {long}Afrom the\nbrowser");
    let copied = d.until(20, |d| d.clips.iter().any(|c| *c == text)).await;
    d.keep("windows-text");
    check(copied, format!("copied: {:?}", d.clips));
    check(d.pointers > 0, "no pointer".into());

    // The mouse: the right button opens a menu, the left one on the empty desktop closes it again.
    let before = d.rgb.clone();
    for (button, x, name) in [(2, 640, "windows-menu"), (0, 1200, "windows-menu-closed")] {
        for down in [true, false] {
            d.send(json!([{"k": "button", "x": x, "y": 300, "button": button, "down": down}])).await;
        }
        d.until(3, |_| false).await;
        d.keep(name);
        check(button == 0 || d.rgb != before, "the right button did nothing".into());
    }

    // A new size, without signing in again.
    d.send(json!([{"k": "size", "width": 1600, "height": 900, "scale": 125}])).await;
    let new = d.until(30, |d| d.over.is_object() || (d.width, d.height) == (1600, 900) && d.whole()).await;
    d.until(3, |_| false).await;
    d.keep("windows-resized");
    check(new && d.over.is_null(), format!("new size: {} {}x{}", d.over, d.width, d.height));

    d.press(&["MetaLeft", "KeyR"]).await;
    d.until(2, |_| false).await;
    d.send(json!([{"k": "text", "text": "powershell -c \"(New-Object Media.SoundPlayer (dir C:\\Windows\\Media\\*.wav)[0].FullName).PlaySync()\"\n"}])).await;
    let heard = d.until(25, |d| d.sound > 50_000).await;
    println!("{} bytes of sound", d.sound);
    d.keep("windows-sound");
    for l in hub.log().lines().filter(|l| l.contains("sound") || l.contains("ironrdp")).take(40) {
        println!("LOG {l}");
    }
    check(heard, "no sound".into());

    // Somebody else with the same account takes over, and finds the programs as they were.
    let mut second = open(json!({"width": 1280, "height": 800})).await;
    d.until(40, |d| d.over.is_object()).await;
    check(d.over["code"] == "taken", format!("taken over: {}", d.over));
    assert!(second.until(40, |d| d.over.is_object() || d.whole()).await && second.over.is_null(), "{}", second.over);
    second.until(3, |_| false).await;
    second.keep("windows-second");
    check(running("notepad.exe").await, "Notepad is gone".into());
    println!("{} pictures, {} photos, {} bytes", d.pictures, d.photos, d.bytes);
    second.press(&["MetaLeft", "KeyR"]).await;
    second.until(2, |_| false).await;
    second.send(json!([{"k": "text", "text": "taskkill /f /im notepad.exe\n"}])).await;
    second.until(4, |_| false).await;
    second.keep("windows-before-signing-out");
    second.press(&["MetaLeft", "KeyR"]).await;
    second.until(2, |_| false).await;
    second.send(json!([{"k": "text", "text": "logoff\n"}])).await;
    if !second.until(20, |d| d.over.is_object()).await {
        // Windows still works on the first sign-in of the account, and asks. "Sign out anyway" is there.
        for down in [true, false] {
            second.send(json!([{"k": "button", "x": 430, "y": 616, "button": 0, "down": down}])).await;
        }
        second.until(60, |d| d.over.is_object()).await;
    }
    second.keep("windows-signed-out");
    check(second.over["code"] == "signed_out", format!("signed out: {}", second.over));
    assert!(!hub.log().contains(&password));
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Files arrive whole, also through a link, for which Windows itself says 0 bytes.
async fn downloads(hub: &TestHub, id: &str) {
    let dir = tempfile::tempdir().unwrap();
    let d = std::path::absolute(dir.path()).unwrap();
    std::fs::write(d.join("small.txt"), "hello").unwrap();
    std::fs::write(d.join("big.bin"), vec![7u8; 3_000_001]).unwrap();
    std::fs::write(d.join("empty.txt"), "").unwrap();
    std::os::windows::fs::symlink_file(d.join("big.bin"), d.join("link.bin")).unwrap();
    for (name, size) in [("small.txt", 5), ("big.bin", 3_000_001), ("link.bin", 3_000_001), ("empty.txt", 0)] {
        let path = d.join(name).display().to_string();
        let path = format!("/native/targets/{id}/download?path={}", percent_encoding::utf8_percent_encode(&path, percent_encoding::NON_ALPHANUMERIC));
        let v = hub.admin.get(&format!("{path}&check=true")).await;
        let r = hub.admin.http.get(format!("{}/api/v1{path}", hub.base())).send().await.unwrap();
        let (status, got) = (r.status(), r.bytes().await.unwrap().len());
        println!("download {name}: {v}, {status}, {got} bytes");
        assert!(v["size"] == size && status == 200 && got == size, "{name}");
    }
}

/// Most computers only have the PowerShell that comes with Windows. Its sessions have to answer again and again as well.
async fn older(hub: &TestHub, mut t: Value) {
    t["name"] = json!("older PowerShell");
    t["config"] = json!({"shell": "powershell"});
    let id = hub.admin.post("/native/targets", t).await["id"].as_str().unwrap().to_string();
    let mut pids = std::collections::HashSet::new();
    for _ in 0..20 {
        let c = "hostname; $PID; [GC]::Collect(); [GC]::WaitForPendingFinalizers(); $PSVersionTable.PSVersion.Major";
        let v = run(hub, "windows_powershell", &id, json!({"command": c, "timeout_secs": 20})).await;
        let lines: Vec<_> = v["stdout"].as_str().unwrap().lines().collect();
        assert!(v["exit_code"] == 0 && lines.len() == 3 && lines[2] == "5", "{v}");
        pids.insert(lines[1].to_string());
        run(hub, "windows_uptime", &id, json!({})).await;
        run(hub, "windows_pending_reboot", &id, json!({})).await;
    }
    assert_eq!(pids.len(), 1, "one session is kept and used again");
    downloads(hub, &id).await;
    // The script is a readable file that only administrators can change.
    let c = "$p = Join-Path $env:ProgramFiles 'HKMCP Windows Manager\\HKMCP-Windows-Manager.ps1'; (Get-Content $p -TotalCount 1); @((Get-Acl $p).Access | Where-Object { $_.IdentityReference -like '*\\Users' -and $_.FileSystemRights -match 'Write|Modify|FullControl' }).Count";
    let v = run(hub, "windows_powershell", &id, json!({"command": c})).await;
    let lines: Vec<_> = v["stdout"].as_str().unwrap().lines().collect();
    assert!(lines.len() == 2 && lines[0].starts_with("# HKMCP Hub") && lines[1] == "0", "{v}");
}

/// How long simple things take once connected, and what the hub costs. Printed for docs/PERFORMANCE.md, not judged.
#[tokio::test(flavor = "multi_thread")]
async fn speed() {
    let hub = TestHub::new().await;
    hub.admin.post("/servers/native-windows/enabled", json!({"enabled": true})).await;
    let mut all = vec![("local", json!({"manager": "windows", "name": "here", "mcp_enabled": true, "local": true}))];
    if let Ok(key) = std::env::var("HKMCP_TEST_WINSSH_KEY") {
        let mut t = json!({"manager": "windows", "name": "there", "mcp_enabled": true, "host": "127.0.0.1", "username": std::env::var("USERNAME").unwrap(), "auth": "key",
            "secret": {"key": std::fs::read_to_string(key).unwrap()}});
        let (_, v) = hub.admin.call(Method::POST, "/native/test", Some(t.clone())).await;
        t["host_key"] = v["error"]["key"].clone();
        all.push(("ssh", t.clone()));
        t["name"] = json!("older PowerShell");
        t["config"] = json!({"shell": "powershell"});
        all.push(("ssh, PowerShell 5.1", t));
    }
    let dir = tempfile::tempdir().unwrap();
    for i in 0..100 {
        std::fs::write(dir.path().join(format!("file {i}")), "x").unwrap();
    }
    let pid = hub.proc.as_ref().unwrap().0.id();
    let mut first = String::new();
    for (kind, t) in all {
        let id = hub.admin.post("/native/targets", t).await["id"].as_str().unwrap().to_string();
        let t = Instant::now();
        run(&hub, "windows_powershell", &id, json!({"command": "hostname"})).await;
        println!("SPEED {kind}: connect, start PowerShell and first command {} ms", t.elapsed().as_millis());
        for (op, p) in [
            ("windows_powershell", json!({"command": "hostname"})),
            ("windows_powershell", json!({"command": "(Get-Service EventLog).Status"})),
            ("windows_memory_usage", json!({})),
            ("windows_uptime", json!({})),
            ("windows_system_status", json!({})),
            ("windows_list_processes", json!({"limit": 50})),
            ("windows_list_services", json!({"limit": 50})),
            ("windows_list_directory", json!({"path": dir.path().display().to_string()})),
        ] {
            let mut body = p.clone();
            body["computer_id"] = json!(id);
            let mut v = vec![];
            for _ in 0..15 {
                let t = Instant::now();
                let (s, r) = hub.admin.call(Method::POST, "/native/run", Some(json!({"op": op, "params": body, "confirm": true}))).await;
                assert_eq!(s, 200, "{op}: {r}");
                v.push(t.elapsed().as_secs_f64() * 1000.0);
            }
            v.sort_by(f64::total_cmp);
            println!("SPEED {kind}: {op} {p} median {:.1} ms, slowest {:.1} ms", v[7], v[14]);
        }
        let look = json!({"command": format!("$p = Get-Process -Id {pid}; $w = Get-Process -Id $PID; '{{0:N1}} MB hub, {{1:N2}} s processor time, {{2:N1}} MB PowerShell session' -f ($p.WorkingSet64/1MB), $p.CPU, ($w.WorkingSet64/1MB)")});
        println!("SPEED {kind}: {}", run(&hub, "windows_powershell", &id, look.clone()).await["stdout"]);
        tokio::time::sleep(Duration::from_secs(20)).await;
        println!("SPEED {kind}: 20 quiet seconds later {}", run(&hub, "windows_powershell", &id, look).await["stdout"]);
        first = id;
    }
    assert!(!first.is_empty());
}
