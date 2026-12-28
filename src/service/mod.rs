//! Running as a system service: systemd on Linux, a Windows Service on Windows.
#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::*;
#[cfg(windows)]
pub use windows::*;

#[cfg(not(any(target_os = "linux", windows)))]
mod other {
    use crate::{bail, error::anyhow_lite::Result};
    pub fn install() -> Result<()> {
        bail!("service installation is available on Linux and Windows")
    }
    pub fn uninstall(_purge: bool) -> Result<()> {
        install()
    }
    pub fn control(_action: &str) -> Result<()> {
        install()
    }
    pub fn status() -> Result<String> {
        bail!("services are available on Linux and Windows")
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
    pub fn own_data_dir(_dir: &std::path::Path) {}
}
#[cfg(not(any(target_os = "linux", windows)))]
pub use other::*;
