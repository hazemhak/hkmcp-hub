//! Remote Desktop through SSH, against the server of FreeRDP, which shares a virtual X screen.
//! Needs Xvfb, xterm, xsetroot and freerdp3-shadow-x11 with winpr3-utils. tests/windows.rs does the same with Windows itself.
#![cfg(target_os = "linux")]
mod common;
#[path = "common/desk.rs"]
mod desk;
#[path = "common/ssh.rs"]
mod ssh;
use common::*;
use desk::*;
use reqwest::Method;
use serde_json::json;
use ssh::Sshd;
use std::process::{Command, Stdio};

const COLOR: [u8; 3] = [0x20, 0x60, 0xA0];

struct Server {
    _procs: Vec<Proc>,
    port: u16,
    dir: tempfile::TempDir,
}
/// A screen in one colour with a terminal in it that writes what is typed to a file.
async fn server() -> Server {
    let dir = tempfile::tempdir().unwrap();
    let port = free_port();
    let display = format!(":{}", 200 + port % 700);
    let quiet = |c: &mut Command| Proc(c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().expect("see the top of tests/desktop.rs"));
    let mut procs = vec![quiet(Command::new("Xvfb").args([&display, "-screen", "0", "1024x768x24", "-nolisten", "tcp", "-noreset"]))];
    // The X server needs a moment until it lets programs in.
    eventually("the X server", async || {
        let c = Command::new("xsetroot").args(["-display", &display, "-solid", "#2060A0"]).stderr(Stdio::null()).status();
        c.expect("see the top of tests/desktop.rs").success()
    })
    .await;
    let typed = dir.path().join("typed");
    procs.push(quiet(Command::new("xterm").args([
        "-display",
        &display,
        "-geometry",
        "60x10+100+100",
        "-e",
        "sh",
        "-c",
        &format!("cat > {}", typed.display()),
    ])));
    let sam = dir.path().join("sam");
    assert!(
        Command::new("winpr-hash3")
            .args(["-u", "sam", "-p", "a good password", "-f", "sam"])
            .stdout(std::fs::File::create(&sam).unwrap())
            .status()
            .unwrap()
            .success()
    );
    let log = std::fs::File::create(dir.path().join("log")).unwrap();
    procs.push(Proc(
        Command::new("freerdp-shadow-cli3")
            .args([format!("/port:{port}"), "/bind-address:127.0.0.1".into(), format!("/sam-file:{}", sam.display()), "/sec:nla".into()])
            .env("DISPLAY", &display)
            .env("HOME", dir.path())
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap(),
    ));
    eventually("FreeRDP", async || tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_ok()).await;
    Server { _procs: procs, port, dir }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_desktop_in_the_browser() {
    let (hub, sshd, server) = (TestHub::new().await, Sshd::new(), server().await);
    hub.admin.post("/servers/native-windows/enabled", json!({"enabled": true})).await;
    let id = hub.admin.post("/native/targets", sshd.target("windows", "Desk")).await["id"].as_str().unwrap().to_string();
    let path = format!("/native/targets/{id}/desktop");
    let (cookie, csrf) = session(&hub.admin, PASSWORD).await;
    let open = async |more| Desk::open(&hub.admin, &cookie, &id, &csrf, more).await;
    let over = async |mut d: Desk| {
        assert!(d.until(40, |d| d.over.is_object()).await, "it did not end");
        d.over["code"].as_str().unwrap().to_string()
    };

    // Off until an administrator turns it on.
    assert_eq!(hub.admin.get(&path).await, json!({"enabled": false, "port": 3389, "username": "", "has_password": false}));
    assert_eq!(over(open(json!({})).await).await, "disabled");
    let (_, operator) = hub.user("olga", "operator").await;
    assert_eq!(operator.call(Method::GET, &path, None).await.0, 403);
    assert_eq!(operator.call(Method::PUT, &path, Some(json!({"enabled": true}))).await.0, 403);
    let save = async |v| hub.admin.call(Method::PUT, &path, Some(v)).await;
    assert_eq!(save(json!({"enabled": true, "password": "x"})).await.0, 400, "a password without a name");

    // The SSH connection signs in with a key, which Windows does not take here.
    assert_eq!(save(json!({"enabled": true, "port": server.port})).await.0, 200);
    assert_eq!(over(open(json!({})).await).await, "password_needed");
    let (_, v) = save(json!({"enabled": true, "port": server.port, "username": "sam", "password": "not the password"})).await;
    assert_eq!(v, json!({"enabled": true, "port": server.port, "username": "sam", "has_password": true}));
    assert_eq!(over(open(json!({})).await).await, "auth_failed");
    assert_eq!(save(json!({"enabled": true, "port": free_port(), "username": "sam"})).await.1["has_password"], true, "the password stays");
    assert_eq!(over(open(json!({})).await).await, "rdp_off");
    assert_eq!(save(json!({"enabled": true, "port": server.port, "username": "sam", "password": "a good password"})).await.0, 200);

    // Another page cannot use the browser's cookie, because it does not know the token.
    let mut d = Desk::open(&hub.admin, &cookie, &id, "wrong", json!({})).await;
    assert!(!d.until(5, |d| d.pictures > 0 || d.over.is_object()).await);

    let mut d = open(json!({"sound": true})).await;
    let came = d.until(20, |d| d.over.is_object() || d.whole() && d.share(COLOR) > 0.5).await;
    d.keep("freerdp");
    let log = std::fs::read_to_string(server.dir.path().join("log")).unwrap_or_default();
    assert!(came, "{} {} pictures, {} photos, whole {}, {}\n{log}\n{}", d.over, d.pictures, d.photos, d.whole(), d.share(COLOR), hub.log());
    assert_eq!((d.width, d.height), (1024, 768));
    println!("{} pictures, {} bytes, {} photos", d.pictures, d.bytes, d.photos);

    // Mouse and keys: the terminal writes down what it gets.
    d.send(json!([{"k": "move", "x": 300, "y": 180}, {"k": "button", "x": 300, "y": 180, "button": 0, "down": true}, {"k": "button", "x": 300, "y": 180, "button": 0, "down": false}])).await;
    d.press(&["KeyH"]).await;
    d.press(&["KeyI"]).await;
    d.press(&["ShiftLeft", "Digit1"]).await;
    d.press(&["Enter"]).await;
    let typed = server.dir.path().join("typed");
    let mut ok = false;
    for _ in 0..40 {
        d.until(1, |_| false).await;
        ok = std::fs::read_to_string(&typed).unwrap().contains("hi!\n");
        if ok {
            break;
        }
    }
    assert!(ok, "typed: {:?}", std::fs::read_to_string(&typed));

    // Turning it off ends what is open.
    assert_eq!(save(json!({"enabled": false, "port": server.port, "username": "sam"})).await.0, 200);
    assert_eq!(over(d).await, "changed");
    eventually("the history", async || hub.admin.get("/native/activity?manager=windows").await.to_string().contains("windows_remote_desktop")).await;
    assert!(!hub.log().contains("a good password") && !hub.log().contains("not the password"));
}
