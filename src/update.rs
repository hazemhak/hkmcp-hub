//! Signed updates of the hub itself, with a backup first and an automatic way back.
use crate::{
    app::Hub,
    backup, bail,
    crypto::MasterKey,
    db,
    error::anyhow_lite::{Context, Result},
    net::ssrf,
    settings::now_ms,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};

/// The minisign public key releases are signed with, fixed when the program is built.
pub const PUBLIC_KEY: Option<&str> = option_env!("HKMCP_UPDATE_PUBKEY");
/// The repository whose releases are used when no other address is set.
pub const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
const MARKER: &str = "update-pending.json";
/// Folder in the data folder with a program for the update service.
const STAGED: &str = "update";
const MAX_BINARY: usize = 256 << 20;

#[derive(Debug, Clone, Default, Serialize, JsonSchema)]
pub struct Status {
    pub latest: Option<Release>,
    pub available: bool,
    pub checked_at: Option<i64>,
    pub error: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Release {
    pub version: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub assets: BTreeMap<String, Asset>,
    /// The release on GitHub, for a person to open.
    #[serde(default)]
    pub page: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Asset {
    pub url: String,
    /// The text of the .minisig file.
    pub signature: String,
}

pub fn platform() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

/// How this copy gets updated: `self`, `service` (the update service of systemd does it),
/// `command` (needs administrator rights) or `docker`.
pub fn method() -> &'static str {
    if std::env::var_os("HKMCP_DOCKER").is_some() {
        return "docker";
    }
    let writable = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.to_path_buf())).is_some_and(|d| {
        let probe = d.join(format!(".hkmcp-write-test-{}", std::process::id()));
        let ok = std::fs::write(&probe, b"").is_ok();
        let _ = std::fs::remove_file(probe);
        ok
    });
    if writable {
        return "self";
    }
    #[cfg(target_os = "linux")]
    if helper::ready() {
        return "service";
    }
    "command"
}

fn newer(a: &str, b: &str) -> bool {
    match (semver::Version::parse(a), semver::Version::parse(b)) {
        (Ok(a), Ok(b)) => a > b,
        _ => false,
    }
}

/// Where updates come from.
#[derive(Debug, PartialEq)]
enum Feed {
    /// The latest published release of a repository, `owner/name`.
    GitHub(String),
    /// The address of a `latest.json`.
    File(String),
}
/// Empty means the releases of the hub's own repository.
fn feed(setting: &str) -> Feed {
    let setting = if setting.is_empty() { REPOSITORY } else { setting };
    if let Ok(u) = url::Url::parse(setting)
        && u.scheme() == "https"
        && matches!(u.host_str(), Some("github.com" | "www.github.com"))
    {
        let parts: Vec<&str> = u.path().split('/').filter(|p| !p.is_empty()).collect();
        if let [owner, name] | [owner, name, "releases"] = parts[..] {
            return Feed::GitHub(format!("{owner}/{}", name.trim_end_matches(".git")));
        }
    }
    Feed::File(setting.into())
}

fn github_api() -> String {
    // Lets the tests stand in for GitHub. Release builds only ever talk to the real one.
    #[cfg(debug_assertions)]
    if let Ok(v) = std::env::var("HKMCP_TEST_GITHUB_API") {
        return v;
    }
    "https://api.github.com".into()
}

const TOKEN_KEY: &str = "update_token";
/// Stores the GitHub token that reads a private repository's releases. `None` removes it.
pub async fn set_token(hub: &Hub, token: Option<&str>) -> Result<()> {
    match token {
        Some(t) => {
            let v = hex::encode(hub.key.seal(TOKEN_KEY, t.as_bytes())?);
            sqlx::query("INSERT INTO settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
                .bind(TOKEN_KEY)
                .bind(v)
                .execute(&hub.db)
                .await?;
        }
        None => {
            sqlx::query("DELETE FROM settings WHERE key=?").bind(TOKEN_KEY).execute(&hub.db).await?;
        }
    }
    Ok(())
}
pub async fn stored_token(pool: &sqlx::SqlitePool, key: &MasterKey) -> Result<Option<String>> {
    let v: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key=?").bind(TOKEN_KEY).fetch_optional(pool).await?;
    v.map(|v| Ok(String::from_utf8(key.open(TOKEN_KEY, &hex::decode(v)?)?)?)).transpose()
}

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    html_url: String,
    body: Option<String>,
    published_at: Option<String>,
    assets: Vec<GitHubAsset>,
}
#[derive(Deserialize)]
struct GitHubAsset {
    name: String,
    url: String,
}

/// The place updates come from, with what is needed to read it.
pub struct Source {
    feed: Feed,
    api: String,
    token: Option<String>,
}
impl Source {
    pub async fn load(setting: &str, pool: &sqlx::SqlitePool, key: &MasterKey) -> Result<Self> {
        Ok(Self { feed: feed(setting), api: github_api(), token: stored_token(pool, key).await? })
    }

    async fn get(&self, url: &str, accept: &str) -> Result<reqwest::Response> {
        let u = url::Url::parse(url)?;
        let local = matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
        if u.scheme() != "https" && !local {
            bail!("updates must come over https");
        }
        let policy = ssrf::Policy { allow_lan: local, lan: vec!["127.0.0.0/8".parse()?, "::1/128".parse()?] };
        let mut r = ssrf::client(policy, ssrf::Redirects::Any, Duration::from_secs(15))?.get(u).timeout(Duration::from_secs(600)).header("accept", accept);
        // The token goes to GitHub's API and nowhere else. A redirect to another host drops it.
        if let Some(t) = &self.token
            && url.starts_with(&format!("{}/", self.api))
        {
            r = r.bearer_auth(t);
        }
        Ok(r.send().await?)
    }

    async fn download(&self, url: &str, max: usize) -> Result<Vec<u8>> {
        let mut r = self.get(url, "application/octet-stream").await?.error_for_status()?;
        let mut b = vec![];
        while let Some(c) = r.chunk().await? {
            b.extend_from_slice(&c);
            if b.len() > max {
                bail!("the download is larger than expected");
            }
        }
        Ok(b)
    }

    pub async fn fetch(&self) -> Result<Release> {
        let repo = match &self.feed {
            Feed::File(url) => return serde_json::from_slice(&self.download(url, 1 << 20).await?).context("the update feed is not valid"),
            Feed::GitHub(repo) => repo,
        };
        let r = self.get(&format!("{}/repos/{repo}/releases/latest", self.api), "application/vnd.github+json").await?;
        match r.status().as_u16() {
            200 => {}
            401 => bail!("GitHub does not accept the access token. It may have expired. Enter a new one (Settings, Updates)"),
            403 | 429 => bail!("GitHub refused the request. The access token may not read this repository, or there were too many requests"),
            404 if self.token.is_none() => {
                bail!("GitHub shows no published release for {repo}. If the repository is private, enter an access token (Settings, Updates)")
            }
            404 => bail!("GitHub shows no published release for {repo}. Check that the access token may read this repository"),
            s => bail!("GitHub answered with error {s}"),
        }
        let g: GitHubRelease = r.json().await.context("GitHub's answer is not valid")?;
        let mut rel = match g.assets.iter().find(|a| a.name == "latest.json") {
            Some(a) => serde_json::from_slice(&self.download(&a.url, 1 << 20).await?).context("latest.json of the release is not valid")?,
            // Not signed: it can be announced, but only a person can install it.
            None => {
                Release { version: g.tag_name.trim_start_matches('v').into(), notes: String::new(), published_at: None, assets: BTreeMap::new(), page: None }
            }
        };
        // The public download addresses do not work for a private repository, those of the API do.
        rel.assets.retain(|_, a| {
            let name = a.url.rsplit('/').next().unwrap_or_default();
            g.assets.iter().find(|x| x.name == name).map(|x| a.url = x.url.clone()).is_some()
        });
        if rel.notes.trim().is_empty() {
            rel.notes = g.body.unwrap_or_default();
        }
        rel.published_at = rel.published_at.or(g.published_at);
        rel.page = Some(g.html_url).filter(|u| u.starts_with("https://github.com/"));
        Ok(rel)
    }

    /// Downloads the program for this machine and checks its signature.
    async fn program(&self, rel: &Release) -> Result<Vec<u8>> {
        let key = key()?;
        if !newer(&rel.version, env!("CARGO_PKG_VERSION")) {
            bail!("version {} is not newer than this one", rel.version);
        }
        let asset = rel.assets.get(&platform()).context(format!("this release has no signed file for {}", platform()))?;
        let bin = self.download(&asset.url, MAX_BINARY).await?;
        verify(key, &bin, &asset.signature, &rel.version)?;
        Ok(bin)
    }
}
fn key() -> Result<&'static str> {
    PUBLIC_KEY.context("this build has no update key, so it cannot verify updates. Install the new version by hand")
}

/// Refreshes the status shown in the dashboard. Errors are recorded there too.
pub async fn check(hub: &Hub) -> Result<Status> {
    let r = async { Source::load(&hub.settings.load().updates.feed_url, &hub.db, &hub.key).await?.fetch().await }.await;
    let st = match r {
        Ok(rel) => Status { available: newer(&rel.version, env!("CARGO_PKG_VERSION")), latest: Some(rel), checked_at: Some(now_ms()), error: None },
        Err(e) => Status { checked_at: Some(now_ms()), error: Some(e.to_string()), ..Default::default() },
    };
    *hub.update.lock().unwrap() = st.clone();
    Ok(st)
}

/// Checks a binary's signature. The signed comment names the version and platform, so an old or
/// foreign release cannot be passed off as this one.
pub fn verify(key: &str, binary: &[u8], signature: &str, version: &str) -> Result<()> {
    let key = minisign_verify::PublicKey::from_base64(key).context("the built-in update key is not valid")?;
    let sig = minisign_verify::Signature::decode(signature).context("the signature is not valid")?;
    key.verify(binary, &sig, false).context("the signature does not match; the file was not installed")?;
    let want = format!("hkmcp-hub {version} {}", platform());
    if sig.trusted_comment() != want {
        bail!("this file is signed for \"{}\", not \"{want}\"", sig.trusted_comment());
    }
    Ok(())
}

#[derive(Debug, Serialize, Deserialize)]
struct Marker {
    from: String,
    to: String,
    exe: PathBuf,
    old: PathBuf,
    starts: u32,
    at: i64,
}

fn run_version(exe: &Path) -> Result<String> {
    let out = std::process::Command::new(exe).arg("--version").output().context("the new version does not run on this machine")?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() {
        bail!("the new version does not run on this machine");
    }
    Ok(text)
}

/// Writes the new program next to the running one and tries it. Returns (program, new, old).
fn put_beside(bin: &[u8], version: &str) -> Result<(PathBuf, PathBuf, PathBuf)> {
    let exe = std::env::current_exe()?.canonicalize()?;
    let dir = exe.parent().context("program folder")?;
    let suffix = std::env::consts::EXE_SUFFIX;
    let (new, old) = (dir.join(format!("hkmcp-hub.new{suffix}")), dir.join(format!("hkmcp-hub.old{suffix}")));
    std::fs::write(&new, bin).context(format!("cannot write to {}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755))?;
    }
    let tried = run_version(&new).and_then(|v| {
        if v != format!("hkmcp-hub {version}") {
            bail!("the new file reports itself as \"{v}\"");
        }
        Ok(())
    });
    if let Err(e) = tried {
        let _ = std::fs::remove_file(&new);
        return Err(e);
    }
    Ok((exe, new, old))
}

/// Downloads, verifies and swaps the program. The caller restarts the hub afterwards.
pub async fn install(data_dir: &Path, pool: &sqlx::SqlitePool, master: &MasterKey, source: &Source, rel: &Release) -> Result<()> {
    let bin = source.program(rel).await?;
    let (exe, new, old) = put_beside(&bin, &rel.version)?;
    if let Err(e) = backup::before_upgrade(data_dir, pool, master).await {
        let _ = std::fs::remove_file(&new);
        return Err(e);
    }
    let _ = std::fs::remove_file(&old);
    let m = Marker { from: env!("CARGO_PKG_VERSION").into(), to: rel.version.clone(), exe: exe.clone(), old: old.clone(), starts: 0, at: now_ms() };
    std::fs::write(data_dir.join(MARKER), serde_json::to_vec(&m)?)?;
    std::fs::rename(&exe, &old)?;
    if let Err(e) = std::fs::rename(&new, &exe) {
        std::fs::rename(&old, &exe)?;
        let _ = std::fs::remove_file(data_dir.join(MARKER));
        return Err(e.into());
    }
    tracing::info!(target: "hub::update", "version {} is in place; restarting", rel.version);
    Ok(())
}

/// Puts the earlier program and database back.
pub fn roll_back(data_dir: &Path) -> Result<()> {
    let path = data_dir.join(MARKER);
    let m: Marker = serde_json::from_slice(&std::fs::read(&path)?)?;
    let bad = m.exe.with_extension(format!("failed{}", std::env::consts::EXE_SUFFIX));
    let _ = std::fs::remove_file(&bad);
    std::fs::rename(&m.exe, &bad)?;
    std::fs::rename(&m.old, &m.exe)?;
    restore_database(data_dir, m.at)?;
    std::fs::remove_file(&path)?;
    Ok(())
}

/// Puts back the copy made right before a migration since `since`. Without a migration there is
/// nothing to undo.
pub fn restore_database(data_dir: &Path, since: i64) -> Result<()> {
    let copy = std::fs::read_dir(backup::dir(data_dir))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("pre-migration-"))
        .filter(|e| {
            e.metadata()
                .and_then(|x| x.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .is_some_and(|t| t.as_millis() as i64 >= since)
        })
        .max_by_key(std::fs::DirEntry::file_name);
    if let Some(c) = copy {
        for n in ["hub.db-wal", "hub.db-shm"] {
            let _ = std::fs::remove_file(data_dir.join(n));
        }
        std::fs::copy(c.path(), data_dir.join(db::FILE))?;
    }
    Ok(())
}

/// Called first at every start. Returns true when a failed update was undone and the program on
/// disk must be started again.
pub fn guard_start(data_dir: &Path) -> bool {
    let path = data_dir.join(MARKER);
    let Ok(raw) = std::fs::read(&path) else { return false };
    let Ok(mut m) = serde_json::from_slice::<Marker>(&raw) else {
        let _ = std::fs::remove_file(&path);
        return false;
    };
    if m.to != env!("CARGO_PKG_VERSION") {
        return false;
    }
    m.starts += 1;
    if m.starts <= 2 {
        let _ = std::fs::write(&path, serde_json::to_vec(&m).unwrap_or_default());
        return false;
    }
    match roll_back(data_dir) {
        Ok(()) => {
            eprintln!("version {} did not start twice; version {} was restored", m.to, m.from);
            true
        }
        Err(e) => {
            eprintln!("version {} did not start and could not be undone: {e}", m.to);
            false
        }
    }
}

/// The new version is serving, so the update is final. The old program stays next to it.
pub fn confirm_started(data_dir: &Path) {
    let _ = std::fs::remove_dir_all(data_dir.join(STAGED));
    let path = data_dir.join(MARKER);
    if let Ok(raw) = std::fs::read(&path)
        && let Ok(m) = serde_json::from_slice::<Marker>(&raw)
        && m.to == env!("CARGO_PKG_VERSION")
        && std::fs::remove_file(&path).is_ok()
    {
        tracing::info!(target: "hub::update", "updated from {} to {}", m.from, m.to);
    }
}
pub fn pending(data_dir: &Path) -> bool {
    data_dir.join(MARKER).exists()
}

/// Updates of a Linux service. The hub runs as a user that may not change its own program, so it
/// leaves the new program in the data folder and systemd starts this program as root to install it.
///
/// Everything in the data folder can be written by the hub and the MCP servers it starts. The root
/// side therefore trusts none of it: it checks the signature and version again, on its own copy
/// in memory, and never writes in that folder.
#[cfg(target_os = "linux")]
pub mod helper {
    use super::*;
    use crate::service;
    use std::{io::Read, os::unix::fs::MetadataExt, os::unix::fs::OpenOptionsExt, os::unix::process::CommandExt};

    const REQUEST: &str = "update-request.json";
    const OUTCOME: &str = "/run/hkmcp-hub-update/outcome.json";

    #[derive(Serialize, Deserialize)]
    struct Request {
        version: String,
        signature: String,
        /// Where the hub answers on this machine.
        url: String,
    }
    #[derive(Debug, Clone, Serialize, Deserialize)]
    pub struct Outcome {
        pub version: String,
        /// Empty when the update worked.
        pub error: String,
        pub at: i64,
    }

    pub fn ready() -> bool {
        service::update_helper_active()
    }

    /// The last update that failed, unless this version is already as new.
    pub fn failure() -> Option<Outcome> {
        let o: Outcome = serde_json::from_slice(&std::fs::read(OUTCOME).ok()?).ok()?;
        (!o.error.is_empty() && !newer(env!("CARGO_PKG_VERSION"), &o.version) && o.version != env!("CARGO_PKG_VERSION")).then_some(o)
    }

    /// Called in the hub: downloads, checks, makes a backup and asks for the installation.
    pub async fn request(data_dir: &Path, pool: &sqlx::SqlitePool, master: &MasterKey, source: &Source, rel: &Release, url: String) -> Result<()> {
        let bin = source.program(rel).await?;
        backup::before_upgrade(data_dir, pool, master).await?;
        let dir = data_dir.join(STAGED);
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("program"), &bin)?;
        let signature = rel.assets[&platform()].signature.clone();
        let ask = dir.join("request");
        std::fs::write(&ask, serde_json::to_vec(&Request { version: rel.version.clone(), signature, url })?)?;
        // systemd watches this name, so it must appear complete.
        std::fs::rename(ask, data_dir.join(REQUEST))?;
        tracing::info!(target: "hub::update", "version {} was handed to the update service", rel.version);
        Ok(())
    }

    /// Reads a regular file and follows no link, because another user controls the folder.
    fn read(path: &Path, max: u64) -> Result<Vec<u8>> {
        let f = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path).context(path.display())?;
        let m = f.metadata()?;
        if !m.is_file() || m.len() > max {
            bail!("{} is not a file of the expected size", path.display());
        }
        let mut b = vec![];
        f.take(max).read_to_end(&mut b)?;
        Ok(b)
    }

    /// Called as root by systemd.
    pub async fn run(data_dir: &Path) -> Result<()> {
        if unsafe { libc::geteuid() } != 0 {
            bail!("only the update service uses this. Run: sudo hkmcp-hub update");
        }
        let mut version = String::new();
        let r = apply(data_dir, &mut version).await;
        let o = Outcome { version, error: r.as_ref().err().map(ToString::to_string).unwrap_or_default(), at: now_ms() };
        std::fs::write(OUTCOME, serde_json::to_vec(&o)?).context(OUTCOME)?;
        r
    }

    async fn apply(data_dir: &Path, version: &mut String) -> Result<()> {
        let req: Request = serde_json::from_slice(&read(&data_dir.join(REQUEST), 64 << 10)?).context("the request is not valid")?;
        if !newer(&req.version, env!("CARGO_PKG_VERSION")) {
            bail!("the requested version is not newer than {}", env!("CARGO_PKG_VERSION"));
        }
        version.clone_from(&req.version);
        let bin = read(&data_dir.join(STAGED).join("program"), MAX_BINARY as u64)?;
        verify(key()?, &bin, &req.signature, &req.version)?;
        let owner = std::fs::metadata(data_dir)?;
        if owner.uid() == 0 {
            bail!("{} belongs to root, not to the user of the service", data_dir.display());
        }
        let (exe, new, old) = put_beside(&bin, &req.version)?;
        std::fs::copy(&exe, &old)?;
        let since = now_ms();
        std::fs::rename(&new, &exe)?;
        println!("Version {} is in place. Restarting the hub.", req.version);
        if service::control("restart").is_ok() && answers(&req.url, &req.version).await {
            println!("Version {} is running.", req.version);
            return Ok(());
        }
        let _ = service::control("stop");
        std::fs::rename(&old, &exe)?;
        // The database belongs to the service user, so that user puts it back.
        let undone = std::process::Command::new(&exe)
            .arg("--data-dir")
            .arg(data_dir)
            .args(["update", "--undo-database", &since.to_string()])
            .uid(owner.uid())
            .gid(owner.gid())
            .status();
        service::control("start")?;
        if !undone.is_ok_and(|s| s.success()) {
            bail!("version {} did not start. Version {} is back, but the database could not be put back", req.version, env!("CARGO_PKG_VERSION"));
        }
        bail!("version {} did not start. Version {} is back", req.version, env!("CARGO_PKG_VERSION"))
    }

    async fn answers(url: &str, version: &str) -> bool {
        for _ in 0..120 {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if crate::net::health(url).await.is_ok_and(|v| v["version"] == version) {
                return true;
            }
            if service::failed() {
                return false;
            }
        }
        false
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn reads_only_plain_files() {
            let d = tempfile::tempdir().unwrap();
            let (file, link) = (d.path().join("file"), d.path().join("link"));
            std::fs::write(&file, "12345").unwrap();
            std::os::unix::fs::symlink(&file, &link).unwrap();
            assert_eq!(read(&file, 5).unwrap(), b"12345");
            assert!(read(&file, 4).is_err() && read(&link, 5).is_err() && read(d.path(), 5).is_err());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let hub = || Feed::GitHub("a/b".into());
        for u in ["https://github.com/a/b", "https://github.com/a/b/", "https://github.com/a/b.git", "https://github.com/a/b/releases"] {
            assert_eq!(feed(u), hub(), "{u}");
        }
        for u in ["https://example.com/a/b", "https://github.com/a/b/releases/latest/download/latest.json", "http://github.com/a/b"] {
            assert_eq!(feed(u), Feed::File(u.into()));
        }
        assert!(matches!(feed(""), Feed::GitHub(_)));
    }

    /// GitHub's API as the hub uses it for a private repository: the token is needed, and files are
    /// on another host that must not see it.
    #[tokio::test]
    async fn github_release() {
        use axum::{
            Json, Router,
            http::{HeaderMap, StatusCode},
            response::{IntoResponse, Redirect},
            routing::get,
        };
        crate::net::tls::install_crypto();
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let api = format!("http://127.0.0.1:{port}");
        let ok = |h: &HeaderMap| h.get("authorization").is_some_and(|v| v == "Bearer secret");
        let base = api.clone();
        let app = Router::new()
            .route("/repos/a/b/releases/latest", get(async move |h: HeaderMap| {
                if !ok(&h) {
                    return StatusCode::NOT_FOUND.into_response();
                }
                Json(serde_json::json!({"tag_name": "v9.0.0", "html_url": "https://github.com/a/b/releases/tag/v9.0.0", "body": "News", "published_at": "2026-12-29T00:00:00Z",
                    "assets": [{"name": "latest.json", "url": format!("{base}/asset/1")}, {"name": "hub", "url": format!("{base}/asset/2")}]})).into_response()
            }))
            .route("/asset/1", get(async move |h: HeaderMap| {
                if !ok(&h) || h["accept"] != "application/octet-stream" {
                    return StatusCode::NOT_FOUND.into_response();
                }
                Redirect::temporary(&format!("http://localhost:{port}/file")).into_response()
            }))
            .route("/file", get(async |h: HeaderMap| {
                if h.contains_key("authorization") {
                    return StatusCode::BAD_REQUEST.into_response();
                }
                Json(serde_json::json!({"version": "9.0.0", "assets": {
                    "one": {"url": "https://github.com/a/b/releases/download/v9.0.0/hub", "signature": "s"},
                    "two": {"url": "https://github.com/a/b/releases/download/v9.0.0/missing", "signature": "s"}}})).into_response()
            }));
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        let source = |token: Option<&str>| Source { feed: Feed::GitHub("a/b".into()), api: api.clone(), token: token.map(String::from) };
        let r = source(Some("secret")).fetch().await.unwrap();
        assert_eq!((r.version.as_str(), r.notes.as_str(), r.assets.len()), ("9.0.0", "News", 1));
        assert_eq!(r.assets["one"].url, format!("{api}/asset/2"));
        let e = source(None).fetch().await.unwrap_err().to_string();
        assert!(e.contains("access token"), "{e}");
    }

    #[test]
    fn rejects_bad_signatures() {
        // The published test vector of the minisign-verify crate.
        let key = "RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3";
        let sig = "untrusted comment: signature from minisign secret key\nRUQf6LRCGA9i559r3g7V1qNyJDApGip8MfqcadIgT9CuhV3EMhHoN1mGTkUidF/z7SrlQgXdy8ofjb7bNJJylDOocrCo8KLzZwo=\ntrusted comment: timestamp:1556193335\tfile:test\ny/rUw2y8/hOUYjZU71eHp/Wo1KZ40fGy2VJEDl34XMJM+TX48Ss/17u3IvIfbVR1FkZZSNCisQbuQY+bHwhEBg==";
        let e = verify(key, b"changed", sig, "9.9.9").unwrap_err().to_string();
        assert!(e.contains("not installed") || e.contains("signature"), "{e}");
    }

    #[test]
    fn only_newer_versions() {
        assert!(newer("0.2.0", "0.1.0") && !newer("0.1.0", "0.1.0") && !newer("junk", "0.1.0"));
    }
}
