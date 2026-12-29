//! Encrypted backups and safe restores.
//!
//! A backup is an age file (passphrase mode) holding a gzipped tar: a manifest, a copy of the
//! database, certificates and, when a person chose the passphrase, the master key. Backups made
//! without a passphrase are locked with a key derived from this hub's master key.
use crate::{
    app::Hub,
    bail,
    crypto::{self, MasterKey},
    db,
    error::anyhow_lite::{Context, Error, Result},
    gateway::{
        Event,
        config::{Kind, ServerConfig},
    },
    settings::{Settings, now_ms},
};
use age::secrecy::SecretString;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    path::{Path, PathBuf},
};

const PENDING: &str = "restore-pending";
const EXT: &str = "hkbak";
/// Decompressed size limit, so a crafted archive cannot fill the disk.
const MAX_UNPACKED: u64 = 8 << 30;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Manifest {
    pub format: u32,
    pub version: String,
    pub schema: i64,
    pub created_at: i64,
    pub os: String,
    pub arch: String,
    /// Identifies the master key without revealing it.
    pub key_id: String,
    pub files: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct BackupInfo {
    pub name: String,
    pub size: u64,
    pub created_at: i64,
    /// manual, scheduled or upgrade
    pub reason: String,
    /// Can be restored on another machine with its passphrase.
    pub portable: bool,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct Report {
    pub version: String,
    pub created_at: i64,
    pub os: String,
    pub users: i64,
    pub servers: i64,
    pub warnings: Vec<String>,
}

pub fn dir(data_dir: &Path) -> PathBuf {
    data_dir.join("backups")
}
fn key_id(k: &MasterKey) -> String {
    k.derive_hex("key id")[..16].to_string()
}

/// A temporary directory that is removed when dropped.
struct Scratch(PathBuf);
impl Scratch {
    fn new(data_dir: &Path) -> Result<Self> {
        let p = data_dir.join(format!("tmp-{}", crypto::new_id()));
        std::fs::create_dir_all(&p)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(Self(p))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const PASS_KEY: &str = "backup_passphrase";
/// Stores the passphrase for scheduled backups. `None` goes back to the hub's own key.
pub async fn set_passphrase(hub: &Hub, pass: Option<&str>) -> Result<()> {
    match pass {
        Some(p) => {
            let v = hex::encode(hub.key.seal(PASS_KEY, p.as_bytes())?);
            sqlx::query("INSERT INTO settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
                .bind(PASS_KEY)
                .bind(v)
                .execute(&hub.db)
                .await?;
        }
        None => {
            sqlx::query("DELETE FROM settings WHERE key=?").bind(PASS_KEY).execute(&hub.db).await?;
        }
    }
    Ok(())
}
pub async fn stored_passphrase(pool: &SqlitePool, key: &MasterKey) -> Result<Option<String>> {
    let v: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key=?").bind(PASS_KEY).fetch_optional(pool).await?;
    v.map(|v| Ok(String::from_utf8(key.open(PASS_KEY, &hex::decode(v)?)?)?)).transpose()
}

pub async fn create(data_dir: &Path, pool: &SqlitePool, key: &MasterKey, reason: &str, pass: Option<&str>) -> Result<BackupInfo> {
    if pass.is_some_and(|p| p.chars().count() < 10) {
        bail!("use a passphrase with at least 10 characters");
    }
    let out_dir = dir(data_dir);
    std::fs::create_dir_all(&out_dir)?;
    let tmp = Scratch::new(data_dir)?;
    let copy = tmp.0.join(db::FILE);
    db::copy_without(pool, &copy, SKIP).await?;
    strip(&copy).await?;

    let now = now_ms();
    let stamp = chrono::DateTime::from_timestamp_millis(now).unwrap_or_default().format("%Y%m%dT%H%M%SZ");
    let name = format!("hkmcp-{reason}-{}-v{}-{stamp}.{EXT}", if pass.is_some() { "portable" } else { "local" }, env!("CARGO_PKG_VERSION"));
    let (path, part) = (out_dir.join(&name), out_dir.join(format!(".{name}.part")));
    let (data_dir, key, pass) = (data_dir.to_path_buf(), key.clone(), pass.map(String::from));
    let written = {
        let part = part.clone();
        tokio::task::spawn_blocking(move || -> Result<()> { write_archive(&data_dir, &tmp.0, &key, pass, now, &part) }).await?
    };
    if let Err(e) = written {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    std::fs::rename(&part, &path)?;
    describe(&path).context("backup file")
}

/// Tables a restore rebuilds or must not bring back. The catalog alone can hold 100,000 rows.
const SKIP: &[&str] = &["sessions", "catalog", "request_log"];

/// Makes a restored hub download its catalogs again.
async fn strip(copy: &Path) -> Result<()> {
    use sqlx::{ConnectOptions, Connection};
    let mut c = db::options(copy).journal_mode(sqlx::sqlite::SqliteJournalMode::Delete).connect().await?;
    for q in [
        "UPDATE registries SET cursor=NULL,pass_since=NULL,pass_started=NULL,synced_until=NULL,last_sync_at=NULL,last_error=NULL,failures=0",
        // An approval must not come back to life with a restored backup.
        "UPDATE native_approvals SET state='expired',params=NULL WHERE state IN ('pending','approved')",
    ] {
        sqlx::query(q).execute(&mut c).await?;
    }
    c.close().await?;
    Ok(())
}

fn recipient(pass: SecretString, strong: bool) -> age::scrypt::Recipient {
    let mut r = age::scrypt::Recipient::new(pass);
    if !strong {
        // The derived key already has 256 bits of entropy; stretching it adds nothing.
        r.set_work_factor(10);
    }
    r
}

fn write_archive(data_dir: &Path, tmp: &Path, key: &MasterKey, pass: Option<String>, now: i64, to: &Path) -> Result<()> {
    let mut files: Vec<(String, Vec<u8>)> = vec![];
    for f in std::fs::read_dir(data_dir.join("tls")).into_iter().flatten().flatten() {
        if f.file_type()?.is_file() {
            files.push((format!("tls/{}", f.file_name().to_string_lossy()), std::fs::read(f.path())?));
        }
    }
    if pass.is_some() {
        files.push((MasterKey::FILE.into(), key.to_hex().into_bytes()));
    }
    let db_path = tmp.join(db::FILE);
    let mut hashes: BTreeMap<String, String> = files.iter().map(|(n, d)| (n.clone(), crypto::sha256_hex(d))).collect();
    hashes.insert(db::FILE.into(), hash_file(&db_path)?);
    let manifest = Manifest {
        format: 1,
        version: env!("CARGO_PKG_VERSION").into(),
        schema: db::latest_schema(),
        created_at: now,
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        key_id: key_id(key),
        files: hashes,
    };
    let strong = pass.is_some();
    let secret = SecretString::from(pass.unwrap_or_else(|| key.derive_hex("backup")));
    let r = recipient(secret, strong);
    crypto::write_private(to, b"")?;
    let file = std::fs::OpenOptions::new().write(true).truncate(true).open(to)?;
    let enc = age::Encryptor::with_recipients(std::iter::once(&r as &dyn age::Recipient))?.wrap_output(std::io::BufWriter::new(file))?;
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(enc, flate2::Compression::default()));
    let mut add = |name: &str, data: &[u8]| -> Result<()> {
        let mut h = tar::Header::new_gnu();
        h.set_size(data.len() as u64);
        h.set_mode(0o600);
        tar.append_data(&mut h, name, data)?;
        Ok(())
    };
    add("manifest.json", &serde_json::to_vec_pretty(&manifest)?)?;
    for (n, d) in &files {
        add(n, d)?;
    }
    tar.append_path_with_name(&db_path, db::FILE)?;
    let mut out = tar.into_inner()?.finish()?.finish()?;
    out.flush()?;
    out.get_ref().sync_all()?;
    Ok(())
}

fn hash_file(p: &Path) -> Result<String> {
    use sha2::Digest;
    let mut h = sha2::Sha256::new();
    let mut f = std::fs::File::open(p)?;
    let mut buf = vec![0u8; 1 << 16];
    loop {
        match f.read(&mut buf)? {
            0 => return Ok(hex::encode(h.finalize())),
            n => h.update(&buf[..n]),
        }
    }
}

fn describe(path: &Path) -> Option<BackupInfo> {
    let name = path.file_name()?.to_str()?.to_string();
    let mut parts = name.strip_suffix(&format!(".{EXT}"))?.strip_prefix("hkmcp-")?.split('-');
    let (reason, portable) = (parts.next()?.to_string(), parts.next()? == "portable");
    let stamp = name.rsplit_once('-')?.1.strip_suffix(&format!(".{EXT}"))?;
    let created = chrono::NaiveDateTime::parse_from_str(stamp, "%Y%m%dT%H%M%SZ").ok()?;
    Some(BackupInfo { size: std::fs::metadata(path).ok()?.len(), created_at: created.and_utc().timestamp_millis(), name, reason, portable })
}

pub fn list(data_dir: &Path) -> Vec<BackupInfo> {
    let mut v: Vec<BackupInfo> = std::fs::read_dir(dir(data_dir)).into_iter().flatten().flatten().filter_map(|e| describe(&e.path())).collect();
    v.sort_by_key(|b| std::cmp::Reverse(b.created_at));
    v
}

/// The path of a listed backup. Names are matched against the listing, never joined as given.
pub fn path_of(data_dir: &Path, name: &str) -> Option<PathBuf> {
    list(data_dir).into_iter().find(|b| b.name == name).map(|b| dir(data_dir).join(b.name))
}

pub async fn run_if_due(hub: &Hub) -> Result<()> {
    let s = hub.settings.load();
    let all: Vec<BackupInfo> = list(&hub.data_dir).into_iter().filter(|b| b.reason == "scheduled").collect();
    let due = all.first().is_none_or(|b| now_ms() - b.created_at >= i64::from(s.backup.interval_hours) * 3_600_000);
    if !due || hub.auth.needs_setup().await? {
        return Ok(());
    }
    let _one = hub.admin_lock.lock().await;
    let pass = stored_passphrase(&hub.db, &hub.key).await?;
    let b = create(&hub.data_dir, &hub.db, &hub.key, "scheduled", pass.as_deref()).await?;
    tracing::info!(target: "hub::backup", "scheduled backup {} written", b.name);
    for old in list(&hub.data_dir).iter().filter(|b| b.reason == "scheduled").skip(s.backup.keep as usize) {
        let _ = std::fs::remove_file(dir(&hub.data_dir).join(&old.name));
    }
    let _ = hub.events.send(Event::Backup);
    Ok(())
}

fn unpack(from: impl Read, pass: Option<&str>, key: &MasterKey, to: &Path) -> Result<Manifest> {
    let dec = age::Decryptor::new(from).context("this is not an HKMCP Hub backup")?;
    let mut ids = vec![];
    for p in [pass.map(String::from), Some(key.derive_hex("backup"))].into_iter().flatten() {
        let mut id = age::scrypt::Identity::new(SecretString::from(p));
        id.set_max_work_factor(22);
        ids.push(id);
    }
    let plain = match dec.decrypt(ids.iter().map(|i| i as &dyn age::Identity)) {
        Ok(r) => r,
        Err(_) if pass.is_some() => bail!("the passphrase is wrong"),
        Err(_) => bail!("this backup needs its passphrase"),
    };
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(plain).take(MAX_UNPACKED));
    let mut manifest: Option<Manifest> = None;
    let mut seen = BTreeMap::new();
    for e in tar.entries()? {
        let mut e = e.context("the backup is damaged")?;
        let name = e.path()?.to_string_lossy().replace('\\', "/");
        let plain_name = |n: &str| !n.is_empty() && !n.starts_with('.') && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
        let ok = e.header().entry_type().is_file()
            && (matches!(name.as_str(), "manifest.json" | db::FILE | MasterKey::FILE) || name.strip_prefix("tls/").is_some_and(plain_name));
        if !ok {
            bail!("the backup contains an unexpected file: {name}");
        }
        if name == "manifest.json" {
            manifest = Some(serde_json::from_reader(&mut e)?);
            continue;
        }
        let path = to.join(&name);
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p)?;
        }
        crypto::write_private(&path, b"")?;
        let mut f = std::fs::OpenOptions::new().write(true).truncate(true).open(&path)?;
        std::io::copy(&mut e, &mut f).context("the backup is damaged")?;
        f.sync_all()?;
        seen.insert(name, hash_file(&path)?);
    }
    let m = manifest.context("the backup has no manifest")?;
    if m.format != 1 {
        bail!("this backup was made by a newer version of the hub");
    }
    if m.files != seen {
        bail!("the backup is damaged: its contents do not match the manifest");
    }
    Ok(m)
}

/// Checks a backup completely. With `stage`, leaves it ready to be applied at the next start.
pub async fn restore(data_dir: &Path, key: &MasterKey, from: &Path, pass: Option<&str>, stage: bool) -> Result<Report> {
    let tmp = Scratch::new(data_dir)?;
    let file = std::fs::File::open(from)?;
    let (key2, pass2, to) = (key.clone(), pass.map(String::from), tmp.0.clone());
    let m = tokio::task::spawn_blocking(move || unpack(std::io::BufReader::new(file), pass2.as_deref(), &key2, &to)).await??;
    if m.schema > db::latest_schema() {
        bail!("this backup comes from hub {}, which is newer than this one. Update the hub first", m.version);
    }
    if key_id(key) != m.key_id {
        if !tmp.0.join(MasterKey::FILE).exists() {
            bail!("this backup belongs to another hub and does not include its key. Use a backup made with a passphrase");
        }
        if std::env::var("HKMCP_MASTER_KEY").is_ok_and(|v| !v.trim().is_empty()) {
            bail!("this backup uses another master key, but this hub's key is set by HKMCP_MASTER_KEY. Remove that variable first");
        }
    }
    let report = inspect(&tmp.0.join(db::FILE), &m, stage).await?;
    if stage {
        let pending = data_dir.join(PENDING);
        let _ = std::fs::remove_dir_all(&pending);
        std::fs::rename(&tmp.0, &pending)?;
    }
    Ok(report)
}

async fn inspect(path: &Path, m: &Manifest, fix: bool) -> Result<Report> {
    use sqlx::{ConnectOptions, Connection};
    let mut c = db::options(path).create_if_missing(false).journal_mode(sqlx::sqlite::SqliteJournalMode::Delete).connect().await?;
    let check: String = sqlx::query_scalar("PRAGMA integrity_check").fetch_one(&mut c).await?;
    if check != "ok" {
        bail!("the database in this backup is damaged");
    }
    let admins: i64 = sqlx::query_scalar("SELECT count(*) FROM users WHERE role='admin' AND disabled=0").fetch_one(&mut c).await?;
    if admins == 0 {
        bail!("this backup has no active administrator, so nobody could sign in after restoring it");
    }
    let mut warnings = vec![];
    let here = std::env::consts::OS;
    let servers: Vec<(String, String, String)> =
        sqlx::query_as("SELECT name,kind,config FROM servers WHERE native IS NULL ORDER BY name").fetch_all(&mut c).await?;
    for (name, kind, config) in &servers {
        let Ok(cfg) = serde_json::from_str::<ServerConfig>(config) else { continue };
        if kind == Kind::Stdio.as_str() {
            if which::which(&cfg.command).is_err() {
                warnings.push(format!("{name}: \"{}\" was not found on this machine.", cfg.command));
            }
            if m.os != here {
                let foreign = |v: &&String| {
                    let win = v.as_bytes().get(1) == Some(&b':') && v.as_bytes().get(2).is_some_and(|c| matches!(c, b'\\' | b'/'));
                    if here == "windows" { v.starts_with('/') && v.len() > 2 } else { win || v.starts_with("\\\\") }
                };
                for v in cfg.args.iter().chain(cfg.env.values()).chain(cfg.variables.values()).filter(foreign) {
                    warnings.push(format!("{name}: the path {v} comes from {} and needs changing here.", m.os));
                }
            }
        }
    }
    let settings: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key='settings'").fetch_optional(&mut c).await?;
    if let Some(mut s) = settings.and_then(|v| serde_json::from_str::<serde_json::Value>(&v).ok()) {
        let bind = s["network"]["bind"].as_str().unwrap_or("0.0.0.0").to_string();
        let usable = bind.parse().is_ok_and(|ip| std::net::TcpListener::bind(std::net::SocketAddr::new(ip, 0)).is_ok());
        if !usable {
            warnings.push(format!("The hub was bound to {bind}, which this machine does not have. It will listen on all addresses instead."));
            if fix {
                s["network"]["bind"] = "0.0.0.0".into();
                sqlx::query("UPDATE settings SET value=? WHERE key='settings'").bind(s.to_string()).execute(&mut c).await?;
            }
        }
        if let Some(p) = s["network"]["public_url"].as_str().filter(|p| !p.is_empty()) {
            warnings.push(format!("The public address stays {p}. Point it at this machine or change it in Settings."));
        }
    }
    let users: i64 = sqlx::query_scalar("SELECT count(*) FROM users").fetch_one(&mut c).await?;
    c.close().await?;
    Ok(Report { version: m.version.clone(), created_at: m.created_at, os: m.os.clone(), users, servers: servers.len() as i64, warnings })
}

/// Swaps in a staged restore. Runs before the database is opened. The replaced files are kept.
/// Every step can be repeated, so a crash in the middle continues at the next start.
pub fn apply_pending_restore(data_dir: &Path) -> Result<()> {
    let pending = data_dir.join(PENDING);
    if !pending.exists() {
        return Ok(());
    }
    let keep = pending.join(".replaced");
    std::fs::create_dir_all(&keep)?;
    let set_aside = |name: &str| -> Result<()> {
        let (from, to) = (data_dir.join(name), keep.join(name.replace('/', "_")));
        if from.exists() && !to.exists() {
            std::fs::rename(&from, &to).context(format!("moving {name} aside"))?;
        }
        Ok(())
    };
    if pending.join(db::FILE).exists() {
        for n in ["hub.db-wal", "hub.db-shm", db::FILE] {
            set_aside(n)?;
        }
        std::fs::rename(pending.join(db::FILE), data_dir.join(db::FILE))?;
    }
    if pending.join(MasterKey::FILE).exists() {
        set_aside(MasterKey::FILE)?;
        std::fs::rename(pending.join(MasterKey::FILE), data_dir.join(MasterKey::FILE))?;
    }
    if pending.join("tls").exists() {
        set_aside("tls")?;
        std::fs::rename(pending.join("tls"), data_dir.join("tls"))?;
    }
    let to = dir(data_dir).join(format!("before-restore-{}", chrono::Utc::now().format("%Y%m%d%H%M%S")));
    std::fs::create_dir_all(dir(data_dir))?;
    std::fs::rename(&keep, &to)?;
    std::fs::remove_dir_all(&pending)?;
    tracing::info!(target: "hub::backup", "backup restored; the replaced files are in {}", to.display());
    Ok(())
}

/// The bind address and port back to defaults, for `hkmcp-hub reset-network`.
pub async fn reset_network(data_dir: &Path) -> Result<()> {
    let pool = db::open(data_dir).await?;
    let mut s = Settings::load(&pool).await?;
    s.network = Default::default();
    s.save(&pool, Some("reset-network")).await?;
    pool.close().await;
    Ok(())
}

/// A copy next to an upgrade, always made with the hub's own key.
pub async fn before_upgrade(data_dir: &Path, pool: &SqlitePool, key: &MasterKey) -> Result<String> {
    Ok(create(data_dir, pool, key, "upgrade", None).await.map_err(|e| Error::msg(format!("backup before the upgrade failed: {e}")))?.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn hub_dir() -> (tempfile::TempDir, SqlitePool, MasterKey) {
        let d = tempfile::tempdir().unwrap();
        let key = MasterKey::load(d.path(), false).unwrap();
        let pool = db::open(d.path()).await.unwrap();
        sqlx::query("INSERT INTO users(id,username,password_hash,role,created_at) VALUES('u','admin','x','admin',0)").execute(&pool).await.unwrap();
        (d, pool, key)
    }

    #[tokio::test]
    async fn portable_backup_moves_to_a_new_hub() {
        let (a, pool, key) = hub_dir().await;
        let cfg = serde_json::json!({"command": "no-such-program", "args": ["C:\\data\\x"]});
        sqlx::query("INSERT INTO servers(id,slug,name,kind,config,created_at,updated_at) VALUES('s','s','S','stdio',?,0,0)")
            .bind(cfg.to_string())
            .execute(&pool)
            .await
            .unwrap();
        let b = create(a.path(), &pool, &key, "manual", Some("correct horse battery")).await.unwrap();
        assert!(b.portable && list(a.path()).len() == 1);
        let file = path_of(a.path(), &b.name).unwrap();
        let raw = std::fs::read(&file).unwrap();
        assert!(!raw.windows(6).any(|w| w == b"SQLite"), "the backup must be encrypted");

        let (t, pool2, key2) = hub_dir().await;
        assert!(restore(t.path(), &key2, &file, None, false).await.unwrap_err().to_string().contains("needs its passphrase"));
        assert!(restore(t.path(), &key2, &file, Some("wrong passphrase"), false).await.unwrap_err().to_string().contains("wrong"));
        let r = restore(t.path(), &key2, &file, Some("correct horse battery"), true).await.unwrap();
        assert_eq!((r.users, r.servers), (1, 1));
        assert!(r.warnings.iter().any(|w| w.contains("no-such-program")));
        pool2.close().await;
        apply_pending_restore(t.path()).unwrap();
        assert_eq!(MasterKey::load(t.path(), true).unwrap().to_hex(), key.to_hex());
        let p = db::open(t.path()).await.unwrap();
        assert_eq!(sqlx::query_scalar::<_, i64>("SELECT count(*) FROM servers WHERE native IS NULL").fetch_one(&p).await.unwrap(), 1);
        assert!(!t.path().join(PENDING).exists());
        apply_pending_restore(t.path()).unwrap();
    }

    #[tokio::test]
    async fn local_backup_only_opens_here() {
        let (a, pool, key) = hub_dir().await;
        let b = create(a.path(), &pool, &key, "scheduled", None).await.unwrap();
        let file = path_of(a.path(), &b.name).unwrap();
        restore(a.path(), &key, &file, None, false).await.unwrap();
        let (t, _p, key2) = hub_dir().await;
        assert!(restore(t.path(), &key2, &file, None, false).await.is_err());
        let mut raw = std::fs::read(&file).unwrap();
        let n = raw.len();
        raw[n - 40] ^= 1;
        std::fs::write(&file, raw).unwrap();
        assert!(restore(a.path(), &key, &file, None, false).await.is_err(), "a changed file must be refused");
    }

    #[test]
    fn names_cannot_escape() {
        let d = tempfile::tempdir().unwrap();
        assert!(path_of(d.path(), "../master.key").is_none());
    }
}
