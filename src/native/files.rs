//! Files on both kinds of targets. Contents travel over SFTP, or directly for the local computer.
use super::{Fail, Manager, Native, conn::Host, policy::Reach, posix::quote};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use futures::{StreamExt, future::BoxFuture};
use russh_sftp::{
    client::{SftpSession, error::Error as SftpError},
    protocol::{OpenFlags, StatusCode},
};
use serde_json::{Map, Value, json};
use std::{sync::Arc, time::Duration};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeekExt, AsyncWrite, AsyncWriteExt};
use tokio_util::sync::CancellationToken;

/// Checks a path and brings it into one form: `/a/b`, `~/a` or `C:\a\b`. `..` is refused rather than resolved, because
/// what it means depends on links.
pub fn parse(m: Manager, p: &str) -> Result<String, Fail> {
    let bad = |why: &str| Err(Fail::invalid(format!("the path {why}")));
    if p.is_empty() || p.len() > 4096 || p.chars().any(char::is_control) {
        return bad("is empty, too long or has control characters");
    }
    if m == Manager::Esxi {
        return super::esxi::DsPath::parse(p).map(|p| p.to_string());
    }
    if m == Manager::Synology {
        return super::synology::files::parse(p);
    }
    if m == Manager::Ssh {
        let (home, rest) = match p.strip_prefix('~') {
            Some(r) if r.is_empty() || r.starts_with('/') => (true, r),
            _ => (false, p),
        };
        if !home && !p.starts_with('/') {
            return bad("must be complete, starting with / or ~/");
        }
        let parts: Vec<&str> = rest.split('/').filter(|s| !s.is_empty() && *s != ".").collect();
        if parts.contains(&"..") {
            return bad("must not contain ..");
        }
        return Ok(match (home, parts.is_empty()) {
            (true, true) => "~".into(),
            (true, false) => format!("~/{}", parts.join("/")),
            (false, _) => format!("/{}", parts.join("/")),
        });
    }
    let s = p.replace('/', "\\");
    // The form SFTP uses: /C:/folder.
    let s = match s.strip_prefix('\\') {
        Some(r) if r.as_bytes().get(1) == Some(&b':') => r.to_string(),
        _ => s,
    };
    let b = s.as_bytes();
    if b.len() < 2 || !b[0].is_ascii_alphabetic() || b[1] != b':' || (b.len() > 2 && b[2] != b'\\') {
        return bad("must be complete, such as C:\\Folder\\File. Network and device paths are not supported");
    }
    let mut parts = vec![];
    for c in s[2..].split('\\').filter(|c| !c.is_empty() && *c != ".") {
        win_name(c)?;
        parts.push(c);
    }
    Ok(format!("{}:\\{}", b[0].to_ascii_uppercase() as char, parts.join("\\")))
}

/// One part of a Windows path. Refuses what Windows would silently turn into another name.
fn win_name(c: &str) -> Result<(), Fail> {
    let bad = |why: &str| Err(Fail::invalid(format!("\"{c}\" is not usable in a Windows path: {why}")));
    if c == ".." {
        return bad("the path must not contain ..");
    }
    if c.contains(['<', '>', ':', '"', '|', '?', '*', '/', '\\']) {
        return bad("it has a character that Windows does not allow");
    }
    if c.ends_with(['.', ' ']) {
        return bad("it ends with a dot or a space");
    }
    let stem = c.split('.').next().unwrap_or("").trim_end().to_uppercase();
    let numbered = |p: &str| stem.strip_prefix(p).is_some_and(|n| matches!(n.chars().collect::<Vec<_>>()[..], ['0'..='9' | '¹' | '²' | '³']));
    if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&stem.as_str()) || numbered("COM") || numbered("LPT") {
        return bad("the name is reserved for a device");
    }
    Ok(())
}

/// The name of a file without a folder.
fn name_only(m: Manager, n: &str) -> Result<(), Fail> {
    if n.is_empty() || n == "." || n == ".." || n.contains('/') || n.len() > 255 || n.chars().any(char::is_control) {
        return Err(Fail::invalid("the new name must be a name without a folder"));
    }
    if m == Manager::Windows { win_name(n) } else { Ok(()) }
}

fn sep(m: Manager) -> char {
    if m == Manager::Windows { '\\' } else { '/' }
}
pub fn split(m: Manager, p: &str) -> (String, String) {
    let (dir, name) = p.rsplit_once(sep(m)).unwrap_or(("", p));
    let dir = match (m, dir) {
        (Manager::Ssh, "") => "/".to_string(),
        (Manager::Windows, d) if d.len() == 2 => format!("{d}\\"),
        (_, d) => d.to_string(),
    };
    (dir, name.to_string())
}
fn join(m: Manager, dir: &str, name: &str) -> String {
    if dir.ends_with(sep(m)) { format!("{dir}{name}") } else { format!("{dir}{}{name}", sep(m)) }
}
pub fn within(m: Manager, root: &str, p: &str) -> bool {
    let f = |s: &str| if m == Manager::Windows { s.to_lowercase() } else { s.to_string() };
    let (root, p) = (f(root), f(p));
    p == root || p.strip_prefix(&root).is_some_and(|r| root.ends_with(sep(m)) || r.starts_with(sep(m)))
}
fn is_root(m: Manager, p: &str) -> bool {
    split(m, p).1.is_empty()
}

fn sftp_fail(e: SftpError, path: &str) -> Fail {
    match &e {
        SftpError::Status(s) => match s.status_code {
            StatusCode::NoSuchFile => Fail::new("not_found", format!("{path} does not exist.")),
            StatusCode::PermissionDenied => Fail::new("permission_denied", format!("The account may not access {path}.")),
            StatusCode::OpUnsupported => Fail::new("unsupported", "The server does not support this file operation."),
            _ => Fail::new(
                "failed",
                format!("The server could not do this with {path}: {}", if s.error_message.is_empty() { "Failure" } else { &s.error_message }),
            ),
        },
        SftpError::Timeout => Fail::new("timeout", "The server did not answer the file request in time."),
        _ => Fail::new("closed", format!("The file connection broke: {e}")),
    }
}
fn io_fail(e: &std::io::Error, path: &str) -> Fail {
    match e.kind() {
        std::io::ErrorKind::NotFound => Fail::new("not_found", format!("{path} does not exist.")),
        std::io::ErrorKind::PermissionDenied => Fail::new("permission_denied", format!("The account may not access {path}.")),
        std::io::ErrorKind::AlreadyExists => Fail::new("exists", format!("{path} exists already.")),
        _ => Fail::new("failed", format!("{path}: {e}")),
    }
}

pub type Reader = Box<dyn AsyncRead + Send + Unpin>;

pub struct Files<'a> {
    pub n: &'a Arc<Native>,
    pub h: &'a Arc<Host>,
    pub reach: Reach,
    pub ct: &'a CancellationToken,
    pub timeout: Duration,
}

/// What a path is about to be used for.
#[derive(Clone, Copy, PartialEq)]
enum Use {
    /// What it leads to.
    Existing,
    /// The entry itself, even when it is a link.
    Entry,
    /// Something that may not be there yet.
    New,
}

impl Files<'_> {
    fn m(&self) -> Manager {
        self.h.target.load().manager
    }
    fn wire(&self, p: &str) -> String {
        if self.m() == Manager::Windows { format!("/{}", p.replace('\\', "/")) } else { p.to_string() }
    }

    async fn home(&self, s: &SftpSession) -> Result<String, Fail> {
        s.canonicalize(".").await.map_err(|e| sftp_fail(e, "the home folder"))
    }

    /// Checks a path against the allowed folders, following links first. Returns the path to use.
    async fn resolve(&self, p: &str, u: Use) -> Result<String, Fail> {
        let m = self.m();
        let mut p = parse(m, p)?;
        let mut roots = self.h.target.load().config.allowed_paths.clone();
        if self.reach == Reach::All {
            roots.clear();
        }
        let outside = |p: &str| Fail::new("outside", format!("{p} is outside the folders that are allowed on this server."));
        if roots.is_empty() && !self.reach.free(&roots) {
            return Err(Fail::new("outside", "No folders are allowed on this server yet. An administrator can add them to the server's settings."));
        }
        if m == Manager::Windows {
            let roots: Vec<String> = roots.iter().map(|r| parse(m, r)).collect::<Result<_, _>>()?;
            // Junctions and links below the allowed folder are checked by the script that uses the path.
            return if roots.is_empty() || roots.iter().any(|r| within(m, r, &p)) { Ok(p) } else { Err(outside(&p)) };
        }
        let s = self.n.sftp(self.h).await?;
        let home = if p.starts_with('~') || roots.iter().any(|r| r.starts_with('~')) { Some(self.home(&s).await?) } else { None };
        let expand = |x: String| match (&home, x.strip_prefix('~')) {
            (Some(h), Some(r)) => format!("{}{r}", h.trim_end_matches('/')),
            _ => x,
        };
        p = expand(p);
        let real = match u {
            Use::Existing => s.canonicalize(p.as_str()).await.map_err(|e| sftp_fail(e, &p))?,
            Use::Entry | Use::New => {
                // The closest folder that exists decides where the rest ends up.
                let (mut dir, mut rest) = split(m, &p);
                loop {
                    // Some servers answer for a path that does not exist, so ask for the folder itself first.
                    let known = match s.metadata(dir.as_str()).await {
                        Ok(_) => s.canonicalize(dir.as_str()).await,
                        Err(e) => Err(e),
                    };
                    match known {
                        Ok(d) => break if rest.is_empty() { d } else { join(m, &d, &rest) },
                        Err(_) if u == Use::New && dir != "/" => {
                            let (d, n) = split(m, &dir);
                            rest = format!("{n}/{rest}");
                            dir = d;
                        }
                        Err(e) => return Err(sftp_fail(e, &dir)),
                    }
                }
            }
        };
        if !roots.is_empty() {
            let mut ok = false;
            for r in roots {
                let r = expand(parse(m, &r)?);
                let r = s.canonicalize(r.as_str()).await.unwrap_or(r);
                ok |= within(m, &r, &real);
            }
            if !ok {
                return Err(outside(&p));
            }
        }
        Ok(real)
    }

    /// The real path of something that exists, when it is in an allowed folder.
    pub async fn existing(&self, p: &str) -> Result<String, Fail> {
        self.resolve(p, Use::Existing).await
    }

    /// Runs one of the Windows file scripts. Refuses links below the allowed folders.
    async fn win(&self, op: &str, mut args: Value) -> Result<Value, Fail> {
        let t = self.h.target.load();
        let roots: Vec<String> = t.config.allowed_paths.iter().map(|r| parse(Manager::Windows, r)).collect::<Result<_, _>>()?;
        args["op"] = json!(op);
        args["roots"] = json!(roots);
        self.n.ps(self.h, super::windows::FILES, args, self.timeout, self.ct).await
    }
    async fn sh(&self, script: &str, vars: &[(&str, &str)], what: &str) -> Result<Vec<u8>, Fail> {
        let o = self.n.sh(self.h, script, vars, self.timeout, self.ct).await?;
        match o.exit {
            Some(0) => Ok(o.stdout),
            _ if o.timed_out => Err(Fail::new("timeout", "The server did not finish this in time. It was stopped, and may be half done.")),
            _ => {
                let e = String::from_utf8_lossy(&o.stderr);
                let e = e.lines().next().unwrap_or("").trim().to_string();
                let code = if e.to_lowercase().contains("permission denied") || e.contains("not permitted") { "permission_denied" } else { "failed" };
                Err(Fail::new(code, if e.is_empty() { format!("The server could not {what}.") } else { format!("The server could not {what}: {e}") }))
            }
        }
    }

    pub async fn list(&self, p: &str, hidden: bool, offset: usize, limit: usize) -> Result<Value, Fail> {
        let m = self.m();
        let p = self.resolve(p, Use::Existing).await?;
        if m == Manager::Windows {
            return self.win("list", json!({"path": p, "hidden": hidden, "offset": offset, "limit": limit})).await;
        }
        let s = self.n.sftp(self.h).await?;
        let dir = s.read_dir(p.as_str()).await.map_err(|e| sftp_fail(e, &p))?;
        let mut all: Vec<_> = dir.filter(|e| !matches!(e.file_name().as_str(), "." | "..") && (hidden || !e.file_name().starts_with('.'))).collect();
        all.sort_by_cached_key(|e| (!e.metadata().is_dir(), e.file_name().to_lowercase()));
        let total = all.len();
        let mut page: Vec<BoxFuture<'_, Value>> = vec![];
        for e in all.into_iter().skip(offset).take(limit) {
            let (s, at) = (s.clone(), join(m, &p, &e.file_name()));
            page.push(Box::pin(async move {
                let mut v = entry(&e.file_name(), &e.metadata());
                if e.metadata().is_symlink() {
                    // Whether it can be opened like a folder.
                    v["leads_to"] = json!(s.metadata(at).await.ok().map(|m| kind(&m)));
                }
                v
            }));
        }
        let entries: Vec<Value> = futures::stream::iter(page).buffered(16).collect().await;
        Ok(json!({"path": p, "entries": entries, "total": total, "next_offset": (offset + limit < total).then_some(offset + limit)}))
    }

    pub async fn info(&self, p: &str) -> Result<Value, Fail> {
        let m = self.m();
        let p = self.resolve(p, Use::Entry).await?;
        if m == Manager::Windows {
            return self.win("info", json!({"path": p})).await;
        }
        let s = self.n.sftp(self.h).await?;
        let a = s.symlink_metadata(p.as_str()).await.map_err(|e| sftp_fail(e, &p))?;
        let mut v = entry(&split(m, &p).1, &a);
        v["path"] = json!(p);
        if a.is_symlink() {
            v["link_target"] = json!(s.read_link(p.as_str()).await.ok());
        }
        // SFTP only knows numbers for the owner.
        if let Ok(o) = self.sh("ls -ld -- \"$P\"", &[("P", &p)], "look at this").await {
            let o = String::from_utf8_lossy(&o).into_owned();
            let f: Vec<&str> = o.split_whitespace().collect();
            if f.len() > 3 {
                (v["owner"], v["group"]) = (json!(f[2]), json!(f[3]));
            }
        }
        Ok(v)
    }

    async fn size_of(&self, p: &str) -> Result<Option<u64>, Fail> {
        let dir = || Fail::invalid(format!("{p} is a folder"));
        if self.m() == Manager::Windows {
            let v = self.win("info", json!({"path": p, "follow": true})).await?;
            return if v["kind"] == "folder" { Err(dir()) } else { Ok(v["size"].as_u64()) };
        }
        let a = self.n.sftp(self.h).await?.metadata(p).await.map_err(|e| sftp_fail(e, p))?;
        if a.is_dir() {
            return Err(dir());
        }
        if !a.is_regular() {
            return Err(Fail::invalid(format!("{p} is not a regular file")));
        }
        Ok(a.size)
    }

    /// Opens a file for reading. Returns its size too.
    pub async fn reader(&self, p: &str, offset: u64) -> Result<(String, u64, Reader), Fail> {
        let p = self.resolve(p, Use::Existing).await?;
        // Also refuses folders.
        let said = self.size_of(&p).await?;
        // The open file knows its size best: Windows says 0 for a link to a file, and a file can change in between.
        let size;
        let r: Reader = if self.h.target.load().local {
            let mut f = tokio::fs::File::open(&p).await.map_err(|e| io_fail(&e, &p))?;
            size = f.metadata().await.ok().map(|m| m.len());
            f.seek(std::io::SeekFrom::Start(offset)).await.map_err(|e| io_fail(&e, &p))?;
            Box::new(f)
        } else {
            let mut f = self.n.sftp(self.h).await?.open_with_flags(self.wire(&p), OpenFlags::READ).await.map_err(|e| sftp_fail(e, &p))?;
            size = f.metadata().await.ok().and_then(|m| m.size);
            if offset > 0 {
                f.seek(std::io::SeekFrom::Start(offset)).await.map_err(|e| io_fail(&e, &p))?;
            }
            Box::new(f)
        };
        let size = size.or(said).ok_or_else(|| Fail::new("failed", format!("The computer did not say how large {p} is.")))?;
        Ok((p, size, r))
    }

    async fn bytes(&self, p: &str, offset: u64, limit: usize) -> Result<(String, u64, Vec<u8>), Fail> {
        let (p, size, r) = self.reader(p, offset).await?;
        let mut data = Vec::new();
        let read = async { r.take(limit as u64).read_to_end(&mut data).await.map_err(|e| io_fail(&e, &p)) };
        tokio::select! {
            r = tokio::time::timeout(self.timeout, read) => r.map_err(|_| Fail::new("timeout", "The file could not be read in time."))??,
            () = self.ct.cancelled() => return Err(Fail::new("cancelled", "The transfer was cancelled.")),
        };
        Ok((p, size, data))
    }

    pub async fn read_text(&self, p: &str, offset: u64, limit: usize) -> Result<Value, Fail> {
        let (p, size, mut data) = self.bytes(p, offset, limit).await?;
        let next = |n: usize| (offset + (n as u64) < size).then_some(offset + n as u64);
        if offset == 0 && data.starts_with(&[0xff, 0xfe]) {
            let odd = data.len() % 2;
            data.truncate(data.len() - odd);
            let (n, units) = (data.len(), data[2..].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>());
            return Ok(json!({"path": p, "size": size, "encoding": "utf-16", "content": String::from_utf16_lossy(&units), "next_offset": next(n)}));
        }
        let ok = match std::str::from_utf8(&data) {
            Ok(_) => data.len(),
            // The limit can fall into the middle of a character.
            Err(e) if e.error_len().is_none() && next(data.len()).is_some() => e.valid_up_to(),
            Err(_) => 0,
        };
        if (ok == 0 && !data.is_empty()) || data.contains(&0) {
            return Err(Fail::new("binary", format!("{p} is not a UTF-8 text file. Download it instead.")));
        }
        data.truncate(ok);
        Ok(json!({"path": p, "size": size, "encoding": "utf-8", "content": String::from_utf8_lossy(&data), "next_offset": next(ok)}))
    }

    pub async fn read_base64(&self, p: &str, offset: u64, limit: usize) -> Result<Value, Fail> {
        let (p, size, data) = self.bytes(p, offset, limit).await?;
        let end = offset + data.len() as u64;
        Ok(json!({"path": p, "size": size, "offset": offset, "content_base64": B64.encode(&data), "next_offset": (end < size).then_some(end)}))
    }

    /// Writes next to the file first and then swaps, so that a broken transfer never leaves half a file.
    pub async fn write(&self, p: &str, overwrite: bool, backup: bool, mut data: Reader, max: u64) -> Result<Value, Fail> {
        let m = self.m();
        let asked = parse(m, p)?;
        if is_root(m, &asked) {
            return Err(Fail::invalid("a file name is missing"));
        }
        let win = m == Manager::Windows;
        let mut p = self.resolve(p, Use::New).await?;
        let mut old = None;
        if win {
            let v = self.win("target", json!({"path": p})).await?;
            if v["exists"] == true && !overwrite {
                return Err(exists(&p));
            }
            old = (v["exists"] == true).then(Default::default);
        } else if let Ok(a) = self.n.sftp(self.h).await?.symlink_metadata(p.as_str()).await {
            if !overwrite {
                return Err(exists(&p));
            }
            if a.is_symlink() {
                // Write what the link leads to, after checking that this is allowed too.
                p = self.resolve(&p, Use::Existing).await?;
            }
            let a = self.n.sftp(self.h).await?.metadata(p.as_str()).await.map_err(|e| sftp_fail(e, &p))?;
            if !a.is_regular() {
                return Err(Fail::invalid(format!("{p} is not a regular file")));
            }
            old = Some(a);
        }
        let (dir, name) = split(m, &p);
        let short: String = name.chars().take(60).collect();
        let tmp = join(m, &dir, &format!(".{short}.{}.hkmcp", crate::crypto::sha256_hex(crate::crypto::new_id()).chars().take(10).collect::<String>()));
        let local = self.h.target.load().local;
        let mut out: Box<dyn AsyncWrite + Send + Unpin> = if local {
            Box::new(tokio::fs::OpenOptions::new().write(true).create_new(true).open(&tmp).await.map_err(|e| io_fail(&e, &p))?)
        } else {
            let s = self.n.sftp(self.h).await?;
            Box::new(s.open_with_flags(self.wire(&tmp), OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE).await.map_err(|e| sftp_fail(e, &p))?)
        };
        let copy = async {
            let (mut buf, mut n) = (vec![0u8; 256 << 10], 0u64);
            loop {
                let got = data.read(&mut buf).await.map_err(|e| Fail::new("closed", format!("The upload broke off: {e}")))?;
                if got == 0 {
                    break;
                }
                n += got as u64;
                if n > max {
                    return Err(Fail::new("too_large", format!("The file is larger than the limit of {} MB.", max >> 20)));
                }
                out.write_all(&buf[..got]).await.map_err(|e| io_fail(&e, &p))?;
            }
            out.flush().await.map_err(|e| io_fail(&e, &p))?;
            out.shutdown().await.map_err(|e| io_fail(&e, &p))?;
            Ok(n)
        };
        let r = tokio::select! {
            r = copy => r,
            () = self.ct.cancelled() => Err(Fail::new("cancelled", "The transfer was cancelled. The file was not changed.")),
        };
        drop(out);
        let r = match r {
            Ok(n) => self.swap(&tmp, &p, old.as_ref(), backup).await.map(|b| (n, b)),
            Err(f) => Err(f),
        };
        match r {
            Ok((n, saved)) => Ok(json!({"path": p, "bytes": n, "replaced": old.is_some(), "backup": saved})),
            Err(f) => {
                // Also when the request itself was cancelled.
                let free = CancellationToken::new();
                let me = Files { ct: &free, ..*self };
                let _ = if win {
                    me.win("unlink", json!({"path": tmp})).await.map(drop)
                } else {
                    match me.n.sftp(me.h).await {
                        Ok(s) => s.remove_file(tmp.as_str()).await.map_err(|e| sftp_fail(e, &tmp)),
                        Err(e) => Err(e),
                    }
                };
                Err(f)
            }
        }
    }

    async fn swap(&self, tmp: &str, p: &str, old: Option<&russh_sftp::protocol::FileAttributes>, backup: bool) -> Result<Option<String>, Fail> {
        let stamp = chrono::Utc::now().format("%Y%m%d-%H%M%S");
        let saved = (backup && old.is_some()).then(|| format!("{p}.bak-{stamp}"));
        if self.m() == Manager::Windows {
            self.win("swap", json!({"path": tmp, "to": p, "replace": old.is_some(), "backup": saved})).await?;
            return Ok(saved);
        }
        let s = self.n.sftp(self.h).await?;
        let Some(old) = old else {
            // Refuses to replace a file that appeared in the meantime.
            s.rename(tmp, p)
                .await
                .map_err(|e| if matches!(&e, SftpError::Status(s) if s.status_code == StatusCode::Failure) { exists(p) } else { sftp_fail(e, p) })?;
            return Ok(None);
        };
        if let Some(b) = &saved {
            self.sh("cp -p -- \"$P\" \"$B\"", &[("P", p), ("B", b)], "make the backup").await?;
        }
        let new = s.metadata(tmp).await.map_err(|e| sftp_fail(e, p))?;
        if new.uid == old.uid && new.gid == old.gid {
            if let Some(mode) = old.permissions {
                let mut a = russh_sftp::protocol::FileAttributes::empty();
                a.permissions = Some(mode & 0o7777);
                s.set_metadata(tmp, a).await.map_err(|e| sftp_fail(e, p))?;
            }
            if s.posix_rename(tmp, p).await.map_err(|e| sftp_fail(e, p))? {
                return Ok(saved);
            }
        }
        // Someone else's file keeps its owner when its contents are replaced in place.
        self.sh("cat < \"$T\" > \"$P\" && rm -f -- \"$T\"", &[("T", tmp), ("P", p)], "write the file").await?;
        Ok(saved)
    }

    pub async fn mkdir(&self, p: &str) -> Result<Value, Fail> {
        let p = self.resolve(p, Use::New).await?;
        if self.m() == Manager::Windows {
            self.win("mkdir", json!({"path": p})).await?;
        } else {
            self.sh("mkdir -p -- \"$P\"", &[("P", &p)], "create the folder").await?;
        }
        Ok(json!({"path": p}))
    }

    pub async fn rename(&self, p: &str, name: &str) -> Result<Value, Fail> {
        let m = self.m();
        name_only(m, name)?;
        let from = self.resolve(p, Use::Entry).await?;
        self.shift("move", &from, &join(m, &split(m, &from).0, name), false).await
    }
    pub async fn copy(&self, p: &str, to: &str, overwrite: bool) -> Result<Value, Fail> {
        let from = self.resolve(p, Use::Existing).await?;
        let to = self.resolve(to, Use::New).await?;
        self.shift("copy", &from, &to, overwrite).await
    }
    pub async fn rename_to(&self, p: &str, to: &str) -> Result<Value, Fail> {
        let from = self.resolve(p, Use::Entry).await?;
        let to = self.resolve(to, Use::New).await?;
        self.shift("move", &from, &to, false).await
    }
    async fn shift(&self, what: &str, from: &str, to: &str, overwrite: bool) -> Result<Value, Fail> {
        let m = self.m();
        if what == "move" {
            guard_system(self.m(), from)?;
        }
        if within(m, from, to) {
            return Err(Fail::invalid("a folder cannot go into itself"));
        }
        if m == Manager::Windows {
            self.win(what, json!({"path": from, "to": to, "replace": overwrite})).await?;
            return Ok(json!({"path": to}));
        }
        let s = self.n.sftp(self.h).await?;
        let src = s.symlink_metadata(from).await.map_err(|e| sftp_fail(e, from))?;
        if let Ok(a) = s.symlink_metadata(to).await {
            // A folder is never merged into another, and a link is not followed.
            if !overwrite || !a.is_regular() || !src.is_regular() {
                return Err(exists(to));
            }
        }
        let script = if what == "copy" { "cp -RPp -- \"$A\" \"$B\"" } else { "mv -- \"$A\" \"$B\"" };
        self.sh(script, &[("A", from), ("B", to)], what).await?;
        Ok(json!({"path": to}))
    }

    pub async fn delete(&self, p: &str, recursive: bool) -> Result<Value, Fail> {
        let p = self.resolve(p, Use::Entry).await?;
        guard_system(self.m(), &p)?;
        let m = self.m();
        for r in self.h.target.load().config.allowed_paths.iter().filter(|_| self.reach != Reach::All) {
            if parse(m, r)? == p {
                return Err(Fail::new("refused_critical", format!("{p} is one of the allowed folders, so it cannot be deleted as a whole.")));
            }
        }
        if m == Manager::Windows {
            self.win("delete", json!({"path": p, "recursive": recursive})).await?;
            return Ok(json!({"deleted": p}));
        }
        let s = self.n.sftp(self.h).await?;
        let a = s.symlink_metadata(p.as_str()).await.map_err(|e| sftp_fail(e, &p))?;
        if !a.is_dir() {
            s.remove_file(p.as_str()).await.map_err(|e| sftp_fail(e, &p))?;
        } else if recursive {
            self.sh("rm -rf -- \"$P\"", &[("P", &p)], "delete the folder").await?;
        } else {
            let empty = s.read_dir(p.as_str()).await.map_err(|e| sftp_fail(e, &p))?.all(|e| matches!(e.file_name().as_str(), "." | ".."));
            if !empty {
                return Err(Fail::new("not_empty", format!("{p} is not empty. Set recursive to delete everything in it.")));
            }
            s.remove_dir(p.as_str()).await.map_err(|e| sftp_fail(e, &p))?;
        }
        Ok(json!({"deleted": p}))
    }

    pub async fn search(&self, p: &str, name: &str, limit: usize) -> Result<Value, Fail> {
        let p = self.resolve(p, Use::Existing).await?;
        let pattern = if name.contains(['*', '?']) { name.to_string() } else { format!("*{name}*") };
        if self.m() == Manager::Windows {
            return self.win("search", json!({"path": p, "name": pattern, "limit": limit, "ms": self.timeout.as_millis() as u64 * 3 / 4})).await;
        }
        // Brackets and backslashes would be patterns too.
        let pattern: String = pattern.chars().flat_map(|c| if matches!(c, '[' | ']' | '\\') { vec!['\\', c] } else { vec![c] }).collect();
        let script = "T=; command -v timeout >/dev/null 2>&1 && T=\"timeout $S\"\n$T find \"$P\" -iname \"$N\" -print 2>/dev/null | head -n \"$L\"; :";
        let out = self
            .sh(script, &[("P", &p), ("N", &pattern), ("L", &(limit + 1).to_string()), ("S", &self.timeout.as_secs().max(1).to_string())], "search")
            .await?;
        let text = String::from_utf8_lossy(&out).into_owned();
        let mut found: Vec<&str> = text.lines().filter(|l| *l != p).collect();
        let more = found.len() > limit;
        found.truncate(limit);
        let s = self.n.sftp(self.h).await?;
        let mut page: Vec<BoxFuture<'_, Value>> = vec![];
        for f in found {
            let (s, f) = (s.clone(), f.to_string());
            page.push(Box::pin(async move {
                let name = split(Manager::Ssh, &f).1;
                let mut v = s.symlink_metadata(f.as_str()).await.map(|a| entry(&name, &a)).unwrap_or_else(|_| json!({"name": name}));
                v["path"] = json!(f);
                v
            }));
        }
        let entries: Vec<Value> = futures::stream::iter(page).buffered(16).collect().await;
        Ok(json!({"path": p, "entries": entries, "more": more}))
    }

    /// Runs one of the file operations of either manager.
    pub async fn run(&self, op: &str, a: &Map<String, Value>, cap: usize, max: u64) -> Result<Value, Fail> {
        let s = |k: &str| a.get(k).and_then(Value::as_str).unwrap_or("");
        let b = |k: &str| a.get(k) == Some(&Value::Bool(true));
        let n = |k: &str, d: u64| a.get(k).and_then(Value::as_u64).unwrap_or(d);
        let path = s("path");
        // One Windows operation covers these four. On Linux each is its own.
        let op = if op == "file_action" { s("action") } else { op };
        match op {
            "list_directory" => self.list(path, b("hidden"), n("offset", 0) as usize, n("limit", 200) as usize).await,
            "read_file" => self.read_text(path, n("offset", 0), (n("limit", cap as u64) as usize).min(cap)).await,
            "download" => self.read_base64(path, n("offset", 0), (n("limit", cap as u64) as usize).min(cap)).await,
            "write_file" => self.write(path, b("overwrite"), b("backup"), Box::new(std::io::Cursor::new(s("content").as_bytes().to_vec())), max).await,
            "upload" => {
                let data = B64.decode(s("content_base64").trim()).map_err(|_| Fail::invalid("content_base64 is not valid Base64"))?;
                self.write(path, b("overwrite"), b("backup"), Box::new(std::io::Cursor::new(data)), max).await
            }
            "create_directory" => self.mkdir(path).await,
            "rename" => self.rename(path, s("name")).await,
            "copy" => self.copy(path, s("to"), b("overwrite")).await,
            "move" => self.rename_to(path, s("to")).await,
            "delete" | "delete_file" => self.delete(path, b("recursive")).await,
            "file_info" => self.info(path).await,
            "search_files" => self.search(path, s("name"), n("limit", 200) as usize).await,
            "list_drives" => self.win("drives", json!({})).await,
            _ => Err(Fail::invalid("unknown file operation")),
        }
    }
}

const SYSTEM: &[&str] = &[
    "bin",
    "boot",
    "dev",
    "etc",
    "home",
    "lib",
    "lib32",
    "lib64",
    "libx32",
    "media",
    "mnt",
    "opt",
    "proc",
    "root",
    "run",
    "sbin",
    "srv",
    "sys",
    "tmp",
    "usr",
    "var",
    "volume1",
    "volume2",
    "Applications",
    "Library",
    "System",
    "Users",
    "private",
];
const WIN_SYSTEM: &[&str] =
    &["Windows", "Program Files", "Program Files (x86)", "ProgramData", "Users", "Recovery", "System Volume Information", "Boot", "EFI", "$Recycle.Bin"];

fn exists(p: &str) -> Fail {
    Fail::new("exists", format!("{p} exists already. Set overwrite to replace a file; that needs approval."))
}
fn kind(a: &russh_sftp::protocol::FileAttributes) -> &'static str {
    if a.is_dir() {
        "folder"
    } else if a.is_symlink() {
        "link"
    } else if a.is_regular() {
        "file"
    } else {
        "other"
    }
}
fn entry(name: &str, a: &russh_sftp::protocol::FileAttributes) -> Value {
    json!({
        "name": name, "kind": kind(a), "size": a.size, "modified": a.mtime.map(|t| i64::from(t) * 1000),
        "mode": a.permissions.map(mode_text), "octal": a.permissions.map(|p| format!("{:04o}", p & 0o7777)),
        "uid": a.uid, "gid": a.gid, "hidden": name.starts_with('.'),
    })
}
fn mode_text(p: u32) -> String {
    let c = |bit: u32, ch: char| if p & bit != 0 { ch } else { '-' };
    let x = |bit: u32, special: u32, set: char| match (p & bit != 0, p & special != 0) {
        (true, false) => 'x',
        (true, true) => set,
        (false, true) => set.to_ascii_uppercase(),
        _ => '-',
    };
    [c(0o400, 'r'), c(0o200, 'w'), x(0o100, 0o4000, 's'), c(0o40, 'r'), c(0o20, 'w'), x(0o10, 0o2000, 's'), c(4, 'r'), c(2, 'w'), x(1, 0o1000, 't')]
        .iter()
        .collect()
}

/// `cd` for a client's command. The folder has to exist.
pub fn cd(dir: &str) -> Result<String, Fail> {
    if dir.is_empty() {
        return Ok(String::new());
    }
    let d = parse(Manager::Ssh, dir)?;
    Ok(match d.strip_prefix('~') {
        Some("") => "cd ~ || exit 1\n".into(),
        Some(r) => format!("cd ~{} || exit 1\n", quote(r)),
        None => format!("cd {} || exit 1\n", quote(&d)),
    })
}

/// Refuses to move or delete what the operating system stands on.
fn guard_system(m: Manager, p: &str) -> Result<(), Fail> {
    let (dir, name) = split(m, p);
    let top = is_root(m, p)
        || (is_root(m, &dir) && if m == Manager::Ssh { SYSTEM.contains(&name.as_str()) } else { WIN_SYSTEM.iter().any(|s| s.eq_ignore_ascii_case(&name)) });
    if top {
        return Err(Fail::new("refused_critical", format!("{p} belongs to the operating system, so it is not changed as a whole.")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unix_paths() {
        let p = |s| parse(Manager::Ssh, s);
        assert_eq!(p("/a//b/./c/").unwrap(), "/a/b/c");
        assert_eq!((p("/").unwrap(), p("~").unwrap(), p("~/x y").unwrap()), ("/".into(), "~".into(), "~/x y".into()));
        assert_eq!(p("/ünï/ملف").unwrap(), "/ünï/ملف");
        for bad in ["", "a", "./a", "/a/../b", "/..", "~root/x", "/a\nb", "/a\0"] {
            assert!(p(bad).is_err(), "{bad:?}");
        }
        assert!(within(Manager::Ssh, "/srv", "/srv/a") && within(Manager::Ssh, "/", "/a") && within(Manager::Ssh, "/srv", "/srv"));
        assert!(!within(Manager::Ssh, "/srv", "/srvx") && !within(Manager::Ssh, "/srv", "/SRV/a"));
        assert_eq!(split(Manager::Ssh, "/a"), ("/".into(), "a".into()));
    }

    #[test]
    fn windows_paths() {
        let p = |s| parse(Manager::Windows, s);
        for (a, b) in [("c:\\", "C:\\"), ("C:", "C:\\"), ("d:/My Files/ä.txt", "D:\\My Files\\ä.txt"), ("/C:/a/b", "C:\\a\\b"), ("C:\\a\\\\.\\b\\", "C:\\a\\b")]
        {
            assert_eq!(p(a).unwrap(), b);
        }
        for bad in [
            "a\\b",
            "\\\\server\\share",
            "\\\\?\\C:\\x",
            "\\\\.\\PhysicalDrive0",
            "C:x",
            "C:\\a\\..\\b",
            "C:\\a:stream",
            "C:\\a.txt::$DATA",
            "C:\\a\\NUL",
            "C:\\com1.txt",
            "C:\\a. \\b",
            "C:\\a ",
            "C:\\a?",
            "/x",
            "C:\\x\\con .txt",
            "C:\\LPT¹",
        ] {
            assert!(p(bad).is_err(), "{bad:?}");
        }
        assert!(p("C:\\common\\console").is_ok());
        assert!(within(Manager::Windows, "C:\\Data", "c:\\data\\x") && !within(Manager::Windows, "C:\\Data", "C:\\Database"));
        assert!(within(Manager::Windows, "C:\\", "C:\\x") && !within(Manager::Windows, "C:\\", "D:\\x"));
        assert_eq!(split(Manager::Windows, "C:\\a"), ("C:\\".into(), "a".into()));
        assert!(is_root(Manager::Windows, "C:\\") && !is_root(Manager::Windows, "C:\\a"));
    }

    #[test]
    fn names_and_modes() {
        assert!(name_only(Manager::Ssh, "a b").is_ok() && name_only(Manager::Ssh, "a/b").is_err() && name_only(Manager::Windows, "a\\b").is_err());
        assert_eq!((mode_text(0o755), mode_text(0o4640), mode_text(0o1777)), ("rwxr-xr-x".into(), "rwSr-----".into(), "rwxrwxrwt".into()));
        assert_eq!(cd("/a'b").unwrap(), "cd '/a'\\''b' || exit 1\n");
        assert!(cd("rel").is_err());
    }

    // Checked here and not on a server, so that a mistake costs nothing.
    #[test]
    fn system_folders_are_refused() {
        for p in ["/", "/etc", "/usr", "/home", "/var"] {
            assert_eq!(guard_system(Manager::Ssh, p).unwrap_err().code, "refused_critical", "{p}");
        }
        for p in ["C:\\", "C:\\Windows", "c:\\users", "D:\\"] {
            assert_eq!(guard_system(Manager::Windows, p).unwrap_err().code, "refused_critical", "{p}");
        }
        assert!(guard_system(Manager::Ssh, "/home/me/old").is_ok() && guard_system(Manager::Windows, "C:\\Users\\me\\old").is_ok());
    }
}
