//! Facts about this computer and its user.
use crate::win::wide;
use hkcua_protocol::{Action, Info, Monitor, PROTOCOL};
use std::sync::{LazyLock, Mutex};
use windows::{
    Win32::{
        Foundation::{CloseHandle, FILETIME, HANDLE, LPARAM, RECT},
        Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW},
        Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
        System::{
            ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
            Registry::{
                HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_SZ, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
            },
            StationsAndDesktops::{CloseDesktop, DESKTOP_ACCESS_FLAGS, DESKTOP_CONTROL_FLAGS, GetUserObjectInformationW, OpenInputDesktop, UOI_NAME},
            SystemInformation::{GlobalMemoryStatusEx, IMAGE_FILE_MACHINE_ARM64, MEMORYSTATUSEX},
            Threading::{GetCurrentProcess, GetProcessTimes, GetSystemTimes, IsWow64Process2, OpenProcessToken},
        },
        UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
    },
    core::{BOOL, PCWSTR},
};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

fn var(n: &str) -> String {
    std::env::var(n).unwrap_or_default()
}
pub fn computer_name() -> String {
    Some(var("COMPUTERNAME")).filter(|n| !n.is_empty()).unwrap_or_else(|| "Windows computer".into())
}

pub fn registry(root: HKEY, key: &str, name: &str) -> Option<String> {
    let mut b = [0u16; 512];
    let mut n = size_of_val(&b) as u32;
    let r =
        unsafe { RegGetValueW(root, PCWSTR(wide(key).as_ptr()), PCWSTR(wide(name).as_ptr()), RRF_RT_REG_SZ, None, Some(b.as_mut_ptr().cast()), Some(&mut n)) };
    r.is_ok().then(|| String::from_utf16_lossy(&b[..(n as usize / 2).saturating_sub(1)]))
}
fn number(root: HKEY, key: &str, name: &str) -> Option<u32> {
    let mut v = 0u32;
    let mut n = 4u32;
    let r =
        unsafe { RegGetValueW(root, PCWSTR(wide(key).as_ptr()), PCWSTR(wide(name).as_ptr()), RRF_RT_REG_DWORD, None, Some((&raw mut v).cast()), Some(&mut n)) };
    r.is_ok().then_some(v)
}

/// Such as "Windows 11 Pro 24H2 (26100.2314)".
fn os() -> String {
    const K: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let get = |n| registry(HKEY_LOCAL_MACHINE, K, n).unwrap_or_default();
    let build = get("CurrentBuildNumber");
    let mut name = get("ProductName");
    // The registry still calls Windows 11 by its older name.
    if build.parse::<u32>().is_ok_and(|b| b >= 22000) {
        name = name.replace("Windows 10", "Windows 11");
    }
    format!("{name} {} ({build}.{})", get("DisplayVersion"), number(HKEY_LOCAL_MACHINE, K, "UBR").unwrap_or(0))
}

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub fn autostart() -> bool {
    registry(HKEY_CURRENT_USER, RUN, "HKCUA").is_some()
}
pub fn set_autostart(on: bool) -> bool {
    let (key, name) = (wide(RUN), wide("HKCUA"));
    unsafe {
        if !on {
            return RegDeleteKeyValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr())).is_ok();
        }
        let v = wide(&format!("\"{}\" --tray", std::env::current_exe().unwrap_or_default().display()));
        RegSetKeyValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr()), REG_SZ.0, Some(v.as_ptr().cast()), (v.len() * 2) as u32).is_ok()
    }
}

/// Whether a process runs with administrator rights. None when Windows does not say, which means that it has more
/// rights than this one.
pub fn elevated(process: HANDLE) -> Option<bool> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
        let mut e = TOKEN_ELEVATION::default();
        let mut n = 0;
        let r = GetTokenInformation(token, TokenElevation, Some((&raw mut e).cast()), size_of::<TOKEN_ELEVATION>() as u32, &mut n);
        let _ = CloseHandle(token);
        r.ok().map(|()| e.TokenIsElevated != 0)
    }
}
pub static ELEVATED: LazyLock<bool> = LazyLock::new(|| elevated(unsafe { GetCurrentProcess() }).unwrap_or(false));

/// The desktop is locked, or Windows shows a prompt that programs cannot reach.
pub fn locked() -> bool {
    crate::unlock::locked() || elsewhere()
}
/// Input goes to the desktop of the sign-in screen or of a prompt. While the picture of the locked screen is in front it
/// still goes to the person's own desktop, because Windows shows that picture there.
pub fn elsewhere() -> bool {
    unsafe {
        let Ok(d) = OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_ACCESS_FLAGS(1)) else { return true };
        let mut b = [0u16; 64];
        let mut n = 0;
        let r = GetUserObjectInformationW(HANDLE(d.0), UOI_NAME, Some(b.as_mut_ptr().cast()), size_of_val(&b) as u32, Some(&mut n));
        let _ = CloseDesktop(d);
        let name = String::from_utf16_lossy(&b[..(n as usize / 2).saturating_sub(1).min(b.len())]);
        r.is_ok() && !name.eq_ignore_ascii_case("default")
    }
}

pub fn handles() -> Vec<HMONITOR> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, p: LPARAM) -> BOOL {
        unsafe { (*(p.0 as *mut Vec<HMONITOR>)).push(m) };
        true.into()
    }
    let mut v: Vec<HMONITOR> = vec![];
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&raw mut v as isize));
    }
    // The primary one first, then as Windows lists them.
    v.sort_by_key(|m| !monitor(*m, 0).primary);
    v
}
pub fn monitor(m: HMONITOR, index: u32) -> Monitor {
    let mut i = MONITORINFOEXW::default();
    i.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let (mut dx, mut dy) = (96, 96);
    unsafe {
        let _ = GetMonitorInfoW(m, (&raw mut i).cast::<MONITORINFO>());
        let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
    }
    let r = i.monitorInfo.rcMonitor;
    let end = i.szDevice.iter().position(|c| *c == 0).unwrap_or(0);
    Monitor {
        index,
        name: String::from_utf16_lossy(&i.szDevice[..end]).trim_start_matches(r"\\.\").to_string(),
        x: r.left,
        y: r.top,
        width: (r.right - r.left) as u32,
        height: (r.bottom - r.top) as u32,
        scale: dx * 100 / 96,
        primary: i.monitorInfo.dwFlags & 1 != 0,
    }
}
pub fn monitors() -> Vec<Monitor> {
    handles().into_iter().enumerate().map(|(i, m)| monitor(m, i as u32)).collect()
}

/// Whether Windows itself is for ARM. `GetNativeSystemInfo` tells programs for x64 that it is not.
pub fn arm() -> bool {
    let (mut own, mut native) = Default::default();
    unsafe { IsWow64Process2(GetCurrentProcess(), &mut own, Some(&mut native)) }.is_ok() && native == IMAGE_FILE_MACHINE_ARM64
}
pub fn info() -> Info {
    let c = crate::shared::SHARED.config.load();
    Info {
        protocol: PROTOCOL,
        name: c.name.clone(),
        agent_version: VERSION.into(),
        os: os(),
        arch: if arm() { "ARM64 (the agent runs as x64)" } else { "x64" }.into(),
        user: var("USERNAME"),
        elevated: *ELEVATED,
        monitors: monitors(),
        permissions: c.permissions,
        features: Action::NAMES.iter().chain(&["lock"]).chain(crate::service::started_this().then_some(&"of_service")).map(|s| (*s).to_string()).collect(),
        hotkey: crate::ui::hotkey(),
        updates: crate::update::KEY.is_some(),
        unlock: crate::unlock::state(),
        service: false,
        accounts: vec![],
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Stats {
    pub cpu: f32,
    pub memory_used: u64,
    pub memory_total: u64,
    pub own_cpu: f32,
    pub own_memory: u64,
}
fn ticks(t: FILETIME) -> u64 {
    u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime)
}
/// Use of the processor since the last call that was at least a second ago, and of the memory now.
pub fn stats() -> Stats {
    static LAST: Mutex<([u64; 4], Stats)> = Mutex::new(([0; 4], Stats { cpu: 0.0, memory_used: 0, memory_total: 0, own_cpu: 0.0, own_memory: 0 }));
    let mut last = LAST.lock().unwrap();
    let (mut idle, mut kernel, mut user, mut x) = <(FILETIME, FILETIME, FILETIME, FILETIME)>::default();
    let (mut ok, mut ou) = <(FILETIME, FILETIME)>::default();
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    let mut p = PROCESS_MEMORY_COUNTERS::default();
    unsafe {
        let me = GetCurrentProcess();
        let _ = GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user));
        let _ = GetProcessTimes(me, &mut x, &mut x.clone(), &mut ok, &mut ou);
        let _ = GlobalMemoryStatusEx(&mut m);
        let _ = GetProcessMemoryInfo(me, &mut p, size_of::<PROCESS_MEMORY_COUNTERS>() as u32);
    }
    // The time of the kernel contains the idle time.
    let now = [ticks(idle), ticks(kernel) + ticks(user), ticks(ok) + ticks(ou), 0];
    let all = now[1].saturating_sub(last.0[1]);
    let cores = std::thread::available_parallelism().map_or(1, usize::from) as u64;
    let s = &mut last.1;
    s.memory_total = m.ullTotalPhys;
    s.memory_used = m.ullTotalPhys - m.ullAvailPhys;
    s.own_memory = p.WorkingSetSize as u64;
    if all >= 10_000_000 * cores {
        if last.0[1] != 0 {
            let part = |a: u64| (a as f64 * 1000.0 / all as f64).round() as f32 / 10.0;
            let (idle, own) = (now[0].saturating_sub(last.0[0]), now[2].saturating_sub(last.0[2]));
            last.1.cpu = part(all.saturating_sub(idle));
            last.1.own_cpu = part(own);
        }
        last.0 = now;
    }
    last.1
}
