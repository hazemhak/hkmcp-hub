use crate::{
    bail,
    error::anyhow_lite::{Context, Result},
};
use std::{path::Path, process::Command, time::Duration};

const PLIST: &str = include_str!("../../packaging/hkmcp-hub.plist");
const PLIST_PATH: &str = "/Library/LaunchDaemons/hkmcp-hub.plist";
const TARGET: &str = "system/hkmcp-hub";
const BIN: &str = "/usr/local/bin/hkmcp-hub";
const USER: &str = "_hkmcp";
pub const DATA_DIR: &str = "/usr/local/var/hkmcp-hub";

fn run(program: &str, args: &[&str]) -> Result<()> {
    let o = Command::new(program).args(args).output().context(program)?;
    if !o.status.success() {
        bail!("{program} {} failed ({}) {}", args.join(" "), o.status, String::from_utf8_lossy(&o.stderr).trim());
    }
    Ok(())
}
fn capture(program: &str, args: &[&str]) -> Option<String> {
    let o = Command::new(program).args(args).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}
fn need_root() -> Result<()> {
    if unsafe { libc::geteuid() } != 0 {
        bail!("run this command with sudo");
    }
    Ok(())
}
fn loaded() -> bool {
    capture("launchctl", &["print", TARGET]).is_some()
}

pub fn installed() -> bool {
    Path::new(PLIST_PATH).exists()
}

/// Makes the hidden account that the service runs as.
fn create_user() -> Result<()> {
    let user = format!("/Users/{USER}");
    if capture("dscl", &[".", "-read", &user, "UniqueID"]).is_some() {
        return Ok(());
    }
    let used: Vec<u32> = [("/Users", "UniqueID"), ("/Groups", "PrimaryGroupID")]
        .iter()
        .filter_map(|(p, k)| capture("dscl", &[".", "-list", p, k]))
        .flat_map(|s| s.lines().filter_map(|l| l.split_whitespace().last()?.parse().ok()).collect::<Vec<_>>())
        .collect();
    // macOS hides accounts below 500 and keeps the lowest numbers for itself.
    let id = (300..500).rev().find(|i| !used.contains(i)).context("no free number for the service account")?.to_string();
    let group = format!("/Groups/{USER}");
    run("dscl", &[".", "-create", &group])?;
    run("dscl", &[".", "-create", &group, "PrimaryGroupID", &id])?;
    run("dscl", &[".", "-create", &user])?;
    for (k, v) in [
        ("PrimaryGroupID", id.as_str()),
        ("NFSHomeDirectory", DATA_DIR),
        ("UserShell", "/usr/bin/false"),
        ("RealName", "HKMCP Hub"),
        ("Password", "*"),
        ("IsHidden", "1"),
        // Last, because an account that has it counts as complete.
        ("UniqueID", id.as_str()),
    ] {
        run("dscl", &[".", "-create", &user, k, v])?;
    }
    Ok(())
}

pub fn install() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    need_root()?;
    let exe = std::env::current_exe()?.canonicalize()?;
    if exe != Path::new(BIN) {
        std::fs::create_dir_all("/usr/local/bin")?;
        let tmp = format!("{BIN}.new");
        std::fs::copy(&exe, &tmp).context("copying the program")?;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
        // A copy keeps the mark of a downloaded file, and macOS would not start it.
        let _ = run("xattr", &["-d", "com.apple.quarantine", &tmp]);
        std::fs::rename(&tmp, BIN)?;
    }
    create_user()?;
    std::fs::create_dir_all(DATA_DIR)?;
    run("chown", &[&format!("{USER}:{USER}"), DATA_DIR])?;
    std::fs::set_permissions(DATA_DIR, std::fs::Permissions::from_mode(0o700))?;
    unload()?;
    std::fs::write(PLIST_PATH, PLIST)?;
    std::fs::set_permissions(PLIST_PATH, std::fs::Permissions::from_mode(0o644))?;
    run("launchctl", &["enable", TARGET])?;
    load()?;
    println!("HKMCP Hub is installed and starts with the machine.");
    let token = Path::new(DATA_DIR).join(crate::app::SETUP_TOKEN_FILE);
    for _ in 0..40 {
        if let Ok(t) = std::fs::read_to_string(&token) {
            let host = crate::net::tls::local_ip().map_or("localhost".into(), |i| i.to_string());
            println!("\nFinish setup in your browser:\n  http://{host}:8030/setup?token={}\n", t.trim());
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    println!("See its state with: hkmcp-hub status");
    Ok(())
}

pub fn uninstall(purge: bool) -> Result<()> {
    need_root()?;
    unload()?;
    for f in [PLIST_PATH, BIN, "/usr/local/bin/hkmcp-hub.old"] {
        let _ = std::fs::remove_file(f);
    }
    if purge {
        let _ = std::fs::remove_dir_all(DATA_DIR);
        let _ = run("dscl", &[".", "-delete", &format!("/Users/{USER}")]);
        let _ = run("dscl", &[".", "-delete", &format!("/Groups/{USER}")]);
        println!("HKMCP Hub and all of its data were removed.");
    } else {
        println!("HKMCP Hub was removed. Its data is still in {DATA_DIR}.");
    }
    Ok(())
}

fn load() -> Result<()> {
    run("launchctl", &["bootstrap", "system", PLIST_PATH])
}
/// Stops the service and waits until launchd has let go of it.
fn unload() -> Result<()> {
    if !loaded() {
        return Ok(());
    }
    // It can answer with an error while the hub is still closing its connections.
    let r = run("launchctl", &["bootout", TARGET]);
    for _ in 0..160 {
        if !loaded() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    r.and_then(|()| bail!("the service did not stop"))
}

/// After "stop" the service is unloaded, because launchd would start it again. It comes back with the machine.
pub fn control(action: &str) -> Result<()> {
    if !installed() {
        bail!("the service is not installed. Run: sudo hkmcp-hub install");
    }
    need_root()?;
    match action {
        "stop" => unload(),
        "start" if loaded() => Ok(()),
        "start" => load(),
        "restart" => {
            unload()?;
            load()
        }
        _ => bail!("unknown action {action}"),
    }
}

pub fn status() -> Result<String> {
    if !installed() {
        return Ok("not installed".into());
    }
    let state = capture("launchctl", &["print", TARGET]).and_then(|s| s.lines().find_map(|l| l.trim().strip_prefix("state = ").map(String::from)));
    Ok(state.unwrap_or_else(|| "stopped".into()))
}

/// Changing this needs administrator rights, which the hub does not have.
pub fn autostart() -> Option<bool> {
    None
}
pub fn set_autostart(_on: bool) -> Result<()> {
    bail!("the service always starts with the machine. To remove it: sudo hkmcp-hub uninstall")
}
