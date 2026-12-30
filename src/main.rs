use clap::{Parser, Subcommand};
use hkmcp_hub::{
    app::{Hub, Seed},
    backup, bail,
    crypto::MasterKey,
    db,
    error::anyhow_lite::{Context, Error, Result},
    logs::LogHub,
    net::health,
    service,
    settings::Settings,
    update,
};
use std::{
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};

// Faster than the system allocator with many requests at once, and small when idle.
#[global_allocator]
static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[derive(Parser)]
#[command(name = "hkmcp-hub", version, about = "HKMCP Hub: MCP gateway and management platform")]
struct Cli {
    /// Folder for the database, keys, logs and backups
    #[arg(long, global = true, env = "HKMCP_DATA_DIR")]
    data_dir: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the hub in this terminal
    Run {
        /// Address to listen on. Only used the first time; change it in the dashboard later
        #[arg(long, env = "HKMCP_BIND")]
        bind: Option<String>,
        /// Port to listen on. Only used the first time; change it in the dashboard later
        #[arg(long, env = "HKMCP_PORT")]
        port: Option<u16>,
        #[arg(long, hide = true)]
        service: bool,
    },
    /// Install as a system service that starts with the machine
    Install,
    /// Remove the system service
    Uninstall {
        /// Also delete the database, keys, logs and backups
        #[arg(long)]
        purge: bool,
    },
    /// Start the service
    Start,
    /// Stop the service
    Stop,
    /// Restart the service
    Restart,
    /// Show whether the service runs and answers
    Status,
    /// Open the dashboard in the browser
    Open,
    /// Check for a signed update and install it
    Update {
        /// Only report whether an update exists
        #[arg(long)]
        check: bool,
        /// Install what the hub asked for. Used by the update service
        #[arg(long, hide = true)]
        requested: bool,
        /// Put back the database copy from before a migration since this time. Used by the update service
        #[arg(long, hide = true)]
        undo_database: Option<i64>,
    },
    /// Write an encrypted backup
    Backup {
        /// Copy the backup to this file as well
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Read the passphrase from this file. Needed to restore on another machine
        #[arg(long)]
        passphrase_file: Option<PathBuf>,
    },
    /// Restore a backup, then restart the service
    Restore {
        file: PathBuf,
        #[arg(long)]
        passphrase_file: Option<PathBuf>,
        /// Only check the backup and show what it holds
        #[arg(long)]
        check: bool,
    },
    /// Put the address, ports and HTTPS settings back to their defaults
    ResetNetwork,
    /// Set a new password for a user and turn off their two-factor sign-in
    ResetPassword { username: String },
    /// The part of Secure Access that needs system rights. Started by systemd
    #[command(hide = true)]
    AccessHelper,
    /// Exit successfully when the hub answers. Used by Docker
    Healthcheck,
}

fn default_data_dir() -> PathBuf {
    #[cfg(windows)]
    return service::data_dir();
    #[cfg(not(windows))]
    {
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        if unsafe { libc::geteuid() } == 0 || std::env::var("USER").is_ok_and(|u| u.trim_start_matches('_') == "hkmcp") || service::installed() {
            return service::DATA_DIR.into();
        }
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .unwrap_or_else(|| ".".into())
            .join("hkmcp-hub")
    }
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    let cores = std::thread::available_parallelism().map_or(2, usize::from);
    Ok(tokio::runtime::Builder::new_multi_thread().worker_threads(cores.clamp(2, 8)).enable_all().build()?)
}

enum Outcome {
    Stopped,
    Restart,
}

/// Runs until `stop` fires, a signal arrives, or a restart is requested.
async fn serve(data_dir: &Path, seed: Seed, stop: tokio_util::sync::CancellationToken) -> Result<Outcome> {
    let logs = LogHub::new();
    hkmcp_hub::logs::init(logs.clone(), "info");
    let hub = Hub::open(data_dir, logs, seed).await?;
    let token = hub.stop.clone();
    tokio::spawn(async move {
        tokio::select! {
            () = stop.cancelled() => {}
            () = signal() => {}
        }
        token.cancel();
        // A second signal ends the program without waiting.
        signal().await;
        std::process::exit(130);
    });
    Ok(if hub.run().await? { Outcome::Restart } else { Outcome::Stopped })
}

async fn signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let (Ok(mut term), Ok(mut int)) = (signal(SignalKind::terminate()), signal(SignalKind::interrupt())) else {
            return std::future::pending().await;
        };
        tokio::select! { _ = term.recv() => {}, _ = int.recv() => {} }
    }
    #[cfg(windows)]
    {
        if tokio::signal::ctrl_c().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

/// Replaces this process with a fresh start of the program on disk.
fn start_again() -> Result<ExitCode> {
    let exe = std::env::args_os().next().map(PathBuf::from).filter(|p| p.is_absolute()).map_or_else(std::env::current_exe, Ok)?;
    // Linux reports a replaced program as "… (deleted)".
    let exe = PathBuf::from(exe.to_string_lossy().trim_end_matches(" (deleted)"));
    let args = std::env::args_os().skip(1);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(std::process::Command::new(exe).args(args).exec().into())
    }
    #[cfg(windows)]
    {
        std::process::Command::new(exe).args(args).spawn()?;
        Ok(ExitCode::SUCCESS)
    }
}

fn run(data_dir: &Path, seed: Seed) -> Result<ExitCode> {
    if update::guard_start(data_dir) {
        return start_again();
    }
    let rt = runtime()?;
    let r = rt.block_on(serve(data_dir, seed, Default::default()));
    rt.shutdown_timeout(Duration::from_secs(3));
    match r? {
        Outcome::Restart => start_again(),
        Outcome::Stopped => Ok(ExitCode::SUCCESS),
    }
}

#[cfg(windows)]
fn run_in_service(stop: tokio_util::sync::CancellationToken) -> bool {
    let dir = Cli::parse().data_dir.unwrap_or_else(default_data_dir);
    if update::guard_start(&dir) {
        return true;
    }
    let Ok(rt) = runtime() else { return true };
    let r = rt.block_on(serve(&dir, Seed::default(), stop));
    rt.shutdown_timeout(Duration::from_secs(3));
    match r {
        Ok(Outcome::Stopped) => false,
        Ok(Outcome::Restart) => true,
        Err(e) => {
            // The service has no console, so leave the reason where people look.
            let _ = std::fs::create_dir_all(dir.join("logs"));
            let _ = std::fs::write(dir.join("logs").join("startup-error.txt"), e.to_string());
            true
        }
    }
}

fn passphrase(file: Option<&Path>) -> Result<Option<String>> {
    let v = match file {
        Some(f) => std::fs::read_to_string(f).context(f.display())?,
        None => match std::env::var("HKMCP_BACKUP_PASSPHRASE") {
            Ok(v) => v,
            Err(_) => return Ok(None),
        },
    };
    Ok(Some(v.trim_end_matches(['\r', '\n']).to_string()))
}

async fn open_existing(data_dir: &Path) -> Result<(sqlx::SqlitePool, MasterKey)> {
    if !data_dir.join(db::FILE).exists() {
        bail!("no hub database in {}. Use --data-dir to name another folder", data_dir.display());
    }
    Ok((db::open(data_dir).await?, MasterKey::load(data_dir, true)?))
}

/// The local address of the dashboard, read from the settings.
async fn local_url(data_dir: &Path) -> Result<String> {
    let s = if data_dir.join(db::FILE).exists() { Settings::load(&db::open(data_dir).await?).await? } else { Settings::default() };
    Ok(s.network.local_url())
}

async fn do_update(data_dir: &Path, check: bool) -> Result<ExitCode> {
    if update::method() == "docker" {
        bail!("in Docker, update with: docker compose pull && docker compose up -d");
    }
    let (pool, key) = open_existing(data_dir).await?;
    let source = update::Source::load(&Settings::load(&pool).await?.updates.feed_url, &pool, &key).await?;
    let rel = source.fetch().await?;
    let current = env!("CARGO_PKG_VERSION");
    if semver::Version::parse(&rel.version)? <= semver::Version::parse(current)? {
        println!("Version {current} is up to date.");
        return Ok(ExitCode::SUCCESS);
    }
    println!("Version {} is available (this is {current}).\n{}", rel.version, rel.notes);
    if check {
        return Ok(ExitCode::SUCCESS);
    }
    let url = local_url(data_dir).await?;
    let running = service::installed() && health(&url).await.is_ok();
    update::install(data_dir, &pool, &key, &source, &rel).await?;
    pool.close().await;
    service::own_data_dir(data_dir);
    if !running {
        println!("Installed. The new version runs at the next start.");
        return Ok(ExitCode::SUCCESS);
    }
    service::control("restart")?;
    for _ in 0..60 {
        tokio::time::sleep(Duration::from_secs(1)).await;
        if health(&url).await.is_ok_and(|v| v["version"] == rel.version.as_str()) {
            println!("Version {} is running.", rel.version);
            return Ok(ExitCode::SUCCESS);
        }
    }
    eprintln!("The new version did not answer within a minute. Going back to {current}.");
    let _ = service::control("stop");
    if update::pending(data_dir) {
        update::roll_back(data_dir)?;
    }
    service::own_data_dir(data_dir);
    service::control("start")?;
    Ok(ExitCode::FAILURE)
}

fn real_main() -> Result<ExitCode> {
    let cli = Cli::parse();
    let dir = cli.data_dir.clone().unwrap_or_else(default_data_dir);
    let ok = Ok(ExitCode::SUCCESS);
    let cmd = cli.command.unwrap_or(Cmd::Run { bind: None, port: None, service: false });
    if let Cmd::Run { bind, port, service } = cmd {
        #[cfg(windows)]
        if service {
            service::dispatch(run_in_service)?;
            return ok;
        }
        let _ = service;
        return run(&dir, Seed { bind, port });
    }
    hkmcp_hub::net::tls::install_crypto();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    match cmd {
        Cmd::Run { .. } => unreachable!("handled above"),
        Cmd::Install => service::install()?,
        Cmd::Uninstall { purge } => service::uninstall(purge)?,
        Cmd::Start => {
            service::control("start")?;
            println!("Started.");
        }
        Cmd::Stop => {
            service::control("stop")?;
            println!("Stopped.");
        }
        Cmd::Restart => {
            service::control("restart")?;
            println!("Restarted.");
        }
        Cmd::Status => {
            println!("Version:  {}", env!("CARGO_PKG_VERSION"));
            println!("Service:  {}", service::status()?);
            println!("Data:     {}", dir.display());
            let url = rt.block_on(local_url(&dir)).unwrap_or_else(|_| "http://127.0.0.1:8030".into());
            match rt.block_on(health(&url)) {
                Ok(v) => println!("Hub:      {} at {url} (version {})", v["status"].as_str().unwrap_or("?"), v["version"].as_str().unwrap_or("?")),
                Err(_) => {
                    println!("Hub:      not answering at {url}");
                    return Ok(ExitCode::from(3));
                }
            }
        }
        Cmd::Open => {
            // Another account's data folder cannot be read; the usual address is then the best guess.
            let url = rt.block_on(local_url(&dir)).unwrap_or_else(|_| "http://127.0.0.1:8030".into());
            let url = match std::fs::read_to_string(dir.join(hkmcp_hub::app::SETUP_TOKEN_FILE)) {
                Ok(t) => format!("{url}/setup?token={}", t.trim()),
                Err(_) => url,
            };
            println!("{url}");
            #[cfg(windows)]
            let mut c = std::process::Command::new("rundll32.exe");
            #[cfg(windows)]
            c.arg("url.dll,FileProtocolHandler");
            #[cfg(target_os = "macos")]
            let mut c = std::process::Command::new("open");
            #[cfg(not(any(windows, target_os = "macos")))]
            let mut c = std::process::Command::new("xdg-open");
            if c.arg(&url).spawn().is_err() {
                println!("Open this address in your browser.");
            }
        }
        Cmd::Update { undo_database: Some(since), .. } => update::restore_database(&dir, since)?,
        Cmd::Update { requested: true, .. } => {
            #[cfg(target_os = "linux")]
            rt.block_on(update::helper::run(&dir))?;
            #[cfg(not(target_os = "linux"))]
            bail!("the update service exists on Linux only");
        }
        Cmd::Update { check, .. } => return rt.block_on(do_update(&dir, check)),
        Cmd::Backup { output, passphrase_file } => {
            let given = passphrase(passphrase_file.as_deref())?;
            let info = rt.block_on(async {
                let (pool, key) = open_existing(&dir).await?;
                let pass = match given {
                    Some(p) => Some(p),
                    None => backup::stored_passphrase(&pool, &key).await?,
                };
                backup::create(&dir, &pool, &key, "manual", pass.as_deref()).await
            })?;
            service::own_data_dir(&dir);
            let path = backup::dir(&dir).join(&info.name);
            println!("Backup written to {} ({} KB)", path.display(), info.size.div_ceil(1024));
            if !info.portable {
                println!("It has no passphrase, so it can only be restored on this hub.");
            }
            if let Some(o) = output {
                std::fs::copy(&path, &o).context(o.display())?;
                println!("Copied to {}", o.display());
            }
        }
        Cmd::Restore { file, passphrase_file, check } => {
            let pass = passphrase(passphrase_file.as_deref())?;
            std::fs::create_dir_all(&dir)?;
            let r = rt.block_on(async {
                let key = MasterKey::load(&dir, dir.join(db::FILE).exists())?;
                backup::restore(&dir, &key, &file, pass.as_deref(), !check).await
            })?;
            println!("Backup from version {} on {}: {} users, {} servers.", r.version, r.os, r.users, r.servers);
            r.warnings.iter().for_each(|w| println!("  Note: {w}"));
            if !check {
                service::own_data_dir(&dir);
                if service::installed() {
                    service::control("restart")?;
                    println!("Restored. The service was restarted.");
                } else {
                    println!("Ready. The backup takes effect at the next start of the hub.");
                }
            }
        }
        Cmd::ResetNetwork => {
            rt.block_on(async {
                open_existing(&dir).await?.0.close().await;
                backup::reset_network(&dir).await
            })?;
            service::own_data_dir(&dir);
            println!("The hub will listen on 0.0.0.0:8030 without HTTPS after a restart.");
        }
        Cmd::ResetPassword { username } => {
            rt.block_on(async {
                let (pool, key) = open_existing(&dir).await?;
                eprint!("New password for {username}: ");
                let mut pw = String::new();
                std::io::stdin().read_line(&mut pw)?;
                let pw = pw.trim_end_matches(['\r', '\n']);
                hkmcp_hub::auth::check_password_rules(pw).map_err(|e| Error::msg(e.message))?;
                let hash = hkmcp_hub::auth::Auth::new(pool.clone(), key).hash_password(pw).await?;
                let r = sqlx::query("UPDATE users SET password_hash=?,totp_enabled=0,totp_secret=NULL,disabled=0 WHERE username=?")
                    .bind(hash)
                    .bind(&username)
                    .execute(&pool)
                    .await?;
                if r.rows_affected() == 0 {
                    bail!("there is no user named {username}");
                }
                sqlx::query("DELETE FROM sessions WHERE user_id=(SELECT id FROM users WHERE username=?)").bind(&username).execute(&pool).await?;
                pool.close().await;
                Ok::<_, Error>(())
            })?;
            service::own_data_dir(&dir);
            println!("Password changed. Two-factor sign-in is off for {username}.");
        }
        Cmd::AccessHelper => {
            #[cfg(target_os = "linux")]
            rt.block_on(hkmcp_hub::access::helper::run(&dir))?;
            #[cfg(not(target_os = "linux"))]
            bail!("this service exists on Linux only");
        }
        Cmd::Healthcheck => {
            rt.block_on(async { health(&local_url(&dir).await?).await })?;
        }
    }
    ok
}

fn main() -> ExitCode {
    real_main().unwrap_or_else(|e| {
        eprintln!("Error: {e}");
        ExitCode::FAILURE
    })
}
