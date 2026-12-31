//! Loads the add-on as Windows' sign-in screen does, brings it a signed request as the agent does, and ends with an error
//! when it does not offer to sign in. Nobody is signed in. For test computers only: it writes an entry with the
//! password in HKCUA_PASSWORD for the person who runs it, needs administrator rights for that, and removes it.
//!   host <hkcua_unlock.dll> <SID of the person>
#![allow(non_snake_case)]
#[cfg(windows)]
#[path = "../src/store.rs"]
#[allow(dead_code)]
mod store;
#[cfg(windows)]
fn main() -> windows::core::Result<()> {
    use ed25519_dalek::{Signer, SigningKey};
    use hkcua_protocol::unlock::{ACCEPTED, HELLO, NONCE, pipe, text};
    use std::{
        ffi::c_void,
        io::{Read, Write},
    };
    use windows::{
        Win32::{
            System::{
                Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, IClassFactory},
                LibraryLoader::{GetProcAddress, LoadLibraryW},
                RemoteDesktop::ProcessIdToSessionId,
                Threading::GetCurrentProcessId,
            },
            UI::Shell::*,
        },
        core::{GUID, HRESULT, HSTRING, Interface, implement, s},
    };
    #[implement(ICredentialProviderEvents)]
    struct Events;
    impl ICredentialProviderEvents_Impl for Events_Impl {
        fn CredentialsChanged(&self, context: usize) -> windows::core::Result<()> {
            println!("CredentialsChanged({context})");
            Ok(())
        }
    }
    type Get = unsafe extern "system" fn(*const GUID, *const GUID, *mut *mut c_void) -> HRESULT;
    let sid = std::env::args().nth(2).expect("the SID");
    let key = SigningKey::from_bytes(&[7; 32]);
    let entry = store::Entry {
        sid: sid.clone(),
        computer: "host".into(),
        key: key.verifying_key().to_bytes().iter().map(|b| format!("{b:02x}")).collect(),
        account: format!(r"{}\{}", std::env::var("COMPUTERNAME").unwrap(), std::env::var("USERNAME").unwrap()),
        agent: std::env::current_exe().unwrap().display().to_string(),
        refused: false,
    };
    assert!(store::read(&sid).is_none(), "remote unlock is set up here");
    store::write(&entry, &std::env::var("HKCUA_PASSWORD").expect("HKCUA_PASSWORD").encode_utf16().collect::<Vec<_>>())?;
    let agent = std::thread::spawn(move || {
        let mut session = 0;
        unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) }.unwrap();
        let mut tries = 0;
        let mut f = loop {
            match std::fs::File::options().read(true).write(true).open(pipe(session)) {
                Ok(f) => break f,
                Err(e) if tries > 50 => panic!("the pipe: {e}"),
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(100)),
            }
            tries += 1;
        };
        let mut nonce = [0; NONCE];
        f.write_all(&[HELLO]).unwrap();
        f.read_exact(&mut nonce).unwrap();
        f.write_all(&key.sign(&text("host", &nonce)).to_bytes()).unwrap();
        let mut end = [0; 5];
        f.read_exact(&mut end).unwrap();
        end[0]
    });
    let mut offered = false;
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let dll = LoadLibraryW(&HSTRING::from(std::env::args().nth(1).expect("the add-on")))?;
        let get: Get = std::mem::transmute(GetProcAddress(dll, s!("DllGetClassObject")).expect("the export"));
        let class = GUID::from_u128(0x5b1d6d0c_7f0e_4a53_9c5e_2f6a1e0b7d43);
        let mut f = std::ptr::null_mut();
        get(&class, &IClassFactory::IID, &mut f).ok()?;
        let p: ICredentialProvider = IClassFactory::from_raw(f).CreateInstance(None)?;
        println!("users: {:?}", p.cast::<ICredentialProviderSetUserArray>().is_ok());
        println!("scenario: {:?}", p.SetUsageScenario(CPUS_UNLOCK_WORKSTATION, 0));
        let e: ICredentialProviderEvents = Events.into();
        println!("advise: {:?}", p.Advise(&e, 7));
        for _ in 0..80 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            let (mut n, mut d, mut a) = (0, 0, Default::default());
            p.GetCredentialCount(&mut n, &mut d, &mut a)?;
            if n > 0 {
                println!("credentials: {n}, at once: {a:?}");
                let c = p.GetCredentialAt(0)?;
                let (mut r, mut out) = Default::default();
                let g = c.GetSerialization(&mut r, &mut out, std::ptr::null_mut(), std::ptr::null_mut());
                println!("serialization: {g:?} {r:?} {} bytes", out.cbSerialization);
                offered = g.is_ok() && out.cbSerialization > 0;
                let _ = c.ReportResult(
                    windows::Win32::Foundation::NTSTATUS(0),
                    windows::Win32::Foundation::NTSTATUS(0),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                );
                break;
            }
        }
        p.UnAdvise()?;
    }
    store::remove(&sid)?;
    assert!(offered && agent.join().unwrap() == ACCEPTED);
    println!("ok");
    Ok(())
}
#[cfg(not(windows))]
fn main() {}
