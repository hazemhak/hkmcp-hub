//! The agent's settings, in one small file. The token in it can only be read by the same Windows user.
use hkcua_protocol::Permissions;
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::{Arc, LazyLock},
};
use windows::Win32::{
    Foundation::{HLOCAL, LocalFree},
    Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData},
};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Address of the hub, such as `https://hub.example`.
    pub hub: String,
    pub name: String,
    /// `<computer id>.<token>`, encrypted by Windows for this user, in hex.
    token: String,
    /// SHA-256 of the hub's own certificate, when a person confirmed one that Windows does not trust.
    pub fingerprint: String,
    pub permissions: Permissions,
    /// The public key that this hub signs unlock requests for this computer with.
    pub unlock_key: String,
    /// The id that the hub gave this computer.
    pub computer: String,
    /// The service gave this account its connection, and may change it.
    pub of_service: bool,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            hub: String::new(),
            name: crate::sys::computer_name(),
            token: String::new(),
            fingerprint: String::new(),
            permissions: Permissions::default(),
            unlock_key: String::new(),
            computer: String::new(),
            of_service: false,
        }
    }
}

/// What the service needs to connect as this computer, and what it gives to the agent that it starts for an account.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Handover {
    pub hub: String,
    pub fingerprint: String,
    pub computer: String,
    pub unlock_key: String,
    pub name: String,
    pub permissions: Permissions,
    /// `<computer id>.<token>`
    pub token: String,
}
/// The environment variable in which the service hands it over.
pub const HANDOVER: &str = "HKCUA_HANDOVER";

/// The folder for settings and the connected browser. A file `portable.txt` beside the program keeps them there.
pub static DIR: LazyLock<PathBuf> = LazyLock::new(|| {
    if let Some(d) = std::env::var_os("HKCUA_DIR") {
        return d.into();
    }
    let exe = std::env::current_exe().unwrap_or_default();
    let here = exe.parent().map(PathBuf::from).unwrap_or_default();
    if here.join("portable.txt").exists() {
        return here.join("HKCUA-data");
    }
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("HKCUA")
});

fn file() -> PathBuf {
    DIR.join("config.json")
}

impl Config {
    pub fn load() -> Self {
        std::fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    /// Takes what the service handed over, unless a person connected this account to a hub.
    pub fn take_over(self) -> Self {
        let text = std::env::var(HANDOVER).ok();
        // Programs that the agent starts must not get it. No other thread runs yet.
        unsafe { std::env::remove_var(HANDOVER) };
        let Some(h) = text.and_then(|t| serde_json::from_str::<Handover>(&t).ok()) else { return self };
        if self.paired() && !self.of_service {
            return self;
        }
        let mut c = Self { hub: h.hub, fingerprint: h.fingerprint, computer: h.computer, unlock_key: h.unlock_key, name: h.name, of_service: true, ..self };
        if !c.paired() {
            c.permissions = h.permissions;
        }
        c.set_token(Some(&h.token));
        let _ = c.clone().save();
        c
    }
    /// Writes it completely or not at all, and makes it the one in use.
    pub fn save(self) -> std::io::Result<()> {
        std::fs::create_dir_all(&*DIR)?;
        let new = DIR.join("config.new");
        std::fs::write(&new, serde_json::to_vec_pretty(&self)?)?;
        std::fs::rename(new, file())?;
        crate::shared::SHARED.config.store(Arc::new(self));
        Ok(())
    }
    pub fn token(&self) -> Option<String> {
        let b = unhex(&self.token)?;
        String::from_utf8(dpapi(&b, false)?).ok().filter(|t| t.contains('.'))
    }
    pub fn paired(&self) -> bool {
        !self.token.is_empty()
    }
    pub fn set_token(&mut self, t: Option<&str>) {
        self.token = t.and_then(|t| dpapi(t.as_bytes(), true)).map(|b| hex(&b)).unwrap_or_default();
    }
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}
pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.is_empty() || !s.len().is_multiple_of(2) || !s.is_ascii() {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

/// Windows' protection of secrets, bound to the user who is signed in.
pub fn dpapi(b: &[u8], protect: bool) -> Option<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB { cbData: b.len() as u32, pbData: b.as_ptr().cast_mut() };
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if protect {
            CryptProtectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).ok()?;
        } else {
            CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).ok()?;
        }
        let r = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(Some(HLOCAL(out.pbData.cast())));
        Some(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_token_is_protected() {
        let mut c = Config::default();
        c.set_token(Some("id.secret"));
        assert!(!serde_json::to_string(&c).unwrap().contains("secret"));
        assert_eq!(c.token().unwrap(), "id.secret");
        c.token.replace_range(0..4, "0000");
        assert_eq!(c.token(), None);
        assert_eq!(unhex("zz"), None);
    }
}
