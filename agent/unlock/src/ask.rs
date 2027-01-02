//! The pipe on which the agent brings signed requests. Only the people who set it up can open it, only from the session
//! whose sign-in screen this is or, on the computer's own screen, from one without a screen, and only with a signature of their hub does anything happen.
//! The agent's service, which is Windows itself, can ask for every account that was set up. It needs the same signature, for that account.
use crate::store::{self, Entry, Rights, wide};
use ed25519_dalek::{Signature, VerifyingKey};
use hkcua_protocol::unlock::{ACCEPTED, BAD_SIGNATURE, HELLO, HELLO_FOR, NONCE, NOT_NOW, REFUSED, SIGNATURE, pipe, text, text_for};
use std::{
    sync::mpsc::{Receiver, RecvTimeoutError},
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::{
            CloseHandle, E_ABORT, E_FAIL, ERROR_ACCOUNT_DISABLED, ERROR_ACCOUNT_RESTRICTION, ERROR_INVALID_PASSWORD, ERROR_IO_PENDING, ERROR_LOGON_FAILURE,
            ERROR_PASSWORD_EXPIRED, ERROR_PASSWORD_MUST_CHANGE, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, INVALID_HANDLE_VALUE, LocalFree, NTSTATUS, WAIT_OBJECT_0,
            WIN32_ERROR,
        },
        Security::{
            Authorization::ConvertSidToStringSidW,
            Credentials::{
                STATUS_ACCOUNT_DISABLED, STATUS_ACCOUNT_RESTRICTION, STATUS_LOGON_FAILURE, STATUS_PASSWORD_EXPIRED, STATUS_PASSWORD_MUST_CHANGE,
                STATUS_WRONG_PASSWORD,
            },
            Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom},
            GetTokenInformation, LOGON32_LOGON_INTERACTIVE, LOGON32_PROVIDER_DEFAULT, LogonUserW, RevertToSelf, TOKEN_QUERY, TOKEN_USER, TokenUser,
        },
        Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, FlushFileBuffers, PIPE_ACCESS_DUPLEX, ReadFile, WriteFile},
        System::{
            IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
            Pipes::{
                ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientSessionId, ImpersonateNamedPipeClient, PIPE_READMODE_BYTE,
                PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
            },
            RemoteDesktop::{ProcessIdToSessionId, WTSGetActiveConsoleSessionId},
            Threading::{CreateEventW, GetCurrentProcessId, GetCurrentThread, INFINITE, OpenThreadToken, WaitForMultipleObjects},
        },
    },
    core::{PCWSTR, PWSTR, Result},
};

/// What Windows said: a status, and one that says more.
pub type Said = (NTSTATUS, NTSTATUS);
/// Whoever signs people in.
pub trait Asked {
    /// Starts to sign this person in. Hears what Windows said.
    fn begin(&self, e: Entry) -> Option<Receiver<Said>>;
    /// Takes the picture in front of the sign-in screen away, when the request still waits behind it.
    fn knock(&self);
}

/// Trying the same password again would not help, and could lock the account.
pub fn password_is_wrong(status: NTSTATUS, sub: NTSTATUS) -> bool {
    [status, sub].iter().any(|s| {
        [STATUS_LOGON_FAILURE, STATUS_WRONG_PASSWORD, STATUS_ACCOUNT_RESTRICTION, STATUS_ACCOUNT_DISABLED, STATUS_PASSWORD_EXPIRED, STATUS_PASSWORD_MUST_CHANGE]
            .contains(s)
    })
}

/// The same, in the words of `LogonUserW`.
const WRONG: [WIN32_ERROR; 6] =
    [ERROR_LOGON_FAILURE, ERROR_INVALID_PASSWORD, ERROR_ACCOUNT_RESTRICTION, ERROR_ACCOUNT_DISABLED, ERROR_PASSWORD_EXPIRED, ERROR_PASSWORD_MUST_CHANGE];

/// Whether Windows accepts the stored password, as it did when it was set up.
fn right(e: &Entry) -> Result<()> {
    let mut password = store::password(e).ok_or(E_FAIL)?;
    password.push(0);
    let (domain, name) = e.account.split_once('\\').unwrap_or((".", &e.account));
    let (domain, name) = (wide(domain), wide(name));
    let mut token = HANDLE::default();
    let r = unsafe {
        LogonUserW(PCWSTR(name.as_ptr()), PCWSTR(domain.as_ptr()), PCWSTR(password.as_ptr()), LOGON32_LOGON_INTERACTIVE, LOGON32_PROVIDER_DEFAULT, &mut token)
    };
    store::wipe(&mut password);
    r?;
    drop(Handle(token));
    Ok(())
}

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// The server's end of the pipe. Every wait ends early when the add-on has to end.
struct Pipe {
    pipe: Handle,
    done: Handle,
    stop: HANDLE,
}
impl Pipe {
    fn wait(&self, limit: u32, start: impl FnOnce(*mut OVERLAPPED) -> Result<()>) -> Result<usize> {
        let mut o = OVERLAPPED { hEvent: self.done.0, ..Default::default() };
        let p = &raw mut o;
        match start(p) {
            Ok(()) => {}
            Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => return Ok(0),
            Err(e) if e.code() == ERROR_IO_PENDING.to_hresult() => {}
            Err(e) => return Err(e),
        }
        let mut n = 0;
        unsafe {
            if WaitForMultipleObjects(&[self.stop, self.done.0], false, limit).0 != WAIT_OBJECT_0.0 + 1 {
                // `o` and the memory it speaks of must not be used after this returns.
                let _ = CancelIoEx(self.pipe.0, Some(p));
                let _ = GetOverlappedResult(self.pipe.0, p, &mut n, true);
                return Err(E_ABORT.into());
            }
            GetOverlappedResult(self.pipe.0, p, &mut n, false)?;
        }
        Ok(n as usize)
    }
    fn read(&self, to: &mut [u8], limit: u32) -> Result<()> {
        let mut have = 0;
        while have < to.len() {
            let part = &mut to[have..];
            let n = self.wait(limit, |o| unsafe { ReadFile(self.pipe.0, Some(part), None, Some(o)) })?;
            if n == 0 {
                return Err(E_ABORT.into());
            }
            have += n;
        }
        Ok(())
    }
    fn write(&self, b: &[u8]) -> Result<()> {
        self.wait(5000, |o| unsafe { WriteFile(self.pipe.0, Some(b), None, Some(o)) }).map(|_| ())
    }
    /// The person at the other end, and whether they are signed in somewhere else than on this screen. Known by Windows,
    /// not by what the other end says.
    fn client(&self) -> Result<(String, bool)> {
        unsafe {
            let (mut theirs, mut ours) = (0, 0);
            GetNamedPipeClientSessionId(self.pipe.0, &mut theirs)?;
            ProcessIdToSessionId(GetCurrentProcessId(), &mut ours)?;
            // After Remote Desktop a person's programs run on without a screen. They may ask the computer's own one.
            let far = theirs != ours;
            if far && ours != WTSGetActiveConsoleSessionId() {
                return Err(E_ABORT.into());
            }
            ImpersonateNamedPipeClient(self.pipe.0)?;
            let mut token = HANDLE::default();
            let r = OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, true, &mut token);
            // As somebody else this thread must not go on.
            if RevertToSelf().is_err() {
                std::process::abort();
            }
            r?;
            let token = Handle(token);
            let mut b = [0u64; 32];
            let mut n = 0;
            GetTokenInformation(token.0, TokenUser, Some(b.as_mut_ptr().cast()), size_of_val(&b) as u32, &mut n)?;
            let mut s = PWSTR::null();
            ConvertSidToStringSidW((*b.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut s)?;
            let sid = s.to_string().unwrap_or_default();
            LocalFree(Some(HLOCAL(s.0.cast())));
            Ok((sid, far))
        }
    }
}

pub fn listen(asked: &impl Asked, stop: HANDLE) {
    let sids: Vec<String> = store::all().into_iter().filter(|e| !e.refused).map(|e| e.sid).collect();
    if sids.is_empty() {
        return;
    }
    let mut session = 0;
    if unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) }.is_err() {
        return;
    }
    // Reading and writing for those people, everything for Windows itself, nothing for others.
    let rights = format!("D:P(A;;GA;;;SY){}", sids.iter().map(|s| format!("(A;;GRGW;;;{s})")).collect::<String>());
    let Ok(rights) = Rights::new(&rights) else { return };
    let name = wide(&pipe(session));
    let a = rights.attributes();
    let make = || unsafe {
        let p = CreateNamedPipeW(
            PCWSTR(name.as_ptr()),
            // Another program that took this name first would make this fail.
            PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            256,
            256,
            0,
            Some(&a),
        );
        (p != INVALID_HANDLE_VALUE).then_some(Handle(p))
    };
    // The listener of the screen before this one may need a moment to end.
    let mut p = make();
    for _ in 0..50 {
        if p.is_some() || unsafe { WaitForMultipleObjects(&[stop], false, 100) } == WAIT_OBJECT_0 {
            break;
        }
        p = make();
    }
    let (Some(p), Ok(done)) = (p, unsafe { CreateEventW(None, true, false, None) }) else { return };
    let p = Pipe { pipe: p, done: Handle(done), stop };
    while unsafe { WaitForMultipleObjects(&[stop], false, 0) } != WAIT_OBJECT_0 {
        if p.wait(INFINITE, |o| unsafe { ConnectNamedPipe(p.pipe.0, Some(o)) }).is_ok() {
            let _ = serve(asked, &p);
        } else if unsafe { WaitForMultipleObjects(&[stop], false, 200) } == WAIT_OBJECT_0 {
            break;
        }
        let _ = unsafe { DisconnectNamedPipe(p.pipe.0) };
    }
}

/// Windows itself, as which the service runs.
const SYSTEM: &str = "S-1-5-18";

fn serve(asked: &impl Asked, p: &Pipe) -> Result<()> {
    let mut hello = [0];
    p.read(&mut hello, 5000)?;
    let (sid, far) = p.client()?;
    let end = |code: u8, status: NTSTATUS| {
        p.write(&[&[code][..], &status.0.to_le_bytes()].concat())?;
        unsafe { FlushFileBuffers(p.pipe.0) }
    };
    // Somebody else than the person at the other end, which only Windows itself may ask for.
    let other = hello[0] == HELLO_FOR && sid == SYSTEM;
    let e = if other {
        let mut n = [0];
        p.read(&mut n, 5000)?;
        let mut who = vec![0; usize::from(n[0])];
        p.read(&mut who, 5000)?;
        // Only names of entries that exist, so that no path can be made of it.
        store::all().into_iter().find(|e| e.sid.as_bytes() == who)
    } else {
        store::read(&sid).filter(|_| hello[0] == HELLO)
    };
    let e = e.filter(|e| !e.refused);
    let Some(e) = e else { return end(NOT_NOW, NTSTATUS(0)) };
    let mut nonce = [0; NONCE];
    unsafe { BCryptGenRandom(None, &mut nonce, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.ok()?;
    p.write(&nonce)?;
    let mut signature = [0; SIGNATURE];
    p.read(&mut signature, 20_000)?;
    let what = if other { text_for(&e.computer, &e.sid, &nonce) } else { text(&e.computer, &nonce) };
    if !signed(&e, &what, &signature) {
        // Slow, so that nobody can try many.
        std::thread::sleep(Duration::from_secs(1));
        return end(BAD_SIGNATURE, NTSTATUS(0));
    }
    // Tried here first. When Windows refuses it on the sign-in screen, that shows a message which waits for a person,
    // and nothing can sign in until then.
    if let Err(why) = right(&e) {
        if WRONG.iter().any(|w| w.to_hresult() == why.code()) {
            store::refuse(&e.sid);
        }
        return end(REFUSED, NTSTATUS(why.code().0));
    }
    let Some(news) = asked.begin(e) else { return end(NOT_NOW, NTSTATUS(1)) };
    let mut heard = news.recv_timeout(Duration::from_secs(if far { 2 } else { 20 }));
    // In its own session the agent does this.
    for _ in 0..6 {
        if !far || heard != Err(RecvTimeoutError::Timeout) {
            break;
        }
        asked.knock();
        heard = news.recv_timeout(Duration::from_secs(3));
    }
    match heard {
        Ok((s, sub)) if s.0 < 0 => end(REFUSED, if sub.0 < 0 { sub } else { s }),
        Ok(_) => end(ACCEPTED, NTSTATUS(0)),
        // The number says why, for whoever reads the message: the screen was just being built, or never took the request.
        Err(RecvTimeoutError::Disconnected) => end(NOT_NOW, NTSTATUS(2)),
        Err(RecvTimeoutError::Timeout) => end(NOT_NOW, NTSTATUS(3)),
    }
}

fn signed(e: &Entry, what: &[u8], signature: &[u8; SIGNATURE]) -> bool {
    let key: Option<[u8; 32]> = (e.key.len() == 64 && e.key.is_ascii())
        .then(|| (0..32).map(|i| u8::from_str_radix(&e.key[2 * i..2 * i + 2], 16)).collect::<std::result::Result<Vec<_>, _>>().ok()?.try_into().ok())
        .flatten();
    key.and_then(|k| VerifyingKey::from_bytes(&k).ok()).is_some_and(|k| k.verify_strict(what, &Signature::from_bytes(signature)).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    #[test]
    fn only_this_hub_for_this_computer_and_this_number() {
        let k = SigningKey::from_bytes(&[7; 32]);
        let key: String = k.verifying_key().to_bytes().iter().map(|b| format!("{b:02x}")).collect();
        let e = Entry { computer: "c1".into(), key, ..Entry::default() };
        let s = |k: &SigningKey, c: &str, n: &[u8]| k.sign(&text(c, n)).to_bytes();
        let (one, two) = (text("c1", &[1; 32]), text("c1", &[2; 32]));
        assert!(signed(&e, &one, &s(&k, "c1", &[1; 32])));
        assert!(!signed(&e, &two, &s(&k, "c1", &[1; 32])));
        assert!(!signed(&e, &one, &s(&k, "c2", &[1; 32])));
        assert!(!signed(&e, &one, &s(&SigningKey::from_bytes(&[8; 32]), "c1", &[1; 32])));
        assert!(!signed(&e, &text_for("c1", "S-1", &[1; 32]), &s(&k, "c1", &[1; 32])));
        assert!(!signed(&Entry { key: "zz".into(), ..e }, &one, &[0; 64]));
    }

    #[test]
    fn a_wrong_password_is_not_tried_again() {
        assert!(password_is_wrong(STATUS_LOGON_FAILURE, NTSTATUS(0)) && password_is_wrong(STATUS_ACCOUNT_RESTRICTION, STATUS_PASSWORD_EXPIRED));
        assert!(!password_is_wrong(windows::Win32::Foundation::STATUS_NO_LOGON_SERVERS, NTSTATUS(0)));
    }
}
