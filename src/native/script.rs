//! The hub's PowerShell script on a Windows computer: an ordinary, readable file, so that an antivirus can check it and
//! its owner can read it. The hub never hides it, never goes around a block, and never changes antivirus settings.
use super::{
    Fail, Native,
    conn::{self, Collect, Host, Run},
};
use russh_sftp::{
    client::{SftpSession, error::Error as SftpError},
    protocol::{OpenFlags, StatusCode},
};
use std::{sync::Arc, time::Duration};
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;

const TEXT: &str = include_str!("worker.ps1");
/// `UPDATE_INSTALL` in windows.rs uses the same folder.
const FOLDER: &str = "HKMCP Windows Manager";
const FILE: &str = "HKMCP-Windows-Manager.ps1";
/// `RemoteSigned` is for this one process. It is what Windows Server uses anyway, and a policy of the organisation still wins.
const FLAGS: [&str; 10] =
    ["-NoLogo", "-NoProfile", "-NonInteractive", "-InputFormat", "None", "-OutputFormat", "Text", "-ExecutionPolicy", "RemoteSigned", "-File"];

pub fn command(exe: &str, path: &str) -> String {
    // Both cmd.exe and PowerShell as login shells pass this on unchanged. File names cannot contain quotes.
    format!("{exe} {} \"{path}\"", FLAGS.join(" "))
}
pub fn local(exe: &str, path: &str) -> tokio::process::Command {
    let mut c = tokio::process::Command::new(exe);
    c.args(FLAGS).arg(path);
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().to_uppercase().starts_with("HKMCP_") {
            c.env_remove(k);
        }
    }
    #[cfg(windows)]
    c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    c.kill_on_drop(true);
    c
}

pub fn blocked(path: &str) -> Fail {
    Fail::new(
        "blocked",
        format!(
            "The antivirus on this computer blocked the hub's script {path}. Look at the antivirus' history there. You can read the file, and allow only this one if you trust it."
        ),
    )
}
pub fn is_block(id: &str) -> bool {
    id.contains("ScriptContainedMaliciousContent") || id.contains("containsavirus")
}

/// Where the script may go, best first. An administrator's file must be where other programs of the same person cannot change
/// it, because the hub runs it with full rights. The home folder is only for accounts that may not write there.
fn places(home: &str) -> Vec<String> {
    let home = home.trim_end_matches('/');
    let mut out = vec![];
    if let [b'/', d, b':', ..] = home.as_bytes() {
        out.push(format!("/{}:/Program Files/{FOLDER}", *d as char));
        if !d.eq_ignore_ascii_case(&b'C') {
            out.push(format!("/C:/Program Files/{FOLDER}"));
        }
    }
    out.push(format!("{home}/{FOLDER}"));
    out
}
fn shown(wire: &str) -> String {
    match wire.as_bytes() {
        [b'/', _, b':', ..] => wire[1..].replace('/', "\\"),
        _ => wire.into(),
    }
}
fn denied(e: &SftpError) -> bool {
    matches!(e, SftpError::Status(s) if s.status_code == StatusCode::PermissionDenied)
}
/// Whether the account can make files in this folder at all.
async fn may_write(s: &SftpSession, dir: &str) -> bool {
    let p = format!("{dir}/check-{}.tmp", crate::crypto::new_id());
    let Ok(mut f) = s.open_with_flags(p.as_str(), OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE).await else { return false };
    let _ = f.shutdown().await;
    let _ = s.remove_file(p).await;
    true
}
async fn write(s: &SftpSession, p: &str) -> Result<(), SftpError> {
    let mut f = s.open_with_flags(p, OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::TRUNCATE).await?;
    f.write_all(TEXT.as_bytes()).await?;
    f.shutdown().await?;
    Ok(())
}

impl Native {
    /// Puts the script on the computer unless it is there already. Returns its path.
    pub async fn put_script(self: &Arc<Self>, h: &Arc<Host>) -> Result<String, Fail> {
        // One at a time, so that no session starts from a half-written file.
        let _one = h.shells.writing.lock().await;
        if h.target.load().local {
            let p = self.scripts.join(FILE);
            let there = tokio::fs::read(&p).await.is_ok_and(|b| b == TEXT.as_bytes());
            if !there {
                let r = async {
                    tokio::fs::create_dir_all(&self.scripts).await?;
                    tokio::fs::write(&p, TEXT).await
                };
                r.await.map_err(|e| Fail::new("failed", format!("The hub could not write its script {}: {e}", p.display())))?;
            }
            return Ok(p.display().to_string());
        }
        let s = self.sftp(h).await.map_err(|f| {
            if f.code == "no_sftp" {
                Fail::new("no_sftp", "SFTP is off in this computer's SSH settings. The hub needs it to put its PowerShell script there. Turn on the line \"Subsystem sftp sftp-server.exe\" in C:\\ProgramData\\ssh\\sshd_config and restart the sshd service.")
            } else {
                f
            }
        })?;
        let home = s.canonicalize(".").await.map_err(|e| Fail::new("failed", format!("The home folder of the account cannot be found: {e}")))?;
        let places = places(&home);
        let (mut refused, mut last) = (places.len() == 1, None);
        for (i, dir) in places.iter().enumerate() {
            if i + 1 == places.len() && !refused {
                break;
            }
            let p = format!("{dir}/{FILE}");
            if s.read(p.as_str()).await.is_ok_and(|b| b == TEXT.as_bytes()) {
                return Ok(shown(&p));
            }
            if let Err(e) = s.create_dir(dir.as_str()).await {
                // Also fails when the folder is there, so writing decides.
                refused |= denied(&e);
            }
            match write(&s, &p).await {
                Ok(()) => return Ok(shown(&p)),
                // Only this file is refused: something guards it, and another folder would go around that.
                Err(e) if denied(&e) && may_write(&s, dir).await => return Err(blocked(&shown(&p))),
                Err(e) => {
                    refused |= denied(&e);
                    last = Some(format!("The hub could not write its script {}: {e}. An antivirus can stop this.", shown(&p)));
                }
            }
        }
        Err(Fail::new("failed", last.unwrap_or_default()))
    }

    /// Why PowerShell did not answer. `None` when nothing speaks for more than a missing program.
    pub async fn why_silent(self: &Arc<Self>, h: &Arc<Host>, exe: &str, path: &str) -> Option<Fail> {
        let mut all = Collect::new(16 << 10);
        let exit = if h.target.load().local {
            if tokio::fs::read(path).await.is_err() {
                return Some(blocked(path));
            }
            let c = local(exe, path).stdin(std::process::Stdio::null()).output();
            let o = tokio::time::timeout(Duration::from_secs(20), c).await.ok()?.ok()?;
            all.push(false, &o.stdout);
            all.push(true, &o.stderr);
            o.status.code()
        } else {
            let wire = if path.as_bytes().get(1) == Some(&b':') { format!("/{}", path.replace('\\', "/")) } else { path.into() };
            // It was there a moment ago. An antivirus removes a file, or keeps every program from opening it.
            if matches!(self.sftp(h).await.ok()?.read(wire).await, Err(SftpError::Status(_))) {
                return Some(blocked(path));
            }
            // The script ends at once when nothing comes in, and what kept it from starting is in the error output.
            let run = Run {
                command: command(exe, path),
                gate: None,
                stdin: vec![],
                hold_stdin: false,
                timeout: Duration::from_secs(20),
                ct: &CancellationToken::new(),
            };
            conn::run(self.channel(h).await.ok()?, run, |e, d| all.push(e, d)).await.ok()?.exit
        };
        let mut said = String::from_utf8_lossy(&all.o.stdout).into_owned() + &String::from_utf8_lossy(&all.o.stderr);
        // PowerShell breaks its messages into lines anywhere. These names are the same in every language of Windows.
        said.retain(|c| !c.is_whitespace());
        if is_block(&said) {
            return Some(blocked(path));
        }
        if said.contains("about_Execution_Policies") || said.contains("LinkID=135170") {
            return Some(Fail::new(
                "policy",
                format!("A policy on this computer does not allow PowerShell scripts, so the hub's script {path} cannot run. The hub does not go around it."),
            ));
        }
        (exit == Some(0)).then(|| {
            Fail::new("closed", "PowerShell was ended before it answered. If this happens again, look at the history of the antivirus on this computer.")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_is_plain() {
        // Windows PowerShell 5.1 reads files without a mark as the computer's old code page.
        assert!(TEXT.is_ascii() && !TEXT.to_lowercase().contains("base64"));
    }
    #[test]
    fn where_it_goes() {
        assert_eq!(places("/C:/Users/me"), ["/C:/Program Files/HKMCP Windows Manager", "/C:/Users/me/HKMCP Windows Manager"]);
        assert_eq!(places("/D:/Users/me").len(), 3);
        assert_eq!(places("/home/me/"), ["/home/me/HKMCP Windows Manager"]);
        assert_eq!(shown("/C:/Program Files/x"), "C:\\Program Files\\x");
        assert_eq!(shown("/home/x"), "/home/x");
    }
}
