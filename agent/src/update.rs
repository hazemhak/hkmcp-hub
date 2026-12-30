//! New versions from the hub. Only a program that carries a valid signature of the project and is newer is used.
use minisign_verify::{PublicKey, Signature};
use std::path::PathBuf;

/// The public key that this build trusts. Builds without one do not update themselves.
pub const KEY: Option<&str> = match option_env!("HKMCP_UPDATE_PUBKEY") {
    Some(k) if !k.is_empty() => Some(k),
    _ => None,
};
const LARGEST: u64 = 200 << 20;

#[derive(Default)]
pub struct Incoming {
    data: Vec<u8>,
}

/// The signed comment says which version the signature is for, so an old program cannot be sold as a new one.
pub fn verify(key: &str, data: &[u8], signature: &str, current: &str) -> Result<String, String> {
    let key = PublicKey::from_base64(key).map_err(|e| format!("The key of this build is not valid: {e}"))?;
    let s = Signature::decode(signature).map_err(|e| format!("The signature cannot be read: {e}"))?;
    key.verify(data, &s, false).map_err(|e| format!("The signature does not fit: {e}"))?;
    let v = s.trusted_comment().trim().strip_prefix("HKCUA ").ok_or("The signature is not for this program")?.trim().to_string();
    match (semver::Version::parse(&v), semver::Version::parse(current)) {
        (Ok(new), Ok(old)) if new > old => Ok(v),
        _ => Err(format!("{v} is not newer than {current}")),
    }
}

impl Incoming {
    /// Adds a piece. True when all are there and the new program is in place.
    pub fn add(&mut self, _version: &str, signature: &str, total: u64, offset: u64, data: &[u8]) -> Result<bool, String> {
        let key = KEY.ok_or("This build has no key to check updates with")?;
        if total > LARGEST || offset != self.data.len() as u64 && offset != 0 || offset + data.len() as u64 > total {
            return Err("The pieces of the update do not fit".into());
        }
        if offset == 0 {
            self.data.clear();
        }
        self.data.extend_from_slice(data);
        if (self.data.len() as u64) < total {
            return Ok(false);
        }
        let all = std::mem::take(&mut self.data);
        verify(key, &all, signature, crate::sys::VERSION)?;
        put(&all).map_err(|e| format!("The new program could not be written: {e}"))?;
        Ok(true)
    }
}

fn paths() -> std::io::Result<(PathBuf, PathBuf, PathBuf)> {
    let exe = std::env::current_exe()?;
    Ok((exe.with_extension("new"), exe.with_extension("old"), exe))
}
/// Windows lets a running program be renamed, not overwritten.
fn put(data: &[u8]) -> std::io::Result<()> {
    let (new, old, exe) = paths()?;
    std::fs::write(&new, data)?;
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&exe, &old)?;
    std::fs::rename(&new, &exe).inspect_err(|_| drop(std::fs::rename(&old, &exe)))
}
pub fn restart() {
    if let Ok((_, _, exe)) = paths() {
        let _ = std::process::Command::new(exe).args(["--tray", "--after"]).spawn();
    }
    crate::ui::quit();
}
/// The version before this one is not needed any more.
pub fn clean() {
    if let Ok((new, old, _)) = paths() {
        let _ = std::fs::remove_file(old);
        let _ = std::fs::remove_file(new);
    }
}
