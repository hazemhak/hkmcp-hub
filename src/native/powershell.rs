//! PowerShell sessions that stay open between commands.
//!
//! Starting PowerShell takes a few hundred milliseconds, so each computer keeps a few worker processes. Every client
//! command gets a fresh runspace, and a worker only ever serves one user, client and purpose.
use super::{
    Fail, Native, Shell,
    conn::{Collect, Host, Link, Output},
};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, Lines};
use tokio_util::sync::CancellationToken;

/// No `$` and no inner quotes, so cmd.exe and PowerShell as login shells both pass it on unchanged. No execution policy is
/// changed: the code comes over the input, as if someone typed it.
const BOOT: &str = "& ([ScriptBlock]::Create([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String([Console]::In.ReadLine()))))";
const FLAGS: [&str; 7] = ["-NoLogo", "-NoProfile", "-NonInteractive", "-InputFormat", "None", "-OutputFormat", "Text"];
const WORKER: &str = include_str!("worker.ps1");
/// A worker is replaced after this many commands, so that nothing can pile up in it.
const RECYCLE: u32 = 300;

struct Worker {
    key: String,
    tx: Box<dyn AsyncWrite + Send + Unpin>,
    rx: Lines<BufReader<Box<dyn AsyncRead + Send + Unpin>>>,
    marker: String,
    hello: Value,
    known: HashSet<&'static str>,
    used: Instant,
    count: u32,
    link: Option<Arc<Link>>,
    _child: Option<tokio::process::Child>,
}

#[derive(Default)]
pub struct Pools {
    idle: Mutex<Vec<Worker>>,
    pub started: AtomicU32,
    open: Arc<AtomicU32>,
}
struct Open(Arc<AtomicU32>);
impl Drop for Open {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Pools {
    pub async fn close(&self) {
        self.idle.lock().unwrap().clear();
    }
    pub async fn close_idle(&self, after: Duration) {
        if !after.is_zero() {
            self.idle.lock().unwrap().retain(|w| w.used.elapsed() < after);
        }
    }
    /// Closes the sessions that belong to one purpose.
    pub fn forget(&self, who: &str) {
        let key = format!("user:{who}");
        self.idle.lock().unwrap().retain(|w| w.key != key);
    }
    /// Idle and busy sessions.
    pub fn count(&self) -> (usize, u32) {
        (self.idle.lock().unwrap().len(), self.open.load(Ordering::Relaxed))
    }
}

impl Worker {
    async fn send(&mut self, line: &str) -> std::io::Result<()> {
        self.tx.write_all(line.as_bytes()).await?;
        self.tx.write_all(b"\n").await?;
        self.tx.flush().await
    }
    /// The next frame. Lines from elsewhere are ignored.
    async fn next(&mut self) -> Option<(char, Value)> {
        while let Ok(Some(l)) = self.rx.next_line().await {
            let Some(rest) = l.find(&self.marker).map(|i| &l[i + self.marker.len()..]) else { continue };
            let mut p = rest.trim().splitn(2, ' ');
            let (Some(kind), Some(data)) = (p.next().and_then(|k| k.chars().next()), p.next()) else { continue };
            if let Some(v) = B64.decode(data.trim()).ok().and_then(|b| serde_json::from_slice(&b).ok()) {
                return Some((kind, v));
            }
        }
        None
    }
    fn alive(&self) -> bool {
        self.link.as_ref().is_none_or(|l| l.alive())
    }
}

pub struct Command<'a> {
    pub code: &'a str,
    pub args: Value,
    pub dir: &'a str,
    pub json: bool,
    pub timeout: Duration,
    pub limit: usize,
}

fn failure(f: &Value) -> Fail {
    let (msg, hr) = (f["message"].as_str().unwrap_or("PowerShell failed").trim(), f["hresult"].as_i64().unwrap_or(0) as i32 as u32);
    let id = f["id"].as_str().unwrap_or("");
    if let Some(code) = id.strip_prefix("hub:") {
        // Raised by the hub's own scripts with a code of their own.
        let code = ["not_found", "refused_critical", "unsupported", "exists", "changed", "too_large", "permission_denied", "failed", "outside"]
            .into_iter()
            .find(|c| code.split(',').next() == Some(c));
        return Fail::new(code.unwrap_or("failed"), msg);
    }
    let denied = matches!(hr, 0x8007_0005 | 0x8007_0522)
        || matches!(f["category"].as_str(), Some("PermissionDenied" | "SecurityError"))
        || msg.to_lowercase().contains("access is denied")
        || msg.to_lowercase().contains("access denied");
    if denied {
        return Fail::new("permission_denied", format!("Windows refused this: {msg} The account the hub signs in with needs more rights for it."));
    }
    let code = match hr {
        0x8007_0002 | 0x8007_0003 => "not_found",
        0x8007_0050 | 0x8007_00b7 => "exists",
        0x8007_0091 => "not_empty",
        _ => "failed",
    };
    Fail::new(code, msg)
}

impl Native {
    fn shell(&self, h: &Host) -> &'static str {
        let f = h.facts.load();
        match h.target.load().config.shell {
            Shell::Powershell => "powershell",
            Shell::Pwsh => "pwsh",
            Shell::Auto => {
                if f.as_ref().as_ref().is_some_and(|f| f["pwsh"] == true) {
                    "pwsh"
                } else {
                    "powershell"
                }
            }
        }
    }

    async fn start_worker(self: &Arc<Self>, h: &Arc<Host>, key: &str, exe: &str) -> Result<Worker, Fail> {
        let t = h.target.load_full();
        let (rx, tx, link, child): (Box<dyn AsyncRead + Send + Unpin>, Box<dyn AsyncWrite + Send + Unpin>, _, _) = if t.local {
            let mut c = tokio::process::Command::new(exe);
            c.args(FLAGS).arg("-Command").arg(BOOT);
            for (k, _) in std::env::vars_os() {
                if k.to_string_lossy().to_uppercase().starts_with("HKMCP_") {
                    c.env_remove(k);
                }
            }
            #[cfg(windows)]
            c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
            let mut c = c
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .kill_on_drop(true)
                .spawn()
                .map_err(|_| missing(exe))?;
            (Box::new(c.stdout.take().expect("piped")), Box::new(c.stdin.take().expect("piped")), None, Some(c))
        } else {
            let link = self.link(h).await?;
            let c = self.channel(h).await?;
            c.exec(true, format!("{exe} {} -Command \"{BOOT}\"", FLAGS.join(" "))).await.map_err(|_| Fail::new("closed", "the connection was lost"))?;
            let (r, w) = tokio::io::split(c.into_stream());
            (Box::new(r), Box::new(w), Some(link), None)
        };
        let marker = format!("#{}", crate::crypto::random_token());
        let mut w = Worker {
            key: key.into(),
            tx,
            rx: BufReader::with_capacity(64 << 10, rx).lines(),
            marker: marker.clone(),
            hello: Value::Null,
            known: HashSet::new(),
            used: Instant::now(),
            count: 0,
            link,
            _child: child,
        };
        let boot = B64.encode(format!("$marker = '{marker}'\n{WORKER}"));
        let hello = async {
            w.send(&boot).await.ok()?;
            w.next().await
        };
        match tokio::time::timeout(Duration::from_secs(30), hello).await {
            Ok(Some(('h', v))) => w.hello = v,
            Ok(_) => return Err(missing(exe)),
            Err(_) => return Err(Fail::new("timeout", "PowerShell did not start within 30 seconds.")),
        }
        h.shells.started.fetch_add(1, Ordering::Relaxed);
        Ok(w)
    }

    /// A worker for this purpose: a kept one that still answers, or a new one.
    async fn worker(self: &Arc<Self>, h: &Arc<Host>, key: &str) -> Result<Worker, Fail> {
        loop {
            let w = {
                let mut idle = h.shells.idle.lock().unwrap();
                idle.retain(Worker::alive);
                idle.iter().rposition(|w| w.key == key).map(|i| idle.remove(i))
            };
            let Some(mut w) = w else { break };
            if w.used.elapsed() > Duration::from_secs(30) {
                let ping = async {
                    w.send("").await.ok()?;
                    w.next().await
                };
                if !matches!(tokio::time::timeout(Duration::from_secs(5), ping).await, Ok(Some(('p', _)))) {
                    continue;
                }
            }
            return Ok(w);
        }
        {
            // Make room: a server allows about ten sessions on one connection.
            let mut idle = h.shells.idle.lock().unwrap();
            while !idle.is_empty() && idle.len() as u32 + h.shells.open.load(Ordering::Relaxed) >= h.limit.max(2) {
                idle.remove(0);
            }
        }
        let exe = self.shell(h);
        match self.start_worker(h, key, exe).await {
            Err(f) if f.code == "no_powershell" && h.target.load().config.shell == Shell::Auto => {
                self.start_worker(h, key, if exe == "pwsh" { "powershell" } else { "pwsh" }).await
            }
            r => r,
        }
    }

    fn put_back(&self, h: &Host, mut w: Worker) {
        w.used = Instant::now();
        w.count += 1;
        if w.count < RECYCLE && !h.closed.is_cancelled() {
            h.shells.idle.lock().unwrap().push(w);
        }
    }

    /// Runs one of the hub's own scripts and returns the object it ends with.
    pub async fn ps(self: &Arc<Self>, h: &Arc<Host>, script: &'static str, args: Value, timeout: Duration, ct: &CancellationToken) -> Result<Value, Fail> {
        let mut w = self.worker(h, "").await?;
        h.shells.open.fetch_add(1, Ordering::Relaxed);
        let _open = Open(h.shells.open.clone());
        // The text goes over once per worker; later calls only name it.
        let key = script.as_ptr() as usize;
        let mut q = json!({"key": format!("{key:x}:{}", script.len()), "args": args, "ms": timeout.as_millis() as u64});
        if w.known.insert(script) {
            q["code"] = json!(script);
        }
        let (v, w) = self.exchange(w, &q, timeout, ct, |_, _| {}).await?;
        if let Some(w) = w {
            self.put_back(h, w);
        }
        match v.get("failed").filter(|f| !f.is_null()) {
            Some(f) => Err(failure(f)),
            None => Ok(v["value"].clone()),
        }
    }

    /// Runs a client's code in a fresh runspace of a worker that only this `who` uses.
    pub async fn ps_user(
        self: &Arc<Self>,
        h: &Arc<Host>,
        who: &str,
        c: Command<'_>,
        ct: &CancellationToken,
        mut out: impl FnMut(bool, &[u8]) + Send,
    ) -> Result<Output, Fail> {
        let w = self.worker(h, &format!("user:{who}")).await?;
        h.shells.open.fetch_add(1, Ordering::Relaxed);
        let _open = Open(h.shells.open.clone());
        let q = json!({"code": c.code, "args": c.args, "dir": c.dir, "json": c.json, "limit": c.limit, "ms": c.timeout.as_millis() as u64});
        let mut o = Output::default();
        let (v, w) = self.exchange(w, &q, c.timeout, ct, &mut out).await?;
        if let Some(w) = w {
            self.put_back(h, w);
        }
        o.truncated = v["cut"] == true;
        match v["stopped"].as_str() {
            Some("timeout") => o.timed_out = true,
            Some(_) => return Err(Fail::new("cancelled", "The request was cancelled and the command was stopped.")),
            None => o.exit = v["exit"].as_i64().map(|e| e as i32),
        }
        if let Some(m) = v["failed"]["message"].as_str() {
            out(true, format!("{m}\n").as_bytes());
        }
        Ok(o)
    }

    /// Sends a request and reads until its result. The worker comes back only when it can be used again.
    async fn exchange(
        &self,
        mut w: Worker,
        q: &Value,
        timeout: Duration,
        ct: &CancellationToken,
        mut out: impl FnMut(bool, &[u8]),
    ) -> Result<(Value, Option<Worker>), Fail> {
        let lost = || Fail::new("closed", "The PowerShell session ended before it answered. The command may have run.");
        w.send(&B64.encode(q.to_string())).await.map_err(|_| lost())?;
        let hard = tokio::time::sleep(timeout + Duration::from_secs(8));
        tokio::pin!(hard);
        let mut stopping = false;
        loop {
            tokio::select! {
                m = w.next() => match m {
                    Some(('o', v)) => {
                        for (err, k) in [(false, "o"), (true, "e")] {
                            if let Some(t) = v[k].as_str().filter(|t| !t.is_empty()) {
                                out(err, t.as_bytes());
                            }
                        }
                    }
                    Some(('r', v)) => {
                        let again = v.get("stopped").is_none_or(Value::is_null);
                        return Ok((v, again.then_some(w)));
                    }
                    Some(_) => {}
                    None => return Err(lost()),
                },
                () = ct.cancelled(), if !stopping => {
                    stopping = true;
                    let _ = w.send("stop").await;
                    hard.as_mut().reset(tokio::time::Instant::now() + Duration::from_secs(5));
                }
                // The worker stops commands itself. If it cannot, dropping it closes its session.
                () = &mut hard => {
                    return if stopping {
                        Err(Fail::new("cancelled", "The request was cancelled. The session was closed."))
                    } else {
                        Ok((json!({"stopped": "timeout"}), None))
                    };
                }
            }
        }
    }

    /// What the first session said about itself.
    pub async fn ps_hello(self: &Arc<Self>, h: &Arc<Host>) -> Result<Value, Fail> {
        let w = self.worker(h, "").await?;
        let v = w.hello.clone();
        self.put_back(h, w);
        Ok(v)
    }
    /// Closes the kept sessions, so that the next one uses the shell that was detected.
    pub async fn ps_restart(&self, h: &Host) {
        h.shells.close().await;
    }
}

/// Collects a client command's output into one result.
pub async fn collected(n: &Arc<Native>, h: &Arc<Host>, who: &str, c: Command<'_>, ct: &CancellationToken) -> Result<Output, Fail> {
    let mut all = Collect::new(c.limit);
    let r = n.ps_user(h, who, c, ct, |e, d| all.push(e, d)).await?;
    Ok(Output { exit: r.exit, timed_out: r.timed_out, truncated: r.truncated || all.o.truncated, ..all.o })
}

fn missing(exe: &str) -> Fail {
    Fail::new("no_powershell", format!("{exe} could not be started. The computer needs PowerShell 5.1 or 7, and the account must be allowed to run it."))
}
