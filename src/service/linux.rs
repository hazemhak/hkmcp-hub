use crate::{
    bail,
    error::anyhow_lite::{Context, Result},
};
use std::{path::Path, process::Command};

const UNIT: &str = include_str!("../../packaging/hkmcp-hub.service");
const UPDATE_UNIT: &str = include_str!("../../packaging/hkmcp-hub-update.service");
const UPDATE_PATH: &str = include_str!("../../packaging/hkmcp-hub-update.path");
const UPDATE_NAME: &str = "hkmcp-hub-update.path";
const ACCESS_UNIT: &str = include_str!("../../packaging/hkmcp-hub-access.service");
const ACCESS_SOCKET: &str = include_str!("../../packaging/hkmcp-hub-access.socket");
const ACCESS_NAME: &str = "hkmcp-hub-access.socket";
const UNIT_DIR: &str = "/etc/systemd/system";
const UNIT_PATH: &str = "/etc/systemd/system/hkmcp-hub.service";
const PACKAGED_UNIT: &str = "/usr/lib/systemd/system/hkmcp-hub.service";
const BIN: &str = "/usr/local/bin/hkmcp-hub";
const NAME: &str = "hkmcp-hub.service";
pub const DATA_DIR: &str = "/var/lib/hkmcp-hub";

fn run(program: &str, args: &[&str]) -> Result<()> {
    let st = Command::new(program).args(args).status().context(program)?;
    if !st.success() {
        bail!("{program} {} failed ({st})", args.join(" "));
    }
    Ok(())
}
fn capture(args: &[&str]) -> Option<String> {
    let o = Command::new("systemctl").args(args).output().ok()?;
    Some(String::from_utf8_lossy(&o.stdout).trim().to_string())
}
fn need_root() -> Result<()> {
    if unsafe { libc::geteuid() } != 0 {
        bail!("run this command with sudo");
    }
    Ok(())
}
fn need_systemd() -> Result<()> {
    if !Path::new("/run/systemd/system").exists() {
        bail!("this machine does not run systemd. Start the hub with \"hkmcp-hub run\" or use Docker");
    }
    Ok(())
}

pub fn installed() -> bool {
    Path::new(UNIT_PATH).exists() || Path::new(PACKAGED_UNIT).exists()
}

pub fn install() -> Result<()> {
    need_root()?;
    need_systemd()?;
    if Path::new(PACKAGED_UNIT).exists() {
        // Installed from the .deb package, which owns the program and the unit.
        run("systemctl", &["enable", "--now", NAME])?;
        return finish();
    }
    let exe = std::env::current_exe()?.canonicalize()?;
    if exe != Path::new(BIN) {
        let tmp = format!("{BIN}.new");
        std::fs::copy(&exe, &tmp).context("copying the program")?;
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
        std::fs::rename(&tmp, BIN)?;
    }
    if !Command::new("getent").args(["passwd", "hkmcp"]).output().is_ok_and(|o| o.status.success()) {
        run("useradd", &["--system", "--user-group", "--home-dir", DATA_DIR, "--shell", "/usr/sbin/nologin", "hkmcp"])?;
    }
    std::fs::write(UNIT_PATH, UNIT.replace("/usr/bin/hkmcp-hub", BIN))?;
    std::fs::write(format!("{UNIT_DIR}/hkmcp-hub-update.service"), UPDATE_UNIT.replace("/usr/bin/hkmcp-hub", BIN))?;
    std::fs::write(format!("{UNIT_DIR}/{UPDATE_NAME}"), UPDATE_PATH)?;
    std::fs::write(format!("{UNIT_DIR}/hkmcp-hub-access.service"), ACCESS_UNIT.replace("/usr/bin/hkmcp-hub", BIN))?;
    std::fs::write(format!("{UNIT_DIR}/{ACCESS_NAME}"), ACCESS_SOCKET)?;
    run("systemctl", &["daemon-reload"])?;
    run("systemctl", &["enable", NAME])?;
    run("systemctl", &["restart", NAME])?;
    finish()
}

fn finish() -> Result<()> {
    println!("HKMCP Hub is installed and starts with the machine.");
    let token = Path::new(DATA_DIR).join(crate::app::SETUP_TOKEN_FILE);
    for _ in 0..40 {
        if let Ok(t) = std::fs::read_to_string(&token) {
            let host = crate::net::tls::local_ip().map_or("localhost".into(), |i| i.to_string());
            println!("\nFinish setup in your browser:\n  http://{host}:8030/setup?token={}\n", t.trim());
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    println!("See its state with: hkmcp-hub status");
    Ok(())
}

pub fn uninstall(purge: bool) -> Result<()> {
    need_root()?;
    if Path::new(PACKAGED_UNIT).exists() {
        bail!("installed from a package. Remove it with: sudo apt {} hkmcp-hub", if purge { "purge" } else { "remove" });
    }
    if Path::new(UNIT_PATH).exists() {
        let _ = run("systemctl", &["disable", "--now", NAME]);
        let _ = run("systemctl", &["stop", UPDATE_NAME, ACCESS_NAME, "hkmcp-hub-access.service"]);
        // The tunnel made in the dashboard leads to the hub. Tailscale itself stays as it is.
        let tunnel = format!("{UNIT_DIR}/{}", crate::access::TUNNEL_UNIT);
        if Path::new(&tunnel).exists() {
            let _ = run("systemctl", &["disable", "--now", crate::access::TUNNEL_UNIT]);
            if purge {
                let _ = std::fs::remove_file(&tunnel);
                let _ = std::fs::remove_file("/etc/hkmcp-hub-tunnel.token");
            }
        }
        std::fs::remove_file(UNIT_PATH)?;
        for f in ["hkmcp-hub-update.service", UPDATE_NAME, "hkmcp-hub-access.service", ACCESS_NAME] {
            let _ = std::fs::remove_file(format!("{UNIT_DIR}/{f}"));
        }
        let _ = run("systemctl", &["daemon-reload"]);
    }
    for f in [BIN.to_string(), "/usr/local/bin/hkmcp-hub.old".into()] {
        let _ = std::fs::remove_file(f);
    }
    if purge {
        let _ = std::fs::remove_dir_all(DATA_DIR);
        let _ = std::fs::remove_file("/etc/hkmcp-hub.env");
        let _ = run("userdel", &["hkmcp"]);
        println!("HKMCP Hub and all of its data were removed.");
    } else {
        println!("HKMCP Hub was removed. Its data is still in {DATA_DIR}.");
    }
    Ok(())
}

pub fn control(action: &str) -> Result<()> {
    need_systemd()?;
    if !installed() {
        bail!("the service is not installed. Run: sudo hkmcp-hub install");
    }
    if matches!(action, "start" | "restart") {
        // After many failed starts systemd refuses another one until this is cleared.
        let _ = capture(&["reset-failed", NAME]);
    }
    run("systemctl", &[action, NAME])
}

/// systemd gave up starting the hub.
pub fn failed() -> bool {
    capture(&["is-active", NAME]).is_some_and(|s| s == "failed")
}

/// systemd waits for update requests from the hub.
pub fn update_helper_active() -> bool {
    installed() && capture(&["is-active", UPDATE_NAME]).is_some_and(|s| s == "active")
}

pub fn status() -> Result<String> {
    if !installed() {
        return Ok("not installed".into());
    }
    Ok(format!("{} ({})", capture(&["is-active", NAME]).unwrap_or_default(), capture(&["is-enabled", NAME]).unwrap_or_default()))
}

pub fn autostart() -> Option<bool> {
    if !installed() || !Path::new("/run/systemd/system").exists() {
        return None;
    }
    Some(capture(&["is-enabled", NAME])?.starts_with("enabled"))
}

pub fn set_autostart(on: bool) -> Result<()> {
    let action = if on { "enable" } else { "disable" };
    if unsafe { libc::geteuid() } != 0 {
        // The service user may not change systemd, and giving it that right would be worse.
        bail!("run this on the server: sudo systemctl {action} hkmcp-hub");
    }
    control(action)
}
