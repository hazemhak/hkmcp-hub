//! The running hub: shared state, startup, background work and shutdown.
use crate::{
    access::Access,
    auth::Auth,
    backup,
    crypto::{self, MasterKey},
    db,
    error::anyhow_lite::Result,
    gateway::{Event, Gateway},
    logs::LogHub,
    marketplace,
    metrics::Metrics,
    net::{McpEndpoint, Net},
    settings::{Settings, now_ms},
    update,
};
use arc_swap::ArcSwap;
use sqlx::SqlitePool;
use std::{
    net::IpAddr,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

pub struct Hub {
    pub data_dir: PathBuf,
    pub db: SqlitePool,
    pub key: MasterKey,
    pub settings: Arc<ArcSwap<Settings>>,
    pub logs: Arc<LogHub>,
    pub auth: Auth,
    pub gateway: Arc<Gateway>,
    pub mcp: McpEndpoint,
    pub metrics: Arc<Metrics>,
    pub net: Net,
    pub market: marketplace::Market,
    pub access: Access,
    pub events: broadcast::Sender<Event>,
    pub started: Instant,
    pub started_at: i64,
    pub stop: CancellationToken,
    pub restart: AtomicBool,
    pub system: Mutex<SystemSample>,
    pub update: Mutex<update::Status>,
    /// Serializes settings changes, backups and restores.
    pub admin_lock: tokio::sync::Mutex<()>,
}

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct SystemSample {
    pub hub_cpu_percent: f32,
    pub hub_memory: u64,
    pub system_cpu_percent: f32,
    pub system_memory_used: u64,
    pub system_memory_total: u64,
}

/// Values that only seed the settings on the very first start.
#[derive(Debug, Clone, Default)]
pub struct Seed {
    pub bind: Option<String>,
    pub port: Option<u16>,
}

pub const SETUP_TOKEN_FILE: &str = "setup-token";

impl Hub {
    pub async fn open(data_dir: &Path, logs: Arc<LogHub>, seed: Seed) -> Result<Arc<Self>> {
        crate::net::tls::install_crypto();
        std::fs::create_dir_all(data_dir)?;
        let data_dir = std::path::absolute(data_dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&data_dir, std::fs::Permissions::from_mode(0o700));
        }
        backup::apply_pending_restore(&data_dir)?;
        let key = MasterKey::load(&data_dir, data_dir.join(db::FILE).exists())?;
        let pool = db::open(&data_dir).await?;
        let mut settings = Settings::load(&pool).await?;
        let first: i64 = sqlx::query_scalar("SELECT count(*) FROM settings").fetch_one(&pool).await?;
        if first == 0 {
            if let Some(b) = seed.bind {
                settings.network.bind = b;
            }
            if let Some(p) = seed.port {
                settings.network.port = p;
            }
            settings.validate()?;
            settings.save(&pool, None).await?;
        }
        crate::logs::set_level(&settings.logs.level);
        logs.enable_file(&data_dir.join("logs"));
        let settings = Arc::new(ArcSwap::from_pointee(settings));
        let metrics = Arc::new(Metrics::default());
        let events = broadcast::channel(256).0;
        let stop = CancellationToken::new();
        let (gateway, discover) = Gateway::new(pool.clone(), key.clone(), data_dir.clone(), settings.clone(), metrics.clone(), events.clone());
        let access = Access::new(&data_dir)?;
        let hub = Arc::new(Self {
            access,
            auth: Auth::new(pool.clone(), key.clone()),
            mcp: McpEndpoint::new(gateway.clone(), stop.child_token()),
            gateway: gateway.clone(),
            db: pool,
            key,
            data_dir,
            settings,
            logs,
            metrics,
            net: Net::default(),
            market: Default::default(),
            events,
            started: Instant::now(),
            started_at: now_ms(),
            stop: stop.clone(),
            restart: AtomicBool::new(false),
            system: Default::default(),
            update: Default::default(),
            admin_lock: Default::default(),
        });
        hub.prepare_setup().await?;
        gateway.reload().await?;
        tokio::spawn(gateway.run(discover, stop));
        Ok(hub)
    }

    /// Creates the one-time token that the first administrator needs.
    async fn prepare_setup(&self) -> Result<()> {
        let path = self.data_dir.join(SETUP_TOKEN_FILE);
        if !self.auth.needs_setup().await? {
            let _ = std::fs::remove_file(path);
            return Ok(());
        }
        let token = match std::fs::read_to_string(&path) {
            Ok(t) if t.trim().len() >= 20 => t.trim().to_string(),
            _ => {
                let t = crypto::random_token();
                crypto::write_private(&path, t.as_bytes())?;
                t
            }
        };
        let s = self.settings.load();
        let host = crate::net::tls::local_ip().map_or("localhost".into(), |i| i.to_string());
        // Inside a container the address and port are not the ones people use.
        let docker = std::env::var_os("HKMCP_DOCKER").is_some();
        let host = if docker { "localhost".into() } else { host };
        // Printed, not logged: log files and the live log view must not hold it.
        eprintln!("\n  Finish setup in your browser:\n  http://{host}:{}/setup?token={token}\n", s.network.port);
        if docker {
            eprintln!("  From another computer, use this machine's address instead of localhost.\n");
        }
        *self.auth.setup_token.lock().unwrap() = Some(token);
        Ok(())
    }

    /// Changes the settings in memory and lets the parts that depend on them catch up.
    pub fn update_settings(self: &Arc<Self>, f: impl FnOnce(&mut Settings)) {
        let old = self.settings.load_full();
        let mut s = (*old).clone();
        f(&mut s);
        crate::logs::set_level(&s.logs.level);
        let routing = old.gateway != s.gateway || old.native != s.native;
        let tools = old.computer.advanced_tools != s.computer.advanced_tools;
        self.settings.store(Arc::new(s));
        let _ = self.events.send(Event::Settings);
        if tools {
            self.gateway.shared.request_discovery(crate::computer::SERVER_ID);
        }
        if routing {
            let g = self.gateway.clone();
            tokio::spawn(async move {
                if let Err(e) = g.reload().await {
                    tracing::error!(target: "hub", "reload failed: {e}");
                }
            });
        }
    }

    pub async fn audit(&self, user: Option<&str>, action: &str, target: &str, detail: &str, ip: Option<IpAddr>, ok: bool) {
        let r = sqlx::query("INSERT INTO audit_log(ts,user,action,target,detail,ip,ok) VALUES(?,?,?,?,?,?,?)")
            .bind(now_ms())
            .bind(user)
            .bind(action)
            .bind(target)
            .bind(crate::logs::redact(detail))
            .bind(ip.map(|i| i.to_string()))
            .bind(ok)
            .execute(&self.db)
            .await;
        if let Err(e) = r {
            tracing::error!(target: "hub", "audit log write failed: {e}");
        }
    }

    pub fn request_restart(&self) {
        self.restart.store(true, Ordering::Relaxed);
        self.stop.cancel();
    }

    /// Serves until the stop token fires, then shuts down in order. Returns whether to start again.
    pub async fn run(self: &Arc<Self>) -> Result<bool> {
        self.net.start(self).await?;
        tracing::info!(target: "hub", "HKMCP Hub {} is ready after {} ms", env!("CARGO_PKG_VERSION"), self.started.elapsed().as_millis());
        update::confirm_started(&self.data_dir);
        let writer = {
            let h = self.clone();
            tokio::spawn(async move { h.metrics.writer(h.db.clone()).await })
        };
        for t in [
            tokio::spawn(housekeeping(self.clone())),
            tokio::spawn(sample_system(self.clone())),
            tokio::spawn(marketplace::sync::run(self.clone(), true)),
            tokio::spawn(marketplace::sync::run(self.clone(), false)),
        ] {
            drop(t);
        }
        self.stop.cancelled().await;
        tracing::info!(target: "hub", "stopping");
        self.net.stop().await;
        self.gateway.stop_all().await;
        let _ = self.metrics.flush(&self.db, true).await;
        let _ = self.auth.flush_usage().await;
        // Give the request log writer a moment to finish its last batch.
        tokio::time::sleep(Duration::from_millis(400)).await;
        writer.abort();
        self.db.close().await;
        Ok(self.restart.load(Ordering::Relaxed))
    }
}

async fn housekeeping(hub: Arc<Hub>) {
    let mut minute = tokio::time::interval(Duration::from_secs(60));
    minute.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut n = 0u64;
    loop {
        tokio::select! {
            () = hub.stop.cancelled() => return,
            _ = minute.tick() => {}
        }
        let s = hub.settings.load_full();
        let mut errors = Vec::new();
        errors.extend(hub.metrics.flush(&hub.db, false).await.err());
        errors.extend(hub.auth.flush_usage().await.err());
        if n.is_multiple_of(60) {
            errors.extend(hub.metrics.prune(&hub.db, s.logs.request_log_days, s.logs.audit_log_days).await.err());
            errors.extend(hub.auth.cleanup().await.err());
            errors.extend(hub.gateway.shared.native.prune().await.err());
            hub.logs.prune(s.logs.file_days);
            let _ = sqlx::query("PRAGMA optimize").execute(&hub.db).await;
            if s.updates.check {
                let h = hub.clone();
                tokio::spawn(async move { drop(update::check(&h).await) });
            }
        }
        if s.backup.scheduled {
            errors.extend(backup::run_if_due(&hub).await.err());
        }
        for e in errors {
            tracing::error!(target: "hub", "housekeeping: {e}");
        }
        n += 1;
    }
}

async fn sample_system(hub: Arc<Hub>) {
    use sysinfo::{CpuRefreshKind, MemoryRefreshKind, ProcessRefreshKind, ProcessesToUpdate, System};
    let Ok(pid) = sysinfo::get_current_pid() else { return };
    let Ok(mut sys) = System::new() else {
        tracing::warn!(target: "hub", "this system does not report CPU and memory use");
        return;
    };
    loop {
        sys.refresh_cpu_specifics(CpuRefreshKind::nothing().with_usage());
        sys.refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram());
        sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[pid]), true, ProcessRefreshKind::nothing().with_cpu().with_memory());
        let cpus = sys.cpus().len().max(1) as f32;
        let p = sys.process(pid);
        *hub.system.lock().unwrap() = SystemSample {
            hub_cpu_percent: p.map_or(0.0, |p| p.cpu_usage() / cpus),
            hub_memory: p.map_or(0, |p| p.memory()),
            system_cpu_percent: sys.global_cpu_usage(),
            system_memory_used: sys.used_memory(),
            system_memory_total: sys.total_memory(),
        };
        tokio::select! {
            () = hub.stop.cancelled() => return,
            () = tokio::time::sleep(Duration::from_secs(3)) => {}
        }
    }
}
