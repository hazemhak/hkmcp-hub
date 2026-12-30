//! The root half of Secure Access. systemd starts it when the hub connects, and it ends when it is idle.
//!
//! It trusts nothing it is told: the request must carry the hub's key, name one of the actions in `Op`, and pass the checks
//! below. No value reaches a shell, and no action takes a command or a file name.
use super::*;
use std::{
    os::{
        fd::FromRawFd,
        unix::{fs::MetadataExt, fs::OpenOptionsExt, fs::PermissionsExt},
    },
    process::Stdio,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{UnixListener, UnixStream, unix::OwnedWriteHalf},
    sync::mpsc,
};

const IDLE: Duration = Duration::from_secs(120);
const MARK: &str = "# Added by HKMCP Hub\n";
const TOKEN_FILE: &str = "/etc/hkmcp-hub-tunnel.token";
const SYSCTL: &str = "/etc/sysctl.d/99-hkmcp-hub-tailscale.conf";
const RUN: &str = "/run/hkmcp-hub-access";

#[derive(Deserialize)]
struct Request {
    key: String,
    request: Op,
}

fn at(path: &str) -> PathBuf {
    test_dir().map_or_else(|| path.into(), |d| d.join("root").join(path.trim_start_matches('/')))
}
fn write(path: &str, data: &[u8], mode: u32) -> Result<()> {
    let to = at(path);
    let dir = to.parent().expect("an absolute path");
    std::fs::create_dir_all(dir)?;
    let tmp = to.with_extension("hkmcp-new");
    let _ = std::fs::remove_file(&tmp);
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(mode).open(&tmp).context(tmp.display())?;
    f.write_all(data)?;
    f.set_permissions(std::fs::Permissions::from_mode(mode))?;
    f.sync_all()?;
    std::fs::rename(&tmp, &to).context(to.display())
}
fn remove(path: &str) {
    let _ = std::fs::remove_file(at(path));
}

pub async fn run(data_dir: &Path) -> Result<()> {
    let test = test_dir();
    if test.is_none() && unsafe { libc::geteuid() } != 0 {
        bail!("only systemd starts this, as root");
    }
    let l = match &test {
        Some(d) => UnixListener::bind(d.join("access.sock"))?,
        None => {
            // systemd passes the socket it opened as file 3.
            let ours = std::env::var("LISTEN_PID").ok().and_then(|p| p.parse().ok()) == Some(std::process::id());
            if !ours || std::env::var("LISTEN_FDS").as_deref() != Ok("1") {
                bail!("only systemd starts this, through hkmcp-hub-access.socket");
            }
            let l = unsafe { std::os::unix::net::UnixListener::from_raw_fd(3) };
            l.set_nonblocking(true)?;
            UnixListener::from_std(l)?
        }
    };
    let busy = Arc::new(());
    loop {
        match tokio::time::timeout(IDLE, l.accept()).await {
            Ok(s) => {
                let (s, busy, dir) = (s?.0, busy.clone(), data_dir.to_path_buf());
                tokio::spawn(async move {
                    let _busy = busy;
                    if let Err(e) = answer(s, &dir).await {
                        eprintln!("request failed: {e}");
                    }
                });
            }
            Err(_) if Arc::strong_count(&busy) == 1 && test.is_none() => return Ok(()),
            Err(_) => {}
        }
    }
}

/// The hub's key, from a folder that another user controls: only a plain file of that user counts.
fn key(data_dir: &Path) -> Result<String> {
    use std::io::Read;
    let f = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(data_dir.join(KEY_FILE))?;
    let m = f.metadata()?;
    if !m.is_file() || m.mode() & 0o077 != 0 || m.uid() != std::fs::metadata(data_dir)?.uid() {
        bail!("the key of the hub is not a private file of the hub");
    }
    let mut s = String::new();
    f.take(200).read_to_string(&mut s)?;
    if s.len() < 40 {
        bail!("the key of the hub is not valid");
    }
    Ok(s)
}

async fn answer(s: UnixStream, data_dir: &Path) -> Result<()> {
    let (r, w) = s.into_split();
    let mut text = String::new();
    let read = BufReader::new(r.take(64 << 10)).read_line(&mut text).await.map(|_| ());
    let (tx, mut rx) = mpsc::channel::<String>(256);
    async fn send(w: &mut OwnedWriteHalf, v: Value) {
        // The hub may be gone. What was started is finished anyway.
        let _ = w.write_all(format!("{v}\n").as_bytes()).await;
    }
    let mut w = w;
    let work = async {
        read?;
        let q: Request = serde_json::from_str(&text).context("the request is not valid")?;
        if !crypto::ct_eq(&key(data_dir)?, &q.key) {
            bail!("the request does not come from the hub");
        }
        println!("{}", label(&q.request));
        perform(q.request, Out(tx)).await
    };
    let copy = async {
        while let Some(l) = rx.recv().await {
            send(&mut w, json!({"line": l})).await;
        }
    };
    let (r, ()) = tokio::join!(work, copy);
    send(
        &mut w,
        match &r {
            Ok(o) => json!({"output": o}),
            Err(e) => json!({"error": e.to_string()}),
        },
    )
    .await;
    r.map(|_| ())
}

/// For the system log. Keys and tokens stay out of it.
fn label(op: &Op) -> String {
    match op {
        Op::Up { reauth, auth_key } => format!("up, reauth {reauth}, with a key {}", auth_key.is_some()),
        Op::Tunnel { .. } => "tunnel".into(),
        o => serde_json::to_string(o).unwrap_or_default(),
    }
}

struct Out(mpsc::Sender<String>);
impl Out {
    async fn line(&self, l: &str) {
        let _ = self.0.send(l.to_string()).await;
    }

    /// Runs a program, passes its lines on, and returns them. `stop` can end it early.
    async fn until(&self, program: &str, args: &[&str], limit: Duration, stop: impl Fn(&str) -> bool) -> Result<String> {
        let Some(p) = find(program) else { bail!("{program} is not installed") };
        let mut c = tokio::process::Command::new(p)
            .args(args)
            .env("PATH", search_path())
            .env("LC_ALL", "C.UTF-8")
            .env("DEBIAN_FRONTEND", "noninteractive")
            // It could restart the hub in the middle of the work.
            .env("NEEDRESTART_SUSPEND", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .context(program)?;
        let (mut out, mut err) = (BufReader::new(c.stdout.take().expect("piped")).lines(), BufReader::new(c.stderr.take().expect("piped")).lines());
        let mut all: Vec<String> = vec![];
        let work = async {
            let (mut a, mut b) = (true, true);
            while a || b {
                let l = tokio::select! {
                    l = out.next_line(), if a => { let l = l?; a = l.is_some(); l }
                    l = err.next_line(), if b => { let l = l?; b = l.is_some(); l }
                };
                let Some(l) = l else { continue };
                if !l.trim().is_empty() {
                    self.line(&l).await;
                    all.push(l);
                    if stop(all.last().expect("just added")) {
                        return Ok(None);
                    }
                }
            }
            Ok::<_, crate::error::anyhow_lite::Error>(Some(c.wait().await?))
        };
        let r = tokio::time::timeout(limit, work).await;
        let text = all.join("\n");
        match r {
            Ok(r) => match r? {
                Some(st) if !st.success() => {
                    let last: Vec<&str> = all.iter().rev().take(6).rev().map(String::as_str).collect();
                    bail!("{}", if last.is_empty() { format!("{program} failed ({st})") } else { last.join(" ").chars().take(1500).collect() })
                }
                _ => Ok(text),
            },
            Err(_) => bail!("{program} did not finish in time. {}", all.last().map_or("", |l| l.as_str())),
        }
    }
    async fn run(&self, program: &str, args: &[&str], secs: u64) -> Result<String> {
        self.until(program, args, Duration::from_secs(secs), |_| false).await
    }

    async fn apt(&self, args: &[&str]) -> Result<String> {
        let mut a = vec!["-q", "-y", "-o", "DPkg::Lock::Timeout=300", "-o", "Dpkg::Options::=--force-confold", "-o", "Dpkg::Use-Pty=0"];
        a.extend(args);
        self.run("apt-get", &a, 800).await
    }
}

async fn download(url: &str, max: usize) -> Result<Vec<u8>> {
    crate::net::tls::install_crypto();
    let c = crate::net::ssrf::client(Default::default(), crate::net::ssrf::Redirects::Any, Duration::from_secs(20))?;
    let r = c.get(url).timeout(Duration::from_secs(60)).send().await.context(url)?;
    if r.status().as_u16() == 404 {
        bail!("there are no packages for this version of Ubuntu at {url}");
    }
    let b = r.error_for_status()?.bytes().await?;
    if b.is_empty() || b.len() > max {
        bail!("{url} did not answer with a key");
    }
    Ok(b.to_vec())
}

/// The providers' own package sources, as their instructions give them: key address, key file, list file, list line.
fn source(p: Program, ubuntu: &str) -> (String, &'static str, &'static str, String) {
    match p {
        Program::Tailscale => {
            let key = "/usr/share/keyrings/tailscale-archive-keyring.gpg";
            let base = "https://pkgs.tailscale.com/stable/ubuntu";
            (format!("{base}/{ubuntu}.noarmor.gpg"), key, "/etc/apt/sources.list.d/tailscale.list", format!("deb [signed-by={key}] {base} {ubuntu} main\n"))
        }
        Program::Cloudflared => {
            let key = "/usr/share/keyrings/cloudflare-main.gpg";
            let list = format!("deb [signed-by={key}] https://pkg.cloudflare.com/cloudflared any main\n");
            ("https://pkg.cloudflare.com/cloudflare-main.gpg".into(), key, "/etc/apt/sources.list.d/cloudflared.list", list)
        }
    }
}
fn ours(list: &str) -> bool {
    std::fs::read_to_string(at(list)).is_ok_and(|t| t.starts_with(MARK))
}

const LOGIN: &str = "https://login.tailscale.com/";
/// The address in a line that asks for something in the browser.
fn link(text: &str) -> Option<&str> {
    text.split_whitespace().find(|w| w.starts_with(LOGIN))
}

/// `tailscale up` with every option it asks to repeat.
fn keep_settings(error: &str) -> Option<Vec<String>> {
    let (_, rest) = error.split_once("all non-default settings:")?;
    let args: Vec<String> = rest.trim().strip_prefix("tailscale up ")?.split_whitespace().map(|a| a.replace(['"', '\''], "")).collect();
    if !args.iter().all(|a| a.starts_with("--")) {
        return None;
    }
    Some(std::iter::once("up".into()).chain(args).collect())
}

fn plain(s: &str, extra: &str, max: usize) -> bool {
    !s.is_empty() && s.len() <= max && !s.starts_with('-') && s.chars().all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
}
fn need(ok: bool, what: &str) -> Result<()> {
    if !ok {
        bail!("{what} is not valid");
    }
    Ok(())
}
fn check_mount(m: &Mount) -> Result<()> {
    let path = |p: &str| p.starts_with('/') && p.len() < 200 && p.chars().all(|c| c.is_ascii_alphanumeric() || "/-_".contains(c));
    let rest = m.target.strip_prefix("http://127.0.0.1:").or_else(|| m.target.strip_prefix("https+insecure://127.0.0.1:"));
    let ok = rest.is_some_and(|r| {
        let (port, p) = r.split_once('/').map_or((r, None), |(a, b)| (a, Some(b)));
        port.parse::<u16>().is_ok_and(|p| p != 0) && p.is_none_or(|p| path(&format!("/{p}")))
    });
    need(ok && path(&m.path), "the address of the hub")
}
const HTTPS_PORTS: [u16; 3] = [443, 8443, 10000];

fn set_args(p: &Prefs) -> Result<Vec<String>> {
    let mut a = vec!["set".to_string(), "--accept-risk=all".into()];
    if let Some(h) = &p.hostname {
        need(h.is_empty() || (plain(h, "-", 63) && !h.ends_with('-')), "the name")?;
        a.push(format!("--hostname={h}"));
    }
    if let Some(r) = &p.share_routes {
        need(
            r.len() <= 100 && r.iter().all(|n| n.addr() == n.network() && n.prefix_len() > 0),
            "a network (it must look like 192.168.1.0/24, with the first address of the network)",
        )?;
        a.push(format!("--advertise-routes={}", r.iter().map(ToString::to_string).collect::<Vec<_>>().join(",")));
    }
    if let Some(e) = &p.exit_node {
        need(e.is_empty() || e == "auto:any" || e.parse::<std::net::IpAddr>().is_ok(), "the exit node")?;
        a.push(format!("--exit-node={e}"));
    }
    for (name, v) in [
        ("accept-routes", p.accept_routes),
        ("accept-dns", p.accept_dns),
        ("advertise-exit-node", p.offer_exit_node),
        ("exit-node-allow-lan-access", p.exit_node_lan),
        ("shields-up", p.shields_up),
        ("ssh", p.ssh),
        ("auto-update", p.auto_update),
    ] {
        if let Some(v) = v {
            a.push(format!("--{name}={v}"));
        }
    }
    need(a.len() > 2, "an empty change")?;
    Ok(a)
}

/// systemd reads the token file as root and hands the token to the tunnel, so neither other users nor MCP servers see it.
/// `LoadCredential` would do the same, but it does not work in all containers.
fn tunnel_unit(cloudflared: &str) -> String {
    format!(
        "{MARK}[Unit]
Description=Cloudflare Tunnel of HKMCP Hub
After=network-online.target
Wants=network-online.target
StartLimitIntervalSec=0

[Service]
Type=exec
ExecStart={cloudflared} --no-autoupdate --metrics {TUNNEL_METRICS} tunnel run
EnvironmentFile={TOKEN_FILE}
DynamicUser=yes
Restart=always
RestartSec=5
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
PrivateDevices=yes
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectControlGroups=yes
RestrictSUIDSGID=yes
LockPersonality=yes
CapabilityBoundingSet=
RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6 AF_NETLINK

[Install]
WantedBy=multi-user.target
"
    )
}

async fn remove_tunnel(out: &Out) -> Result<()> {
    let file = format!("/etc/systemd/system/{TUNNEL_UNIT}");
    if at(&file).exists() {
        out.run("systemctl", &["disable", "--now", TUNNEL_UNIT], 60).await?;
        remove(&file);
        out.run("systemctl", &["daemon-reload"], 60).await?;
    }
    remove(TOKEN_FILE);
    Ok(())
}

async fn perform(op: Op, out: Out) -> Result<String> {
    match op {
        Op::Install { program } => {
            let ubuntu = match distribution() {
                Some(u) => u,
                None if test_dir().is_some() => "noble".into(),
                None => bail!("this can only install on Ubuntu"),
            };
            if find(program.name()).is_some() {
                bail!("{} is already installed", program.name());
            }
            let (url, key, list, line) = source(program, &ubuntu);
            // A source that somebody set up by hand stays as it is.
            if !at(list).exists() || ours(list) {
                out.line(&format!("Adding the package source of {}", program.name())).await;
                let data = if test_dir().is_some() { b"key".to_vec() } else { download(&url, 64 << 10).await? };
                write(key, &data, 0o644)?;
                write(list, format!("{MARK}{line}").as_bytes(), 0o644)?;
            }
            // Another source on this computer may be broken. The installation shows whether it matters.
            if let Err(e) = out.apt(&["update"]).await {
                out.line(&format!("Note: {e}")).await;
            }
            out.apt(&["install", program.name()]).await?;
            if program == Program::Tailscale {
                out.run("systemctl", &["enable", "--now", Unit::Tailscale.name()], 60).await?;
            }
            Ok(String::new())
        }
        Op::Update { program } => {
            if let Err(e) = out.apt(&["update"]).await {
                out.line(&format!("Note: {e}")).await;
            }
            out.apt(&["install", "--only-upgrade", program.name()]).await?;
            if program == Program::Cloudflared && at(&format!("/etc/systemd/system/{TUNNEL_UNIT}")).exists() {
                out.run("systemctl", &["try-restart", TUNNEL_UNIT], 60).await?;
            }
            Ok(String::new())
        }
        Op::Uninstall { program, forget } => {
            match program {
                Program::Tailscale if forget => {
                    // The device leaves the network, so no dead entry stays in the list.
                    if let Err(e) = out.run("tailscale", &["logout"], 30).await {
                        out.line(&format!("Note: {e}")).await;
                    }
                }
                Program::Tailscale => {}
                Program::Cloudflared => {
                    let other = service(Unit::OtherTunnel).await;
                    if other["exists"] == true {
                        bail!("another tunnel on this computer uses cloudflared. Remove that one first with: sudo cloudflared service uninstall");
                    }
                    remove_tunnel(&out).await?;
                }
            }
            out.apt(&[if forget { "purge" } else { "remove" }, program.name()]).await?;
            let (_, key, list, _) = source(program, "x");
            if ours(list) {
                remove(list);
                remove(key);
            }
            if program == Program::Tailscale {
                remove(SYSCTL);
                if forget {
                    let _ = std::fs::remove_dir_all(at("/var/lib/tailscale"));
                }
            }
            Ok(String::new())
        }
        Op::Service { unit, action } => {
            let (a, name) = (
                match action {
                    Action::Start => "start",
                    Action::Stop => "stop",
                    Action::Restart => "restart",
                },
                unit.name(),
            );
            // Stopping also counts for the next start of the computer, or it would come back by itself.
            match action {
                Action::Start => out.run("systemctl", &["enable", name], 60).await?,
                Action::Stop => out.run("systemctl", &["disable", name], 60).await?,
                Action::Restart => String::new(),
            };
            out.run("systemctl", &[a, name], 60).await
        }
        Op::Log { unit, lines } => {
            out.run("journalctl", &["-u", unit.name(), "-n", &lines.clamp(1, 1000).to_string(), "--no-pager", "-o", "short-iso"], 20).await
        }
        Op::Up { reauth, auth_key } => {
            let mut a = vec!["up".to_string(), "--timeout=60s".into()];
            if reauth {
                a.push("--force-reauth".into());
                a.push("--accept-risk=all".into());
            }
            let file = format!("{RUN}/auth-key-{}", crypto::new_id());
            if let Some(k) = &auth_key {
                need(k.starts_with("tskey-") && plain(k, "-_", 200), "the key")?;
                write(&file, k.as_bytes(), 0o600)?;
                a.push(format!("--auth-key=file:{}", at(&file).display()));
            }
            // Without a key it waits for the person in the browser. Tailscale goes on by itself after that.
            let limit = Duration::from_secs(70);
            let go = async |a: &[String]| out.until("tailscale", &a.iter().map(String::as_str).collect::<Vec<_>>(), limit, |l| link(l).is_some()).await;
            let mut r = go(&a).await;
            // It refuses when settings differ from its defaults, and names the options that keep them.
            if let Err(e) = &r
                && let Some(again) = keep_settings(&e.to_string())
            {
                r = go(&again).await;
            }
            remove(&file);
            Ok(link(&r?).unwrap_or("").to_string())
        }
        Op::Down => out.run("tailscale", &["down", "--accept-risk=all"], 30).await,
        Op::Logout => out.run("tailscale", &["logout"], 30).await,
        Op::Switch { account } => {
            need(plain(&account, "-_", 64), "the account")?;
            out.run("tailscale", &["switch", &account], 30).await
        }
        Op::Accounts => out.run("tailscale", &["switch", "--list", "--json"], 15).await,
        Op::ForgetAccount { account } => {
            need(plain(&account, "-_", 64), "the account")?;
            out.run("tailscale", &["switch", "remove", &account], 30).await
        }
        Op::Set { prefs, forwarding } => {
            let a = set_args(&prefs)?;
            if forwarding == Some(true) {
                // -e: a computer without IPv6 has no such value. Without forwarding, Linux drops what other devices send through this computer.
                write(SYSCTL, format!("{MARK}net.ipv4.ip_forward = 1\nnet.ipv6.conf.all.forwarding = 1\n").as_bytes(), 0o644)?;
                out.run("sysctl", &["-q", "-e", "-p", &at(SYSCTL).to_string_lossy()], 20).await?;
            }
            let a: Vec<&str> = a.iter().map(String::as_str).collect();
            let r = out.run("tailscale", &a, 30).await?;
            if forwarding == Some(false) {
                // The running value stays, because other programs may need it by now.
                remove(SYSCTL);
            }
            Ok(r)
        }
        Op::Serve { public, port, mounts } => {
            need(HTTPS_PORTS.contains(&port) && !mounts.is_empty() && mounts.len() <= 4, "the port")?;
            mounts.iter().try_for_each(check_mount)?;
            for m in &mounts {
                let (p, path) = (format!("--https={port}"), format!("--set-path={}", m.path));
                let a = [if public { "funnel" } else { "serve" }, "--bg", "--yes", &p, &path, &m.target];
                // A network that has https or Funnel off asks for it with a link.
                let r = out.until("tailscale", &a, Duration::from_secs(60), |l| link(l).is_some()).await?;
                if let Some(l) = link(&r) {
                    return Ok(l.to_string());
                }
            }
            Ok(String::new())
        }
        Op::ServeOff { port, paths } => {
            need(HTTPS_PORTS.contains(&port), "the port")?;
            for p in &paths {
                check_mount(&Mount { path: p.clone(), target: "http://127.0.0.1:1".into() })?;
                out.run("tailscale", &["serve", &format!("--https={port}"), &format!("--set-path={p}"), "off"], 30).await?;
            }
            Ok(String::new())
        }
        Op::Tunnel { token } => {
            need(plain(&token, "+/=_-", 4000), "the token of the tunnel")?;
            let Some(bin) = find("cloudflared") else { bail!("cloudflared is not installed") };
            write(TOKEN_FILE, format!("TUNNEL_TOKEN={token}\n").as_bytes(), 0o600)?;
            write(&format!("/etc/systemd/system/{TUNNEL_UNIT}"), tunnel_unit(&bin.to_string_lossy()).as_bytes(), 0o644)?;
            out.run("systemctl", &["daemon-reload"], 60).await?;
            out.run("systemctl", &["enable", TUNNEL_UNIT], 60).await?;
            out.run("systemctl", &["restart", TUNNEL_UNIT], 60).await?;
            Ok(String::new())
        }
        Op::TunnelRemove => remove_tunnel(&out).await.map(|()| String::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_hub_on_this_computer_is_a_target() {
        let ok = |path: &str, target: &str| check_mount(&Mount { path: path.into(), target: target.into() }).is_ok();
        assert!(ok("/", "http://127.0.0.1:8030") && ok("/mcp", "https+insecure://127.0.0.1:9000/mcp"));
        for t in [
            "http://127.0.0.1",
            "http://127.0.0.1:0",
            "http://10.0.0.1:80",
            "/etc",
            "text:x",
            "http://127.0.0.1:80@evil:1",
            "unix:/run/docker.sock",
            "http://127.0.0.1:80/a b",
        ] {
            assert!(!ok("/", t), "{t}");
        }
        assert!(!ok("--bg", "http://127.0.0.1:1") && !ok("/a;b", "http://127.0.0.1:1"));
    }

    #[test]
    fn settings_cannot_add_options() {
        let set = |p: Prefs| set_args(&p).map(|a| a[2..].join(" ")).ok();
        assert_eq!(set(Prefs { hostname: Some("nas-1".into()), ssh: Some(false), ..Default::default() }).unwrap(), "--hostname=nas-1 --ssh=false");
        assert_eq!(
            set(Prefs { share_routes: Some(vec!["192.168.1.0/24".parse().unwrap()]), ..Default::default() }).unwrap(),
            "--advertise-routes=192.168.1.0/24"
        );
        assert!(set(Prefs::default()).is_none());
        for h in ["-x", "a b", "a,b", "x-"] {
            assert!(set(Prefs { hostname: Some(h.into()), ..Default::default() }).is_none(), "{h}");
        }
        for r in ["192.168.1.5/24", "0.0.0.0/0"] {
            assert!(set(Prefs { share_routes: Some(vec![r.parse().unwrap()]), ..Default::default() }).is_none(), "{r}");
        }
        assert!(set(Prefs { exit_node: Some("--ssh".into()), ..Default::default() }).is_none());
    }

    #[test]
    fn finds_the_link_and_hides_secrets() {
        assert_eq!(link("Log in at: https://login.tailscale.com/a/x1"), Some("https://login.tailscale.com/a/x1"));
        assert_eq!(link("see https://evil.example/login.tailscale.com"), None);
        let refused = "Error: changing settings via 'tailscale up' requires mentioning all non-default flags. use the command below to mention the current value of all non-default settings: tailscale up --timeout=60s --hostname=foo --ssh";
        assert_eq!(keep_settings(refused).unwrap(), ["up", "--timeout=60s", "--hostname=foo", "--ssh"]);
        assert!(keep_settings("some other error").is_none());
        assert!(!label(&Op::Tunnel { token: "secret".into() }).contains("secret"));
        assert!(!label(&Op::Up { reauth: false, auth_key: Some("tskey-secret".into()) }).contains("secret"));
    }
}
