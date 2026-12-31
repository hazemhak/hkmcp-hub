//! A name and a password in the form in which Windows takes them, as Microsoft's sample for sign-in add-ons makes it.
use crate::store::wide;
use windows::{
    Win32::{
        Foundation::{E_OUTOFMEMORY, HANDLE, LUID},
        Security::{
            Authentication::Identity::{
                KERB_INTERACTIVE_LOGON, KERB_INTERACTIVE_UNLOCK_LOGON, KerbInteractiveLogon, KerbWorkstationUnlockLogon, LSA_STRING, LSA_UNICODE_STRING,
                LsaConnectUntrusted, LsaDeregisterLogonProcess, LsaLookupAuthenticationPackage,
            },
            Credentials::{CRED_PACK_ID_PROVIDER_CREDENTIALS, CRED_PACK_PROTECTED_CREDENTIALS, CredPackAuthenticationBufferW},
        },
        System::Com::CoTaskMemAlloc,
    },
    core::{PCWSTR, PSTR, PWSTR, Result},
};

/// Memory that Windows frees, and its size.
type Packed = (*mut u8, u32);

fn memory(n: usize) -> Result<*mut u8> {
    let p = unsafe { CoTaskMemAlloc(n) }.cast::<u8>();
    if p.is_null() { Err(E_OUTOFMEMORY.into()) } else { Ok(p) }
}

/// An account of this computer or of a domain, as `COMPUTER\person`.
pub fn local(account: &str, password: &[u16], unlock: bool) -> Result<Packed> {
    let (domain, user) = account.split_once('\\').unwrap_or((".", account));
    let (domain, user): (Vec<u16>, Vec<u16>) = (domain.encode_utf16().collect(), user.encode_utf16().collect());
    const HEAD: usize = size_of::<KERB_INTERACTIVE_UNLOCK_LOGON>();
    let size = HEAD + 2 * (domain.len() + user.len() + password.len());
    let to = memory(size)?;
    let mut at = HEAD;
    // Texts lie behind the structure, and the pointers in it count from its start.
    let mut put = |s: &[u16]| {
        let n = (s.len() * 2) as u16;
        unsafe { std::ptr::copy_nonoverlapping(s.as_ptr().cast::<u8>(), to.add(at), usize::from(n)) };
        let u = LSA_UNICODE_STRING { Length: n, MaximumLength: n, Buffer: PWSTR(at as *mut u16) };
        at += usize::from(n);
        u
    };
    let logon = KERB_INTERACTIVE_UNLOCK_LOGON {
        Logon: KERB_INTERACTIVE_LOGON {
            MessageType: if unlock { KerbWorkstationUnlockLogon } else { KerbInteractiveLogon },
            LogonDomainName: put(&domain),
            UserName: put(&user),
            Password: put(password),
        },
        LogonId: LUID::default(),
    };
    unsafe { to.cast::<KERB_INTERACTIVE_UNLOCK_LOGON>().write_unaligned(logon) };
    Ok((to, size as u32))
}

/// An account that somebody else keeps, such as Microsoft.
pub fn online(name: &str, password: &[u16]) -> Result<Packed> {
    let name = wide(name);
    let mut password: Vec<u16> = password.iter().copied().chain([0]).collect();
    let flags = CRED_PACK_PROTECTED_CREDENTIALS | CRED_PACK_ID_PROVIDER_CREDENTIALS;
    let mut n = 0;
    let r = unsafe {
        let (u, p) = (PCWSTR(name.as_ptr()), PCWSTR(password.as_ptr()));
        // The first call only says how much memory it takes.
        let _ = CredPackAuthenticationBufferW(flags, u, p, None, &mut n);
        memory(n as usize).and_then(|to| {
            CredPackAuthenticationBufferW(flags, u, p, Some(to), &mut n)
                .map(|()| (to, n))
                .inspect_err(|_| windows::Win32::System::Com::CoTaskMemFree(Some(to.cast())))
        })
    };
    crate::store::wipe(&mut password);
    r
}

/// The number of Windows' package that picks the right way to sign in.
pub fn negotiate() -> Result<u32> {
    let mut name = *b"Negotiate";
    let s = LSA_STRING { Length: name.len() as u16, MaximumLength: name.len() as u16, Buffer: PSTR(name.as_mut_ptr()) };
    unsafe {
        let mut lsa = HANDLE::default();
        LsaConnectUntrusted(&mut lsa).ok()?;
        let mut n = 0;
        let r = LsaLookupAuthenticationPackage(lsa, &s, &mut n).ok();
        let _ = LsaDeregisterLogonProcess(lsa);
        r.map(|()| n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_accounts_are_packed_with_offsets() {
        let (p, n) = local(r"PC\Ada", &"pässword".encode_utf16().collect::<Vec<_>>(), true).unwrap();
        let b = unsafe { std::slice::from_raw_parts(p, n as usize) };
        let l = unsafe { p.cast::<KERB_INTERACTIVE_UNLOCK_LOGON>().read_unaligned() }.Logon;
        let text = |u: LSA_UNICODE_STRING| {
            let at = u.Buffer.0 as usize;
            let u: Vec<u16> = b[at..at + usize::from(u.Length)].as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
            String::from_utf16(&u).unwrap()
        };
        assert_eq!((text(l.LogonDomainName), text(l.UserName), text(l.Password)), ("PC".into(), "Ada".into(), "pässword".into()));
        assert!(negotiate().unwrap() < 100);
    }
}
