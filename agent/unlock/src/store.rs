//! What an administrator of this computer set up, in the registry. The agent writes it with administrator rights, the
//! add-on for the sign-in screen reads it. The password lies in a key of its own that only Windows itself and
//! administrators can open, and is encrypted for this computer.
use windows::{
    Win32::{
        Foundation::{ERROR_SUCCESS, HLOCAL, LocalFree, WIN32_ERROR},
        Security::{
            Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1},
            Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_LOCAL_MACHINE, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData},
            PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES,
        },
        System::Registry::*,
    },
    core::{PCWSTR, PWSTR, Result},
};

/// The id of the add-on, for Windows.
#[allow(dead_code)]
pub const CLSID: windows::core::GUID = windows::core::GUID::from_u128(0x5b1d6d0c_7f0e_4a53_9c5e_2f6a1e0b7d43);
#[allow(dead_code)]
pub const CLSID_TEXT: &str = "{5B1D6D0C-7F0E-4A53-9C5E-2F6A1E0B7D43}";
pub const ROOT: &str = r"SOFTWARE\HKCUA\Unlock";

/// One person of this computer who can be signed in from one hub.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Entry {
    pub sid: String,
    /// The id that the hub gave this computer, and the public key it signs with.
    pub computer: String,
    pub key: String,
    /// `COMPUTER\person`
    pub account: String,
    /// The agent's program. When it is gone, the password is deleted.
    pub agent: String,
    /// Windows refused the password.
    pub refused: bool,
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn done(e: WIN32_ERROR) -> Result<()> {
    if e == ERROR_SUCCESS { Ok(()) } else { Err(e.into()) }
}

pub struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        let _ = unsafe { RegCloseKey(self.0) };
    }
}
impl Key {
    pub fn open(path: &str, write: bool) -> Result<Self> {
        let mut k = HKEY::default();
        let access = if write { KEY_READ | KEY_WRITE } else { KEY_READ };
        done(unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, PCWSTR(wide(path).as_ptr()), None, access, &mut k) })?;
        Ok(Self(k))
    }
    /// `rights` are those of a new key, in Windows' own notation. The ones of the key above it when missing.
    #[allow(dead_code)]
    pub fn create(path: &str, rights: Option<&str>) -> Result<Self> {
        let mut k = HKEY::default();
        let sd = rights.map(Rights::new).transpose()?;
        let a = sd.as_ref().map(Rights::attributes);
        done(unsafe {
            RegCreateKeyExW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(wide(path).as_ptr()),
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_READ | KEY_WRITE,
                a.as_ref().map(|a| &raw const *a),
                &mut k,
                None,
            )
        })?;
        Ok(Self(k))
    }
    pub fn text(&self, name: &str) -> Option<String> {
        let b = self.raw(name, RRF_RT_REG_SZ)?;
        let u: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).take_while(|c| *c != 0).collect();
        Some(String::from_utf16_lossy(&u))
    }
    pub fn bytes(&self, name: &str) -> Option<Vec<u8>> {
        self.raw(name, RRF_RT_REG_BINARY)
    }
    fn raw(&self, name: &str, kind: REG_ROUTINE_FLAGS) -> Option<Vec<u8>> {
        let name = wide(name);
        let mut n = 0;
        unsafe {
            done(RegGetValueW(self.0, None, PCWSTR(name.as_ptr()), kind, None, None, Some(&mut n))).ok()?;
            let mut b = vec![0; n as usize];
            done(RegGetValueW(self.0, None, PCWSTR(name.as_ptr()), kind, None, Some(b.as_mut_ptr().cast()), Some(&mut n))).ok()?;
            b.truncate(n as usize);
            Some(b)
        }
    }
    /// An empty name is the key's own value.
    #[allow(dead_code)]
    pub fn set(&self, name: &str, v: &str) -> Result<()> {
        let b: Vec<u8> = wide(v).iter().flat_map(|c| c.to_le_bytes()).collect();
        self.put(name, REG_SZ, &b)
    }
    pub fn put(&self, name: &str, kind: REG_VALUE_TYPE, b: &[u8]) -> Result<()> {
        done(unsafe { RegSetValueExW(self.0, PCWSTR(wide(name).as_ptr()), None, kind, Some(b)) })
    }
    fn below(&self) -> Vec<String> {
        let mut all = vec![];
        for i in 0..100 {
            let mut b = [0u16; 256];
            let mut n = b.len() as u32;
            if unsafe { RegEnumKeyExW(self.0, i, Some(PWSTR(b.as_mut_ptr())), &mut n, None, None, None, None) } != ERROR_SUCCESS {
                break;
            }
            all.push(String::from_utf16_lossy(&b[..n as usize]));
        }
        all
    }
}
pub fn delete(path: &str) -> Result<()> {
    let e = unsafe { RegDeleteTreeW(HKEY_LOCAL_MACHINE, PCWSTR(wide(path).as_ptr())) };
    if e == windows::Win32::Foundation::ERROR_FILE_NOT_FOUND { Ok(()) } else { done(e) }
}

/// Rights in Windows' own notation (SDDL), ready to be used.
pub struct Rights(PSECURITY_DESCRIPTOR);
impl Rights {
    pub fn new(sddl: &str) -> Result<Self> {
        let mut p = PSECURITY_DESCRIPTOR::default();
        unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(PCWSTR(wide(sddl).as_ptr()), SDDL_REVISION_1, &mut p, None)? };
        Ok(Self(p))
    }
    pub fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: self.0.0, bInheritHandle: false.into() }
    }
}
impl Drop for Rights {
    fn drop(&mut self) {
        unsafe { LocalFree(Some(HLOCAL(self.0.0))) };
    }
}

fn place(sid: &str) -> String {
    format!(r"{ROOT}\{sid}")
}
fn secret(sid: &str) -> String {
    format!(r"{ROOT}\{sid}\Secret")
}

pub fn read(sid: &str) -> Option<Entry> {
    let k = Key::open(&place(sid), false).ok()?;
    Some(Entry {
        sid: sid.into(),
        computer: k.text("Computer")?,
        key: k.text("HubKey")?,
        account: k.text("Account")?,
        agent: k.text("Agent")?,
        refused: k.text("Refused").is_some(),
    })
}
pub fn all() -> Vec<Entry> {
    Key::open(ROOT, false).map(|k| k.below()).unwrap_or_default().iter().filter_map(|s| read(s)).collect()
}

/// Stores a person's password. Needs administrator rights.
#[allow(dead_code)]
pub fn write(e: &Entry, password: &[u16]) -> Result<()> {
    delete(&place(&e.sid))?;
    let r = (|| {
        let mut plain: Vec<u8> = password.iter().flat_map(|c| c.to_le_bytes()).collect();
        let sealed = seal(&plain, &bound(e), true);
        wipe(&mut plain);
        let sealed = sealed?;
        let k = Key::create(&place(&e.sid), None)?;
        k.set("Computer", &e.computer)?;
        k.set("Account", &e.account)?;
        k.set("Agent", &e.agent)?;
        // Windows itself and administrators, nobody else, and nothing from the key above.
        Key::create(&secret(&e.sid), Some("D:P(A;;KA;;;SY)(A;;KA;;;BA)"))?.put("Password", REG_BINARY, &sealed)?;
        // The last one, because without it the entry does not count.
        k.set("HubKey", &e.key)
    })();
    if r.is_err() {
        let _ = delete(&place(&e.sid));
    }
    r
}
#[allow(dead_code)]
pub fn password(e: &Entry) -> Option<Vec<u16>> {
    let sealed = Key::open(&secret(&e.sid), false).ok()?.bytes("Password")?;
    let mut b = seal(&sealed, &bound(e), false).ok()?;
    let u = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
    wipe(&mut b);
    Some(u)
}
pub fn remove(sid: &str) -> Result<()> {
    delete(&place(sid))
}
/// Windows did not accept the password. It is not tried again, because that could lock the account.
#[allow(dead_code)]
pub fn refuse(sid: &str) {
    if let Ok(k) = Key::open(&place(sid), true) {
        let _ = k.set("Refused", "1");
    }
    let _ = delete(&secret(sid));
}

pub fn wipe<T: Copy + Default>(b: &mut [T]) {
    for x in b {
        unsafe { std::ptr::write_volatile(x, T::default()) };
    }
}

/// The entry is part of what is encrypted, so a password cannot be moved to another one.
fn bound(e: &Entry) -> String {
    format!("HKCUA unlock\0{}\0{}\0{}", e.sid, e.computer, e.key)
}
/// Encrypts or decrypts for this computer, and for one purpose.
pub fn seal(data: &[u8], bind: &str, protect: bool) -> Result<Vec<u8>> {
    let blob = |b: &[u8]| CRYPT_INTEGER_BLOB { cbData: b.len() as u32, pbData: b.as_ptr().cast_mut() };
    let (input, bind) = (blob(data), blob(bind.as_bytes()));
    let mut out = CRYPT_INTEGER_BLOB::default();
    let flags = CRYPTPROTECT_UI_FORBIDDEN | CRYPTPROTECT_LOCAL_MACHINE;
    let r = unsafe {
        if protect {
            CryptProtectData(&input, None, Some(&bind), None, None, flags, &mut out)
        } else {
            CryptUnprotectData(&input, None, Some(&bind), None, None, flags, &mut out)
        }
    };
    r?;
    unsafe {
        let b = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
        let v = b.to_vec();
        wipe(b);
        LocalFree(Some(HLOCAL(out.pbData.cast())));
        Ok(v)
    }
}
