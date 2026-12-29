//! Running as a system service: systemd on Linux, launchd on macOS, a Windows Service on Windows.
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(target_os = "macos")]
pub use macos::*;
#[cfg(windows)]
pub use windows::*;

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod other {
    use crate::{bail, error::anyhow_lite::Result};
    pub fn install() -> Result<()> {
        bail!("service installation is available on Linux, macOS and Windows")
    }
    pub fn uninstall(_purge: bool) -> Result<()> {
        install()
    }
    pub fn control(_action: &str) -> Result<()> {
        install()
    }
    pub fn status() -> Result<String> {
        bail!("services are available on Linux, macOS and Windows")
    }
    pub fn autostart() -> Option<bool> {
        None
    }
    pub fn set_autostart(_on: bool) -> Result<()> {
        install()
    }
    pub fn installed() -> bool {
        false
    }
}
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub use other::*;

/// Gives files a root command created back to the service user.
#[cfg(unix)]
pub fn own_data_dir(dir: &std::path::Path) {
    use std::os::unix::fs::MetadataExt;
    if unsafe { libc::geteuid() } != 0 {
        return;
    }
    let Ok(m) = std::fs::metadata(dir) else { return };
    fn walk(p: &std::path::Path, uid: u32, gid: u32) {
        let _ = std::os::unix::fs::lchown(p, Some(uid), Some(gid));
        if p.is_dir() && !p.is_symlink() {
            for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
                walk(&e.path(), uid, gid);
            }
        }
    }
    walk(dir, m.uid(), m.gid());
}
