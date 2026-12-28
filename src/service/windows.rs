use crate::{
    bail,
    error::anyhow_lite::{Context, Error, Result},
};
use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
use windows_service::{
    define_windows_service,
    service::*,
    service_control_handler::{self, ServiceControlHandlerResult},
    service_dispatcher,
    service_manager::{ServiceManager, ServiceManagerAccess},
};

const NAME: &str = "HKMCPHub";
/// A virtual account with no rights beyond its own folder.
const ACCOUNT: &str = r"NT SERVICE\HKMCPHub";

pub fn data_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("ProgramData").unwrap_or_else(|| r"C:\ProgramData".into())).join("HKMCP-Hub")
}

fn open(access: ServiceAccess) -> Result<Service> {
    let m = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT).map_err(explain)?;
    m.open_service(NAME, access).map_err(explain)
}
fn explain(e: windows_service::Error) -> Error {
    if let windows_service::Error::Winapi(io) = &e {
        return match io.raw_os_error() {
            Some(5) => Error::msg("run this in a terminal opened with \"Run as administrator\""),
            Some(1060) => Error::msg("the service is not installed. Run: hkmcp-hub install"),
            Some(1056) => Error::msg("the service is already running"),
            Some(1062) => Error::msg("the service is not running"),
            _ => Error::msg(io.to_string()),
        };
    }
    Error::from(e)
}

pub fn installed() -> bool {
    open(ServiceAccess::QUERY_STATUS).is_ok()
}

pub fn install() -> Result<()> {
    let m = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE).map_err(explain)?;
    let exe = std::env::current_exe()?;
    let folder = PathBuf::from(std::env::var_os("ProgramFiles").unwrap_or_else(|| r"C:\Program Files".into())).join("HKMCP Hub");
    let target = folder.join("hkmcp-hub.exe");
    let all = ServiceAccess::QUERY_STATUS | ServiceAccess::START | ServiceAccess::STOP | ServiceAccess::CHANGE_CONFIG | ServiceAccess::QUERY_CONFIG;
    let existing = m.open_service(NAME, all).ok();
    if exe != target {
        if let Some(s) = &existing {
            stop_and_wait(s)?;
        }
        std::fs::create_dir_all(&folder)?;
        std::fs::copy(&exe, &target).context("copying the program")?;
    }
    let data = data_dir();
    std::fs::create_dir_all(&data)?;
    let info = ServiceInfo {
        name: NAME.into(),
        display_name: "HKMCP Hub".into(),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: target,
        launch_arguments: vec!["run".into(), "--service".into(), "--data-dir".into(), data.clone().into()],
        dependencies: vec![],
        account_name: Some(ACCOUNT.into()),
        account_password: None,
    };
    let s = match existing {
        Some(s) => {
            s.change_config(&info).map_err(explain)?;
            s
        }
        None => m.create_service(&info, all).map_err(explain)?,
    };
    s.set_description("MCP gateway and management platform")?;
    let restart = |secs| ServiceAction { action_type: ServiceActionType::Restart, delay: Duration::from_secs(secs) };
    s.update_failure_actions(ServiceFailureActions {
        reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(3600)),
        reboot_msg: None,
        command: None,
        actions: Some(vec![restart(2), restart(5), restart(30)]),
    })?;
    // A planned restart exits with an error code so that Windows starts the service again.
    s.set_failure_actions_on_non_crash_failures(true)?;
    // Only SYSTEM, administrators and the service itself may read credentials.
    let st = Command::new("icacls")
        .arg(&data)
        .args(["/inheritance:r", "/grant:r", "*S-1-5-18:(OI)(CI)F", "*S-1-5-32-544:(OI)(CI)F", &format!("{ACCOUNT}:(OI)(CI)F"), "/Q"])
        .status()?;
    if !st.success() {
        bail!("cannot set permissions on {}", data.display());
    }
    s.start::<&OsStr>(&[]).or_else(|e| match &e {
        windows_service::Error::Winapi(io) if io.raw_os_error() == Some(1056) => Ok(()),
        _ => Err(explain(e)),
    })?;
    println!("HKMCP Hub is installed and starts with Windows.");
    for _ in 0..60 {
        if let Ok(t) = std::fs::read_to_string(data.join(crate::app::SETUP_TOKEN_FILE)) {
            println!("\nFinish setup in your browser:\n  http://localhost:8030/setup?token={}\n", t.trim());
            break;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Ok(())
}

fn stop_and_wait(s: &Service) -> Result<()> {
    if s.query_status()?.current_state == ServiceState::Stopped {
        return Ok(());
    }
    let _ = s.stop();
    for _ in 0..120 {
        if s.query_status()?.current_state == ServiceState::Stopped {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    bail!("the service did not stop in 30 seconds")
}

pub fn uninstall(purge: bool) -> Result<()> {
    let s = open(ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::DELETE)?;
    stop_and_wait(&s)?;
    s.delete().map_err(explain)?;
    if purge {
        std::fs::remove_dir_all(data_dir()).context("removing data")?;
        println!("The service and all of its data were removed.");
    } else {
        println!("The service was removed. Its data is still in {}.", data_dir().display());
    }
    println!("You can now delete the program folder: {}", std::env::current_exe()?.parent().map(|p| p.display().to_string()).unwrap_or_default());
    Ok(())
}

pub fn control(action: &str) -> Result<()> {
    let s = open(ServiceAccess::QUERY_STATUS | ServiceAccess::START | ServiceAccess::STOP)?;
    if matches!(action, "stop" | "restart") {
        stop_and_wait(&s)?;
    }
    if matches!(action, "start" | "restart") {
        s.start::<&OsStr>(&[]).map_err(explain)?;
    }
    Ok(())
}

pub fn status() -> Result<String> {
    let Ok(s) = open(ServiceAccess::QUERY_STATUS | ServiceAccess::QUERY_CONFIG) else { return Ok("not installed".into()) };
    let start = if s.query_config()?.start_type == ServiceStartType::AutoStart { "enabled" } else { "disabled" };
    Ok(format!("{:?} ({start})", s.query_status()?.current_state).to_lowercase())
}

pub fn autostart() -> Option<bool> {
    let s = open(ServiceAccess::QUERY_CONFIG).ok()?;
    Some(s.query_config().ok()?.start_type == ServiceStartType::AutoStart)
}

pub fn set_autostart(on: bool) -> Result<()> {
    let st = Command::new("sc.exe").args(["config", NAME, "start=", if on { "auto" } else { "demand" }]).status()?;
    if !st.success() {
        bail!("run this on the server, in an administrator terminal: sc.exe config {NAME} start= {}", if on { "auto" } else { "demand" });
    }
    Ok(())
}

pub fn own_data_dir(_dir: &Path) {}

define_windows_service!(ffi_main, service_main);
static ENTRY: std::sync::OnceLock<fn(tokio_util::sync::CancellationToken) -> bool> = std::sync::OnceLock::new();

/// Hands the process to the Windows service manager. `entry` runs the hub and returns true when
/// it wants to be started again.
pub fn dispatch(entry: fn(tokio_util::sync::CancellationToken) -> bool) -> Result<()> {
    let _ = ENTRY.set(entry);
    service_dispatcher::start(NAME, ffi_main).context("start this with \"hkmcp-hub start\"; --service is for Windows itself")
}

fn service_main(_args: Vec<OsString>) {
    let stop = tokio_util::sync::CancellationToken::new();
    let token = stop.clone();
    let Ok(handle) = service_control_handler::register(NAME, move |c| match c {
        ServiceControl::Stop | ServiceControl::Shutdown | ServiceControl::Preshutdown => {
            token.cancel();
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    }) else {
        return;
    };
    let set = |state, accept, code| {
        let _ = handle.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: state,
            controls_accepted: accept,
            exit_code: ServiceExitCode::Win32(code),
            checkpoint: 0,
            wait_hint: Duration::from_secs(30),
            process_id: None,
        });
    };
    set(ServiceState::Running, ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN, 0);
    let again = ENTRY.get().is_some_and(|f| f(stop));
    set(ServiceState::Stopped, ServiceControlAccept::empty(), u32::from(again));
}
