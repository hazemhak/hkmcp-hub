//! Signs a person in again when the hub of this computer asks for it. Windows loads this into its sign-in screen, next to
//! its own ways to sign in, and calls it a credential provider.
//!
//! It is careful, because a mistake here could disturb signing in to Windows:
//! - It shows nothing and offers nothing until the hub has signed a request. The other ways to sign in are never touched.
//! - Nothing in it may panic. Every call from Windows that does more than a few words is caught.
//! - One request is one attempt. When Windows refuses the password it is deleted, so an account is never locked by it.
//! - Windows does not load it in safe mode.
#![cfg(windows)]
#![allow(non_snake_case)]
mod ask;
mod pack;
mod store;

use ask::{Asked, Said};
use std::{
    ffi::c_void,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Mutex, MutexGuard,
        mpsc::{Receiver, Sender, channel},
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_FAIL, E_INVALIDARG, E_NOTIMPL, E_POINTER, HANDLE, NTSTATUS, S_FALSE, S_OK},
        Graphics::Gdi::HBITMAP,
        Storage::EnhancedStorage::PKEY_Identity_QualifiedUserName,
        System::{
            Com::{CoTaskMemAlloc, CoTaskMemFree, IClassFactory, IClassFactory_Impl},
            Threading::{CreateEventW, SetEvent},
        },
        UI::{
            Input::KeyboardAndMouse::{INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VK_SPACE},
            Shell::*,
        },
    },
    core::{BOOL, GUID, HRESULT, IUnknown, Interface, PCWSTR, PWSTR, Ref, Result, implement, w},
};

/// Runs `f` so that no error of its own can reach Windows.
fn safe<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| Err(E_FAIL.into()))
}

/// A person as Windows' sign-in screen describes them.
#[derive(Clone)]
struct Person {
    sid: String,
    provider: GUID,
    name: String,
}

/// Interfaces of the sign-in screen. It expects calls to them from other threads: Microsoft's own sample does the same.
struct Screen(ICredentialProviderEvents, usize);
unsafe impl Send for Screen {}

#[derive(Default)]
struct Inner {
    scenario: CREDENTIAL_PROVIDER_USAGE_SCENARIO,
    screen: Option<Screen>,
    people: Vec<Person>,
    /// A signed request that has not been used, and until when it counts.
    ready: Option<(store::Entry, Instant, Sender<Said>)>,
    /// The one that Windows works on.
    used: Option<(store::Entry, Sender<Said>)>,
}
#[derive(Default)]
struct State(Mutex<Inner>);
impl State {
    fn get(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn waiting(&self) -> bool {
        self.get().ready.as_ref().is_some_and(|r| r.1 > Instant::now())
    }
}
impl Asked for State {
    fn begin(&self, e: store::Entry) -> Option<Receiver<Said>> {
        let (tx, rx) = channel();
        let screen = {
            let mut i = self.get();
            i.ready = Some((e, Instant::now() + Duration::from_secs(15), tx));
            i.screen.as_ref().map(|s| (s.0.clone(), s.1))
        };
        // Not while the state is held, because the sign-in screen may call back at once.
        let told = screen.is_some_and(|(events, context)| unsafe { events.CredentialsChanged(context) }.is_ok());
        if !told {
            // Nobody waits for this request any more, so it must not be used later.
            self.get().ready = None;
        }
        told.then_some(rx)
    }
    fn knock(&self) {
        if !self.waiting() {
            return;
        }
        let key = |up| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_SPACE, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() } },
        };
        unsafe { SendInput(&[key(false), key(true)], size_of::<INPUT>() as i32) };
        std::thread::sleep(Duration::from_secs(1));
        let screen = self.get().screen.as_ref().map(|s| (s.0.clone(), s.1));
        if let Some((events, context)) = screen.filter(|_| self.waiting()) {
            let _ = unsafe { events.CredentialsChanged(context) };
        }
    }
}

/// The thread that listens to the agent. Ends when it is dropped.
struct Listener {
    stop: HANDLE,
    thread: Option<std::thread::JoinHandle<()>>,
}
unsafe impl Send for Listener {}
impl Listener {
    fn start(state: Arc<State>) -> Option<Self> {
        let stop = unsafe { CreateEventW(None, true, false, None) }.ok()?;
        let s = stop.0 as usize;
        let thread = std::thread::Builder::new()
            .name("hkcua-unlock".into())
            .spawn(move || {
                let _ = catch_unwind(AssertUnwindSafe(|| ask::listen(&*state, HANDLE(s as *mut c_void))));
            })
            .ok();
        Some(Self { stop, thread })
    }
}
impl Drop for Listener {
    fn drop(&mut self) {
        unsafe {
            let _ = SetEvent(self.stop);
            // The thread may be in a call to the sign-in screen, which may wait for this one. So this does not wait for it,
            // and leaves the event open for it. This library stays loaded until the sign-in screen ends.
            drop(self.thread.take());
        }
    }
}

#[implement(ICredentialProvider, ICredentialProviderSetUserArray)]
struct Provider {
    state: Arc<State>,
    listener: Mutex<Option<Listener>>,
}
impl ICredentialProvider_Impl for Provider_Impl {
    fn SetUsageScenario(&self, scenario: CREDENTIAL_PROVIDER_USAGE_SCENARIO, _: u32) -> Result<()> {
        safe(|| {
            // Only the sign-in screen. Not prompts of programs, and not changing a password.
            if scenario != CPUS_LOGON && scenario != CPUS_UNLOCK_WORKSTATION {
                return Err(E_NOTIMPL.into());
            }
            for e in store::all() {
                // The agent was removed without this, so nobody would ask any more.
                if !std::path::Path::new(&e.agent).exists() {
                    let _ = store::remove(&e.sid);
                }
            }
            if store::all().iter().all(|e| e.refused) {
                return Err(E_NOTIMPL.into());
            }
            self.state.get().scenario = scenario;
            Ok(())
        })
    }
    fn SetSerialization(&self, _: *const CREDENTIAL_PROVIDER_CREDENTIAL_SERIALIZATION) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Advise(&self, events: Ref<ICredentialProviderEvents>, context: usize) -> Result<()> {
        safe(|| {
            self.state.get().screen = Some(Screen(events.ok()?.clone(), context));
            *self.listener.lock().unwrap_or_else(|e| e.into_inner()) = Listener::start(self.state.clone());
            Ok(())
        })
    }
    fn UnAdvise(&self) -> Result<()> {
        safe(|| {
            self.listener.lock().unwrap_or_else(|e| e.into_inner()).take();
            let old = {
                let mut i = self.state.get();
                i.ready = None;
                i.screen.take()
            };
            drop(old);
            Ok(())
        })
    }
    fn GetFieldDescriptorCount(&self) -> Result<u32> {
        Ok(1)
    }
    fn GetFieldDescriptorAt(&self, index: u32) -> Result<*mut CREDENTIAL_PROVIDER_FIELD_DESCRIPTOR> {
        if index != 0 {
            return Err(E_INVALIDARG.into());
        }
        unsafe {
            let label = SHStrDupW(w!("HKMCP Hub"))?;
            let p = CoTaskMemAlloc(size_of::<CREDENTIAL_PROVIDER_FIELD_DESCRIPTOR>()).cast::<CREDENTIAL_PROVIDER_FIELD_DESCRIPTOR>();
            if p.is_null() {
                CoTaskMemFree(Some(label.0.cast()));
                return Err(windows::Win32::Foundation::E_OUTOFMEMORY.into());
            }
            p.write(CREDENTIAL_PROVIDER_FIELD_DESCRIPTOR { dwFieldID: 0, cpft: CPFT_SMALL_TEXT, pszLabel: label, guidFieldType: GUID::zeroed() });
            Ok(p)
        }
    }
    fn GetCredentialCount(&self, count: *mut u32, default: *mut u32, at_once: *mut BOOL) -> Result<()> {
        if count.is_null() || default.is_null() || at_once.is_null() {
            return Err(E_POINTER.into());
        }
        safe(|| {
            let there = self.state.waiting();
            unsafe {
                *count = u32::from(there);
                *default = if there { 0 } else { CREDENTIAL_PROVIDER_NO_DEFAULT };
                *at_once = there.into();
            }
            Ok(())
        })
    }
    fn GetCredentialAt(&self, index: u32) -> Result<ICredentialProviderCredential> {
        safe(|| {
            let i = self.state.get();
            let Some((e, ..)) = i.ready.as_ref().filter(|_| index == 0) else { return Err(E_INVALIDARG.into()) };
            let c: ICredentialProviderCredential2 = Credential { state: self.state.clone(), sid: e.sid.clone() }.into();
            c.cast()
        })
    }
}
impl ICredentialProviderSetUserArray_Impl for Provider_Impl {
    fn SetUserArray(&self, users: Ref<ICredentialProviderUserArray>) -> Result<()> {
        safe(|| {
            let users = users.ok()?;
            let mut people = vec![];
            unsafe {
                for i in 0..users.GetCount()? {
                    let u = users.GetAt(i)?;
                    let (Ok(sid), Ok(provider)) = (u.GetSid(), u.GetProviderID()) else { continue };
                    let name = u.GetStringValue(&PKEY_Identity_QualifiedUserName).map(taken).unwrap_or_default();
                    people.push(Person { sid: taken(sid), provider, name });
                }
            }
            self.state.get().people = people;
            Ok(())
        })
    }
}
/// Reads a text that Windows gave away, and frees it.
fn taken(p: PWSTR) -> String {
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0.cast()));
        s
    }
}

/// The person who is signed in. It exists only for the moment after a signed request.
#[implement(ICredentialProviderCredential2)]
struct Credential {
    state: Arc<State>,
    sid: String,
}
impl ICredentialProviderCredential_Impl for Credential_Impl {
    fn Advise(&self, _: Ref<ICredentialProviderCredentialEvents>) -> Result<()> {
        Ok(())
    }
    fn UnAdvise(&self) -> Result<()> {
        Ok(())
    }
    fn SetSelected(&self) -> Result<BOOL> {
        Ok(self.state.waiting().into())
    }
    fn SetDeselected(&self) -> Result<()> {
        Ok(())
    }
    fn GetFieldState(&self, field: u32, state: *mut CREDENTIAL_PROVIDER_FIELD_STATE, active: *mut CREDENTIAL_PROVIDER_FIELD_INTERACTIVE_STATE) -> Result<()> {
        if field != 0 || state.is_null() || active.is_null() {
            return Err(E_INVALIDARG.into());
        }
        unsafe {
            *state = CPFS_DISPLAY_IN_SELECTED_TILE;
            *active = CPFIS_NONE;
        }
        Ok(())
    }
    fn GetStringValue(&self, field: u32) -> Result<PWSTR> {
        if field == 0 { unsafe { SHStrDupW(w!("HKMCP Hub")) } } else { Err(E_INVALIDARG.into()) }
    }
    fn GetBitmapValue(&self, _: u32) -> Result<HBITMAP> {
        Err(E_NOTIMPL.into())
    }
    fn GetCheckboxValue(&self, _: u32, _: *mut BOOL, _: *mut PWSTR) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn GetSubmitButtonValue(&self, _: u32) -> Result<u32> {
        Err(E_NOTIMPL.into())
    }
    fn GetComboBoxValueCount(&self, _: u32, _: *mut u32, _: *mut u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn GetComboBoxValueAt(&self, _: u32, _: u32) -> Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }
    fn SetStringValue(&self, _: u32, _: &PCWSTR) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn SetCheckboxValue(&self, _: u32, _: BOOL) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn SetComboBoxSelectedValue(&self, _: u32, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn CommandLinkClicked(&self, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn GetSerialization(
        &self,
        response: *mut CREDENTIAL_PROVIDER_GET_SERIALIZATION_RESPONSE,
        out: *mut CREDENTIAL_PROVIDER_CREDENTIAL_SERIALIZATION,
        _: *mut PWSTR,
        _: *mut CREDENTIAL_PROVIDER_STATUS_ICON,
    ) -> Result<()> {
        if response.is_null() || out.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { *response = CPGSR_NO_CREDENTIAL_NOT_FINISHED };
        safe(|| {
            let (e, person, scenario) = {
                let mut i = self.state.get();
                // Used up here, whatever comes of it.
                let Some((e, until, tell)) = i.ready.take() else { return Err(E_FAIL.into()) };
                if until < Instant::now() || e.sid != self.sid {
                    return Err(E_FAIL.into());
                }
                i.used = Some((e.clone(), tell));
                (e, i.people.iter().find(|p| p.sid == self.sid).cloned(), i.scenario)
            };
            let mut password = store::password(&e).ok_or(E_FAIL)?;
            // Accounts of Microsoft and others are signed in through whoever keeps them.
            let r = match person.filter(|p| p.provider != Identity_LocalUserProvider && !p.name.is_empty()) {
                Some(p) => pack::online(&p.name, &password),
                None => pack::local(&e.account, &password, scenario == CPUS_UNLOCK_WORKSTATION),
            };
            store::wipe(&mut password);
            let (data, size) = r?;
            let package = pack::negotiate().inspect_err(|_| unsafe { CoTaskMemFree(Some(data.cast())) })?;
            unsafe {
                *out = CREDENTIAL_PROVIDER_CREDENTIAL_SERIALIZATION {
                    ulAuthenticationPackage: package,
                    clsidCredentialProvider: store::CLSID,
                    cbSerialization: size,
                    rgbSerialization: data,
                };
                *response = CPGSR_RETURN_CREDENTIAL_FINISHED;
            }
            Ok(())
        })
    }
    fn ReportResult(&self, status: NTSTATUS, sub: NTSTATUS, _: *mut PWSTR, _: *mut CREDENTIAL_PROVIDER_STATUS_ICON) -> Result<()> {
        safe(|| {
            if let Some((e, tell)) = self.state.get().used.take() {
                if ask::password_is_wrong(status, sub) {
                    store::refuse(&e.sid);
                }
                let _ = tell.send((status, sub));
            }
            Ok(())
        })
    }
}
impl ICredentialProviderCredential2_Impl for Credential_Impl {
    fn GetUserSid(&self) -> Result<PWSTR> {
        let s = store::wide(&self.sid);
        unsafe { SHStrDupW(PCWSTR(s.as_ptr())) }
    }
}

#[implement(IClassFactory)]
struct Factory;
impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(&self, outer: Ref<IUnknown>, id: *const GUID, out: *mut *mut c_void) -> Result<()> {
        if out.is_null() || id.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe { *out = std::ptr::null_mut() };
        if outer.is_some() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        safe(|| {
            let p: ICredentialProvider = Provider { state: Arc::default(), listener: Mutex::new(None) }.into();
            unsafe { p.query(id, out).ok() }
        })
    }
    fn LockServer(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
}

#[unsafe(no_mangle)]
unsafe extern "system" fn DllGetClassObject(class: *const GUID, id: *const GUID, out: *mut *mut c_void) -> HRESULT {
    if class.is_null() || id.is_null() || out.is_null() {
        return E_POINTER;
    }
    unsafe {
        *out = std::ptr::null_mut();
        if *class != store::CLSID {
            return CLASS_E_CLASSNOTAVAILABLE;
        }
        match safe(|| {
            let f: IClassFactory = Factory.into();
            f.query(id, out).ok()
        }) {
            Ok(()) => S_OK,
            Err(e) => e.code(),
        }
    }
}
/// It stays loaded until the sign-in screen ends, because its thread may still run.
#[unsafe(no_mangle)]
extern "system" fn DllCanUnloadNow() -> HRESULT {
    S_FALSE
}
