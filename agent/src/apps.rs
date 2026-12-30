//! Starts and ends programs, the way the Start menu does. No command line is ever put together for a shell.
use crate::{
    shared::{Fail, Res, fail},
    win::{self, wide},
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, ERROR_CANCELLED, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND},
        System::{
            Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoTaskMemFree, CoUninitialize, IBindCtx},
            Threading::GetProcessId,
        },
        UI::{Shell::*, WindowsAndMessaging::SW_SHOWNORMAL},
    },
    core::PCWSTR,
};

/// Puts an argument in quotes the way programs take them apart again.
fn quote(a: &str) -> String {
    if !a.is_empty() && !a.contains([' ', '\t', '"', '\n']) {
        return a.into();
    }
    let mut s = String::from('"');
    let mut slashes = 0;
    for c in a.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                s.extend(std::iter::repeat_n('\\', slashes * 2 + 1));
                s.push('"');
                slashes = 0;
                continue;
            }
            c => {
                s.extend(std::iter::repeat_n('\\', slashes));
                slashes = 0;
                s.push(c);
                continue;
            }
        }
    }
    s.extend(std::iter::repeat_n('\\', slashes * 2));
    s.push('"');
    s
}

/// Starts a file. Returns the process, if Windows made one for it.
fn start(file: &str, args: &str) -> windows::core::Result<u32> {
    let (f, a) = (wide(file), wide(args));
    let mut i = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
        lpFile: PCWSTR(f.as_ptr()),
        lpParameters: PCWSTR(a.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe {
        ShellExecuteExW(&mut i)?;
        if i.hProcess.is_invalid() {
            return Ok(0);
        }
        let p = GetProcessId(i.hProcess);
        let _ = CloseHandle(i.hProcess);
        Ok(p)
    }
}

/// Programs of the Start menu, by the name that people see: name and id.
fn menu() -> windows::core::Result<Vec<(String, String)>> {
    unsafe {
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
        let all: IEnumShellItems = folder.BindToHandler(None::<&IBindCtx>, &BHID_EnumItems)?;
        let mut v = vec![];
        loop {
            let mut one = [None];
            if all.Next(&mut one, None).is_err() {
                break;
            }
            let Some(i) = one[0].take() else { break };
            let text = |kind| {
                let p = i.GetDisplayName(kind).ok()?;
                let s = p.to_string().ok();
                CoTaskMemFree(Some(p.0.cast()));
                s
            };
            if let (Some(n), Some(id)) = (text(SIGDN_NORMALDISPLAY), text(SIGDN_PARENTRELATIVEPARSING)) {
                v.push((n, id));
            }
        }
        Ok(v)
    }
}

pub struct Started {
    pub pid: u32,
    /// File name of the program, when it is known before its window is there.
    pub exe: Option<String>,
}

fn launch(name: &str, args: &[String]) -> Res<Started> {
    let name = name.trim().trim_matches('"');
    if name.is_empty() || name.chars().any(char::is_control) {
        return fail("invalid_request", "name is empty");
    }
    if name.contains("://") || (name.contains(':') && !name.get(1..3).is_some_and(|x| x == ":\\") && !name.to_lowercase().starts_with("ms-settings:")) {
        return fail("not_allowed", "name is the name of a program. Use browser_open for addresses.");
    }
    if name.starts_with(r"\\") {
        return fail("not_allowed", "Programs from other computers are not started.");
    }
    let settings = name.to_lowercase().starts_with("ms-settings:");
    let exe = if settings { "systemsettings.exe".into() } else { win::exe_name(name) };
    let args = args.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ");
    let refused = win::permitted(&exe);
    // The list of allowed programs has file names. The name of an entry of the Start menu may be another one, so its
    // window decides then. A blocked name is refused at once.
    let listed = !crate::shared::SHARED.policy.load().allowed_apps.is_empty();
    if let Err(e) = &refused
        && !(listed && e.message.contains("is not one of"))
    {
        return Err(e.clone());
    }
    if refused.is_ok() {
        match start(name, &args) {
            Ok(pid) => return Ok(Started { pid, exe: Some(exe) }),
            Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => return fail("elevated", "The program asks for administrator rights, and nobody agreed."),
            Err(e) if ![ERROR_FILE_NOT_FOUND.to_hresult(), ERROR_PATH_NOT_FOUND.to_hresult()].contains(&e.code()) => return Err(e.into()),
            Err(_) => {}
        }
    }
    let n = name.to_lowercase();
    let n = n.strip_suffix(".exe").unwrap_or(&n);
    let all = menu()?;
    let found = all.iter().find(|a| a.0.to_lowercase() == n).or_else(|| all.iter().filter(|a| a.0.to_lowercase().contains(n)).min_by_key(|a| a.0.len()));
    let Some((shown, id)) = found else {
        return match refused {
            Err(e) => Err(e),
            Ok(()) => fail("not_found", format!("There is no program \"{name}\" on this computer.")),
        };
    };
    let known = win::base(id);
    if known.ends_with(".exe") || known.contains('.') && !known.contains('!') && known.rsplit('.').next().is_some_and(|e| e.len() == 3) {
        win::permitted(&known)?;
    }
    if id.to_lowercase().contains("windowsterminal") {
        win::permitted("windowsterminal.exe")?;
    }
    let pid = start(&format!(r"shell:AppsFolder\{id}"), &args)
        .map_err(|e| Fail { code: "failed", message: format!("{shown} could not be started: {}", e.message()) })?;
    Ok(Started { pid, exe: known.ends_with(".exe").then_some(known) })
}

/// The shell wants a thread of its own kind.
pub fn open(name: &str, args: &[String]) -> Res<Started> {
    std::thread::scope(|s| {
        s.spawn(|| unsafe {
            let ok = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).is_ok();
            let r = launch(name, args);
            if ok {
                CoUninitialize();
            }
            r
        })
        .join()
        .unwrap_or_else(|_| fail("failed", "The program could not be started."))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_stay_one_argument() {
        assert_eq!(quote("a"), "a");
        assert_eq!(quote(""), "\"\"");
        assert_eq!(quote(r"C:\a b\"), r#""C:\a b\\""#);
        assert_eq!(quote(r#"say "hi""#), r#""say \"hi\"""#);
    }

    #[test]
    fn shells_are_refused() {
        for n in ["cmd", "powershell.exe", r"C:\Windows\System32\cmd.exe", "x.bat", "https://x.example", r"\\other\x.exe", "wt"] {
            assert!(launch(n, &[]).is_err(), "{n}");
        }
    }
}
