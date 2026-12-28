//! Secret storage: XChaCha20-Poly1305 with a master key that lives outside the database.
use crate::{
    bail,
    error::anyhow_lite::{Context, Result},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chacha20poly1305::{
    XChaCha20Poly1305, XNonce,
    aead::{Aead, KeyInit, Payload},
};
use sha2::{Digest, Sha256};
use std::path::Path;

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("the operating system random source failed");
    b
}

/// 256 bits of randomness, URL safe.
pub fn random_token() -> String {
    URL_SAFE_NO_PAD.encode(random_bytes::<32>())
}

pub fn sha256_hex(data: impl AsRef<[u8]>) -> String {
    hex::encode(Sha256::digest(data.as_ref()))
}

pub fn sha256_b64url(data: impl AsRef<[u8]>) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(data.as_ref()))
}

pub fn ct_eq(a: &str, b: &str) -> bool {
    use subtle::ConstantTimeEq;
    a.as_bytes().ct_eq(b.as_bytes()).into()
}

pub fn new_id() -> String {
    uuid::Uuid::now_v7().simple().to_string()
}

#[derive(Clone)]
pub struct MasterKey([u8; 32]);

impl MasterKey {
    pub const FILE: &'static str = "master.key";

    /// Loads the key from `HKMCP_MASTER_KEY` or the key file, creating the file on first run.
    /// If a database exists but its key is gone, this fails instead of silently making a new key.
    pub fn load(data_dir: &Path, db_exists: bool) -> Result<Self> {
        if let Ok(v) = std::env::var("HKMCP_MASTER_KEY")
            && !v.trim().is_empty()
        {
            return Self::from_hex(&v).context("HKMCP_MASTER_KEY");
        }
        let path = data_dir.join(Self::FILE);
        match std::fs::read_to_string(&path) {
            Ok(s) => Self::from_hex(&s).context(path.display()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if db_exists {
                    bail!("{} is missing but the database exists. Restore the key file or set HKMCP_MASTER_KEY", path.display());
                }
                let key = Self(random_bytes());
                write_private(&path, key.to_hex().as_bytes())?;
                Ok(key)
            }
            Err(e) => Err(e).context(path.display()),
        }
    }

    pub fn from_hex(s: &str) -> Result<Self> {
        let raw = hex::decode(s.trim()).context("the master key must be 64 hex characters")?;
        match <[u8; 32]>::try_from(raw) {
            Ok(b) => Ok(Self(b)),
            Err(_) => bail!("the master key must be 64 hex characters"),
        }
    }
    pub fn to_hex(&self) -> String {
        hex::encode(self.0)
    }

    /// `context` binds the ciphertext to its place, so a value cannot be moved to another row.
    pub fn seal(&self, context: &str, plain: &[u8]) -> Result<Vec<u8>> {
        let nonce = random_bytes::<24>();
        let cipher = XChaCha20Poly1305::new(&self.0.into());
        let ct = cipher
            .encrypt(&XNonce::from(nonce), Payload { msg: plain, aad: context.as_bytes() })
            .map_err(|_| crate::error::anyhow_lite::Error::msg("encryption failed"))?;
        let mut out = Vec::with_capacity(25 + ct.len());
        out.push(1);
        out.extend_from_slice(&nonce);
        out.extend(ct);
        Ok(out)
    }

    pub fn open(&self, context: &str, sealed: &[u8]) -> Result<Vec<u8>> {
        if sealed.len() < 25 || sealed[0] != 1 {
            bail!("unknown secret format");
        }
        let nonce: [u8; 24] = sealed[1..25].try_into().expect("length checked");
        XChaCha20Poly1305::new(&self.0.into())
            .decrypt(&XNonce::from(nonce), Payload { msg: &sealed[25..], aad: context.as_bytes() })
            .map_err(|_| crate::error::anyhow_lite::Error::msg("a stored secret cannot be decrypted with this master key"))
    }

    /// A separate key for local scheduled backups.
    pub fn derive_hex(&self, info: &str) -> String {
        let mut out = [0u8; 32];
        hkdf::Hkdf::<Sha256>::new(None, &self.0).expand(info.as_bytes(), &mut out).expect("32 bytes is a valid HKDF length");
        hex::encode(out)
    }
}

/// Writes a file only the owner can read. The file is created with its final mode.
pub fn write_private(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("tmp-write");
    let _ = std::fs::remove_file(&tmp);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&tmp).context(tmp.display())?;
    f.write_all(data)?;
    f.sync_all()?;
    std::fs::rename(&tmp, path).context(path.display())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_is_bound_to_context() {
        let k = MasterKey(random_bytes());
        let s = k.seal("server:a", b"token").unwrap();
        assert_eq!(k.open("server:a", &s).unwrap(), b"token");
        assert!(k.open("server:b", &s).is_err());
        assert!(MasterKey(random_bytes()).open("server:a", &s).is_err());
    }

    #[test]
    fn missing_key_with_database_fails() {
        let d = tempfile::tempdir().unwrap();
        assert!(MasterKey::load(d.path(), true).is_err());
        let a = MasterKey::load(d.path(), false).unwrap().to_hex();
        assert_eq!(a, MasterKey::load(d.path(), true).unwrap().to_hex());
    }
}
