//! Live logs, file logs and credential redaction.
use regex::Regex;
use serde::Serialize;
use std::{
    collections::VecDeque,
    fmt::Write as _,
    io::Write as _,
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex, RwLock,
        atomic::{AtomicU64, Ordering},
    },
};
use tokio::sync::broadcast;
use tracing::{Event, Subscriber, field::Visit};
use tracing_subscriber::{EnvFilter, Layer, layer::Context, layer::SubscriberExt, reload, util::SubscriberInitExt};

const KEEP: usize = 1000;

#[derive(Debug, Clone, Serialize)]
pub struct LogLine {
    pub id: u64,
    pub ts: i64,
    pub level: &'static str,
    pub target: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    pub message: String,
}

pub struct LogHub {
    next: AtomicU64,
    ring: Mutex<VecDeque<Arc<LogLine>>>,
    tx: broadcast::Sender<Arc<LogLine>>,
    file: Mutex<Option<FileLog>>,
}

struct FileLog {
    dir: PathBuf,
    day: String,
    file: std::fs::File,
}

static SECRETS: LazyLock<RwLock<Vec<String>>> = LazyLock::new(Default::default);
static PATTERNS: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
    [
        (r"(?i)\b(bearer|basic)\s+[A-Za-z0-9._~+/=-]{6,}", "$1 [redacted]"),
        (
            r#"(?i)\b([a-z0-9_-]*(?:api[_-]?key|token|secret|password|passwd|authorization|credential)[a-z0-9_-]*)(["']?\s*[:=]\s*["']?)[^\s"',;&}\[]{4,}"#,
            "$1$2[redacted]",
        ),
        (r"\b(?:hkm_|hko_|hkr_|sk-|ghp_|gho_|github_pat_|xox[abp]-|AKIA)[A-Za-z0-9_-]{8,}", "[redacted]"),
        (r"(://[^/\s:@]+:)[^/\s@]+@", "$1[redacted]@"),
    ]
    .into_iter()
    .map(|(r, s)| (Regex::new(r).expect("valid pattern"), s))
    .collect()
});

/// Registers values that must never appear in a log line.
pub fn set_known_secrets(mut values: Vec<String>) {
    values.retain(|v| v.len() >= 6);
    values.sort_by_key(|v| std::cmp::Reverse(v.len()));
    values.dedup();
    *SECRETS.write().unwrap() = values;
}

/// Registers more of them, such as the session of a device, until the list is made again.
pub fn add_secrets(values: impl IntoIterator<Item = String>) {
    let mut all = SECRETS.write().unwrap();
    for v in values {
        if v.len() >= 6 && !all.contains(&v) {
            all.push(v);
        }
    }
    all.sort_by_key(|v| std::cmp::Reverse(v.len()));
    // Sessions come and go. What is old enough to fall out has ended long ago.
    all.truncate(20_000);
}

pub fn redact(input: &str) -> String {
    let mut out = input.to_string();
    for s in SECRETS.read().unwrap().iter() {
        if out.contains(s.as_str()) {
            out = out.replace(s.as_str(), "[redacted]");
        }
    }
    for (re, to) in PATTERNS.iter() {
        if let std::borrow::Cow::Owned(o) = re.replace_all(&out, *to) {
            out = o;
        }
    }
    out
}

impl LogHub {
    pub fn new() -> Arc<Self> {
        Arc::new(Self { next: AtomicU64::new(1), ring: Mutex::new(VecDeque::with_capacity(KEEP)), tx: broadcast::channel(512).0, file: Mutex::new(None) })
    }

    pub fn enable_file(&self, dir: &Path) {
        if std::fs::create_dir_all(dir).is_ok() {
            let day = today();
            if let Ok(file) = open_day(dir, &day) {
                *self.file.lock().unwrap() = Some(FileLog { dir: dir.into(), day, file });
            }
        }
    }

    pub fn subscribe(&self) -> (Vec<Arc<LogLine>>, broadcast::Receiver<Arc<LogLine>>) {
        let ring = self.ring.lock().unwrap();
        let rx = self.tx.subscribe();
        (ring.iter().cloned().collect(), rx)
    }

    pub fn push(&self, level: &'static str, target: &str, server: Option<String>, message: &str) {
        let line = Arc::new(LogLine {
            id: self.next.fetch_add(1, Ordering::Relaxed),
            ts: crate::settings::now_ms(),
            level,
            target: target.to_string(),
            server,
            message: redact(message),
        });
        {
            let mut ring = self.ring.lock().unwrap();
            if ring.len() == KEEP {
                ring.pop_front();
            }
            ring.push_back(line.clone());
            let _ = self.tx.send(line.clone());
        }
        let time = chrono::DateTime::from_timestamp_millis(line.ts).unwrap_or_default();
        let text = format!(
            "{} {:5} {}{} {}\n",
            time.format("%Y-%m-%dT%H:%M:%S%.3fZ"),
            line.level,
            line.target,
            line.server.as_deref().map(|s| format!("[{s}]")).unwrap_or_default(),
            line.message
        );
        let _ = std::io::stderr().write_all(text.as_bytes());
        if let Some(f) = self.file.lock().unwrap().as_mut() {
            let day = today();
            if day != f.day
                && let Ok(file) = open_day(&f.dir, &day)
            {
                f.file = file;
                f.day = day;
            }
            let _ = f.file.write_all(text.as_bytes());
        }
    }

    /// Deletes log files older than `days`.
    pub fn prune(&self, days: u32) {
        let Some(dir) = self.file.lock().unwrap().as_ref().map(|f| f.dir.clone()) else { return };
        let cutoff = (chrono::Utc::now() - chrono::Duration::days(days.into())).format("%Y-%m-%d").to_string();
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if let Some(day) = name.strip_prefix("hub-").and_then(|n| n.strip_suffix(".log"))
                && day < cutoff.as_str()
            {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

fn today() -> String {
    chrono::Utc::now().format("%Y-%m-%d").to_string()
}
fn open_day(dir: &Path, day: &str) -> std::io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(dir.join(format!("hub-{day}.log")))
}

struct HubLayer(Arc<LogHub>);

#[derive(Default)]
struct Fields {
    message: String,
    rest: String,
    server: Option<String>,
}
impl Visit for Fields {
    fn record_debug(&mut self, f: &tracing::field::Field, v: &dyn std::fmt::Debug) {
        match f.name() {
            "message" => {
                let _ = write!(self.message, "{v:?}");
            }
            "server" => self.server = Some(format!("{v:?}").trim_matches('"').to_string()),
            // Where a dependency's message comes from in its source.
            n if n.starts_with("log.") => {}
            n => {
                let _ = write!(self.rest, " {n}={v:?}");
            }
        }
    }
}

impl<S: Subscriber> Layer<S> for HubLayer {
    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        let mut f = Fields::default();
        event.record(&mut f);
        self.0.push(event.metadata().level().as_str(), event.metadata().target(), f.server, &(f.message + &f.rest));
    }
}

type Reload = reload::Handle<EnvFilter, tracing_subscriber::Registry>;
static RELOAD: std::sync::OnceLock<Reload> = std::sync::OnceLock::new();

fn filter(level: &str) -> EnvFilter {
    // Dependencies stay at warn: some log request details at info or below.
    EnvFilter::new(format!("warn,hkmcp_hub={level},hub={level},mcp={level},rmcp=error"))
}

pub fn init(hub: Arc<LogHub>, level: &str) {
    let (f, handle) = reload::Layer::new(filter(level));
    if tracing_subscriber::registry().with(f).with(HubLayer(hub)).try_init().is_ok() {
        let _ = RELOAD.set(handle);
    }
}

pub fn set_level(level: &str) {
    if let Some(h) = RELOAD.get() {
        let _ = h.reload(filter(level));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts() {
        set_known_secrets(vec!["my-very-own-value".into()]);
        for (i, bad) in [
            ("Authorization: Bearer abcdef123456", "abcdef123456"),
            (r#"{"api_key":"zzzz9999"}"#, "zzzz9999"),
            ("GITHUB_TOKEN=ghx_123456789", "ghx_123456789"),
            ("using hkm_AAAABBBBCCCC here", "hkm_AAAA"),
            ("https://user:pa55word@host/x", "pa55word"),
            ("env my-very-own-value end", "my-very-own-value"),
        ] {
            let r = redact(i);
            assert!(!r.contains(bad), "{r}");
        }
        assert_eq!(redact("connected in 12 ms"), "connected in 12 ms");
    }
}
