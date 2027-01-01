//! A real OpenSSH server on a free port, with its own keys, for the account that runs the tests.
#![allow(dead_code)]
use super::common::*;
use russh::{
    Channel, ChannelId, ChannelMsg,
    server::{Auth, Msg, Session},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::Path,
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::io::AsyncWriteExt;

pub struct Sshd {
    pub dir: tempfile::TempDir,
    pub port: u16,
    proc: Option<Proc>,
    options: String,
}

/// Makes a key pair and returns the private half.
pub fn keygen(path: &Path, kind: &str, passphrase: &str) -> String {
    let _ = std::fs::remove_file(path);
    let r = Command::new("ssh-keygen").args(["-q", "-t", kind, "-N", passphrase, "-C", "test", "-f"]).arg(path).status().unwrap();
    assert!(r.success());
    std::fs::read_to_string(path).unwrap()
}
fn sshd_path() -> &'static str {
    ["/usr/sbin/sshd", "/usr/local/sbin/sshd", "/usr/libexec/sshd"].into_iter().find(|p| Path::new(p).exists()).expect("these tests need an OpenSSH server")
}
pub fn me() -> String {
    String::from_utf8(Command::new("id").arg("-un").output().unwrap().stdout).unwrap().trim().into()
}

impl Sshd {
    pub fn new() -> Self {
        Self::with("")
    }
    /// `options` are extra lines for sshd_config.
    pub fn with(options: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        keygen(&dir.path().join("host"), "ed25519", "");
        keygen(&dir.path().join("user"), "ed25519", "");
        keygen(&dir.path().join("locked"), "rsa", "key passphrase");
        let mut allowed = std::fs::read_to_string(dir.path().join("user.pub")).unwrap();
        allowed += &std::fs::read_to_string(dir.path().join("locked.pub")).unwrap();
        std::fs::write(dir.path().join("allowed"), allowed).unwrap();
        // Root's sshd wants this folder. It never exists in a fresh container.
        let _ = std::fs::create_dir_all("/run/sshd");
        let mut s = Self { dir, port: free_port(), proc: None, options: options.into() };
        s.start();
        s
    }
    pub fn start(&mut self) {
        let d = self.dir.path();
        let conf = format!(
            "Port {}\nListenAddress 127.0.0.1\nHostKey {}\nAuthorizedKeysFile {}\nPidFile none\nStrictModes no\nPermitRootLogin yes\nUsePAM no\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nMaxStartups 100\nMaxSessions 20\nSubsystem sftp internal-sftp\n{}\n",
            self.port,
            d.join("host").display(),
            d.join("allowed").display(),
            self.options
        );
        // The first value of an option wins, so the extra ones go first.
        std::fs::write(d.join("config"), format!("{}\n{conf}", self.options)).unwrap();
        let log = std::fs::File::options().create(true).append(true).open(d.join("log")).unwrap();
        let c = Command::new(sshd_path()).args(["-D", "-e", "-f"]).arg(d.join("config")).stdin(Stdio::null()).stderr(log).spawn().unwrap();
        self.proc = Some(Proc(c));
        for _ in 0..200 {
            if std::net::TcpStream::connect(("127.0.0.1", self.port)).is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("sshd did not start: {}", self.log());
    }
    /// Ends the server and every session of it, as when the machine goes down.
    pub fn stop(&mut self) {
        let Some(p) = self.proc.take() else { return };
        for s in children(p.0.id()) {
            let _ = Command::new("kill").args(["-9", &s.to_string()]).status();
        }
        drop(p);
    }
    pub fn new_host_key(&self) {
        keygen(&self.dir.path().join("host"), "ed25519", "");
    }
    pub fn key(&self, name: &str) -> String {
        std::fs::read_to_string(self.dir.path().join(name)).unwrap()
    }
    pub fn host_key(&self) -> String {
        self.key("host.pub").split_whitespace().take(2).collect::<Vec<_>>().join(" ")
    }
    pub fn fingerprint(&self) -> String {
        let o = Command::new("ssh-keygen").arg("-lf").arg(self.dir.path().join("host.pub")).output().unwrap();
        String::from_utf8(o.stdout).unwrap().split_whitespace().nth(1).unwrap().into()
    }
    pub fn log(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("log")).unwrap_or_default()
    }
    /// How many people have signed in so far.
    pub fn logins(&self) -> usize {
        self.log().matches("Accepted ").count()
    }
    /// Settings for the dashboard's API, with everything needed to connect.
    pub fn target(&self, manager: &str, name: &str) -> Value {
        json!({"manager": manager, "name": name, "host": "127.0.0.1", "port": self.port, "username": me(), "auth": "key",
            "secret": {"key": self.key("user")}, "host_key": self.host_key(), "mcp_enabled": true})
    }
}
impl Drop for Sshd {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Every process below this one.
pub fn children(pid: u32) -> Vec<u32> {
    let o = Command::new("ps").args(["-eo", "pid=,ppid="]).output().unwrap();
    let all: Vec<(u32, u32)> = String::from_utf8_lossy(&o.stdout)
        .lines()
        .filter_map(|l| {
            let mut n = l.split_whitespace().filter_map(|x| x.parse().ok());
            Some((n.next()?, n.next()?))
        })
        .collect();
    let mut out = vec![pid];
    let mut i = 0;
    while i < out.len() {
        let of = out[i];
        out.extend(all.iter().filter(|(_, p)| *p == of).map(|(c, _)| *c));
        i += 1;
    }
    out.split_off(1)
}

/// A small SSH server that takes one password, either directly or as the answer to a question. Commands run here as this
/// account, with a `sudo` on their path that asks for the password in the file next to it.
pub struct PasswordServer {
    pub dir: tempfile::TempDir,
    pub port: u16,
    pub password: String,
    pub host_key: String,
    refused: Arc<AtomicUsize>,
}
const SUDO: &str = r#"#!/bin/sh
while [ $# -gt 0 ]; do case "$1" in -k|-S) shift;; -p) shift 2;; *) break;; esac; done
IFS= read -r given
[ "$given" = "$(cat "$SUDO_PASSWORD_FILE")" ] || { echo "Sorry, try again." >&2; IFS= read -r given; echo "sudo: 1 incorrect password attempt" >&2; exit 1; }
FAKE_ROOT=yes exec "$@"
"#;

impl PasswordServer {
    pub async fn start(password: &str, ask: bool) -> Self {
        use russh::server::Server as _;
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("password"), password).unwrap();
        std::fs::write(dir.path().join("sudo"), SUDO).unwrap();
        std::fs::set_permissions(dir.path().join("sudo"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let key = russh::keys::decode_secret_key(&keygen(&dir.path().join("host"), "ed25519", ""), None).unwrap();
        let host_key = key.public_key().to_openssh().unwrap();
        let mut config = russh::server::Config::default();
        config.keys = vec![key];
        config.auth_rejection_time = Duration::from_millis(10);
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let refused = Arc::new(AtomicUsize::new(0));
        let me = Self { port: l.local_addr().unwrap().port(), password: password.into(), host_key, refused: refused.clone(), dir };
        let mut s = Door { password: password.into(), ask, refused, dir: me.dir.path().into(), open: Default::default() };
        tokio::spawn(async move { s.run_on_socket(Arc::new(config), &l).await });
        me
    }
    /// How many wrong passwords arrived.
    pub fn refused(&self) -> usize {
        self.refused.load(Ordering::Relaxed)
    }
}

#[derive(Clone)]
struct Door {
    password: String,
    ask: bool,
    refused: Arc<AtomicUsize>,
    dir: std::path::PathBuf,
    open: Arc<Mutex<HashMap<ChannelId, Channel<Msg>>>>,
}
impl Door {
    fn judge(&self, ok: bool) -> Auth {
        if ok {
            return Auth::Accept;
        }
        self.refused.fetch_add(1, Ordering::Relaxed);
        Auth::reject()
    }
}
impl russh::server::Server for Door {
    type Handler = Self;
    fn new_client(&mut self, _: Option<std::net::SocketAddr>) -> Self {
        Self { open: Default::default(), ..self.clone() }
    }
}
impl russh::server::Handler for Door {
    type Error = russh::Error;
    async fn auth_password(&mut self, _: &str, password: &str) -> Result<Auth, russh::Error> {
        if self.ask {
            let only = russh::MethodSet::from(&[russh::MethodKind::KeyboardInteractive][..]);
            return Ok(Auth::Reject { proceed_with_methods: Some(only), partial_success: false });
        }
        Ok(self.judge(password == self.password))
    }
    async fn auth_keyboard_interactive<'a>(&'a mut self, _: &str, _: &str, r: Option<russh::server::Response<'a>>) -> Result<Auth, russh::Error> {
        let Some(mut r) = r else {
            return Ok(Auth::Partial { name: "".into(), instructions: "".into(), prompts: vec![("Password: ".into(), false)].into() });
        };
        let ok = r.next().is_some_and(|a| a == self.password.as_bytes());
        Ok(self.judge(ok))
    }
    async fn channel_open_session(&mut self, c: Channel<Msg>, reply: russh::server::ChannelOpenHandle, _: &mut Session) -> Result<(), russh::Error> {
        self.open.lock().unwrap().insert(c.id(), c);
        reply.accept().await;
        Ok(())
    }
    async fn exec_request(&mut self, id: ChannelId, command: &[u8], s: &mut Session) -> Result<(), russh::Error> {
        let Some(c) = self.open.lock().unwrap().remove(&id) else { return Ok(()) };
        s.channel_success(id)?;
        let mut child = tokio::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(String::from_utf8_lossy(command).as_ref())
            .env("PATH", format!("{}:/usr/bin:/bin", self.dir.display()))
            .env("SUDO_PASSWORD_FILE", self.dir.join("password"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        tokio::spawn(async move {
            let (mut read, write) = c.split();
            let (mut input, mut o, mut e) = (child.stdin.take(), child.stdout.take().unwrap(), child.stderr.take().unwrap());
            let (mut wo, mut we) = (write.make_writer(), write.make_writer_ext(Some(1)));
            let feed = async {
                while let Some(m) = read.wait().await {
                    match m {
                        ChannelMsg::Data { data } => {
                            if let Some(i) = &mut input {
                                let _ = i.write_all(&data).await;
                            }
                        }
                        ChannelMsg::Eof => input = None,
                        ChannelMsg::Close => break,
                        _ => {}
                    }
                }
                // The other side is gone.
                input = None;
                tokio::time::sleep(Duration::from_secs(60)).await;
            };
            let work = async {
                let _ = tokio::join!(tokio::io::copy(&mut o, &mut wo), tokio::io::copy(&mut e, &mut we));
                child.wait().await
            };
            let r = tokio::select! { r = work => r, () = feed => return };
            let _ = write.exit_status(r.ok().and_then(|s| s.code()).unwrap_or(1) as u32).await;
            let _ = write.eof().await;
            let _ = write.close().await;
        });
        Ok(())
    }
}
