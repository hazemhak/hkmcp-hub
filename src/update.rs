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
const MARKER: &str = "update-pending.json";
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

/// How this copy gets updated: `self`, `command` (needs administrator rights) or `docker`.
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
    if writable { "self" } else { "command" }
}

fn newer(a: &str, b: &str) -> bool {
    match (semver::Version::parse(a), semver::Version::parse(b)) {
        (Ok(a), Ok(b)) => a > b,
        _ => false,
    }
}

async fn download(url: &str, max: usize) -> Result<Vec<u8>> {
    let u = url::Url::parse(url)?;
    let local = matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
    if u.scheme() != "https" && !local {
        bail!("updates must come over https");
    }
    let policy = ssrf::Policy { allow_lan: local, lan: vec!["127.0.0.0/8".parse()?, "::1/128".parse()?] };
    let mut r =
        ssrf::client(policy, ssrf::Redirects::Any, Duration::from_secs(15))?.get(u).timeout(Duration::from_secs(600)).send().await?.error_for_status()?;
    let mut b = vec![];
    while let Some(c) = r.chunk().await? {
        b.extend_from_slice(&c);
        if b.len() > max {
            bail!("the download is larger than expected");
        }
    }
    Ok(b)
}

pub async fn fetch(feed: &str) -> Result<Release> {
    if feed.is_empty() {
        bail!("no update address is set (Settings, Updates)");
    }
    serde_json::from_slice(&download(feed, 1 << 20).await?).context("the update feed is not valid")
}

/// Refreshes the status shown in the dashboard. Errors are recorded there too.
pub async fn check(hub: &Hub) -> Result<Status> {
    let r = fetch(&hub.settings.load().updates.feed_url).await;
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

/// Downloads, verifies and swaps the program. The caller restarts the hub afterwards.
pub async fn install(data_dir: &Path, pool: &sqlx::SqlitePool, master: &MasterKey, rel: &Release) -> Result<()> {
    let Some(key) = PUBLIC_KEY else { bail!("this build has no update key, so it cannot verify updates. Install the new version by hand") };
    if !newer(&rel.version, env!("CARGO_PKG_VERSION")) {
        bail!("version {} is not newer than this one", rel.version);
    }
    let asset = rel.assets.get(&platform()).context(format!("this release has no file for {}", platform()))?;
    let bin = download(&asset.url, MAX_BINARY).await?;
    verify(key, &bin, &asset.signature, &rel.version)?;
    let exe = std::env::current_exe()?.canonicalize()?;
    let dir = exe.parent().context("program folder")?;
    let suffix = std::env::consts::EXE_SUFFIX;
    let (new, old) = (dir.join(format!("hkmcp-hub.new{suffix}")), dir.join(format!("hkmcp-hub.old{suffix}")));
    std::fs::write(&new, &bin).context(format!("cannot write to {}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755))?;
    }
    let ready = async {
        let v = run_version(&new)?;
        if v != format!("hkmcp-hub {}", rel.version) {
            bail!("the new file reports itself as \"{v}\"");
        }
        backup::before_upgrade(data_dir, pool, master).await
    }
    .await;
    if let Err(e) = ready {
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
    // Only a migrated database needs undoing: the copy made right before the migration.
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
                .is_some_and(|t| t.as_millis() as i64 >= m.at)
        })
        .max_by_key(std::fs::DirEntry::file_name);
    if let Some(c) = copy {
        for n in ["hub.db-wal", "hub.db-shm"] {
            let _ = std::fs::remove_file(data_dir.join(n));
        }
        std::fs::copy(c.path(), data_dir.join(db::FILE))?;
    }
    std::fs::remove_file(&path)?;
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

#[cfg(test)]
mod tests {
    use super::*;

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
