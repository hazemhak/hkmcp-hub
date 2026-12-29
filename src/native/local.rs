//! The hub's own Windows computer, asked through the operating system's API instead of a PowerShell session.
use super::Fail;
use serde_json::{Value, json};
use std::time::Duration;
use sysinfo::{CpuRefreshKind, Disks, MemoryRefreshKind, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

const SAMPLE: Duration = Duration::from_millis(200);
fn no(e: impl std::fmt::Display) -> Fail {
    Fail::new("failed", format!("this computer does not report its state: {e}"))
}
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, Fail> + Send + 'static) -> Result<T, Fail> {
    tokio::task::spawn_blocking(f).await.map_err(no)?
}
fn percent(used: u64, total: u64) -> f64 {
    if total == 0 { 0.0 } else { (used as f64 * 1000.0 / total as f64).round() / 10.0 }
}

pub async fn status(parts: Vec<&str>) -> Result<Value, Fail> {
    let parts: Vec<String> = parts.into_iter().map(String::from).collect();
    blocking(move || {
        let has = |p: &str| parts.iter().any(|x| x == p);
        let mut v = json!({});
        if has("cpu") || has("memory") {
            let mut sys = System::new().map_err(no)?;
            if has("cpu") {
                sys.refresh_cpu_specifics(CpuRefreshKind::nothing().with_usage());
                std::thread::sleep(SAMPLE);
                sys.refresh_cpu_specifics(CpuRefreshKind::nothing().with_usage());
                v["cpu"] = json!({"percent": (f64::from(sys.global_cpu_usage()) * 10.0).round() / 10.0, "threads": sys.cpus().len()});
            }
            if has("memory") {
                sys.refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram().with_swap());
                let (total, free) = (sys.total_memory(), sys.available_memory());
                let used = total.saturating_sub(free);
                v["memory"] = json!({"total": total, "available": free, "used": used, "percent": percent(used, total), "swap_total": sys.total_swap(), "swap_used": sys.used_swap()});
            }
        }
        if has("uptime") {
            v["uptime"] = json!({"seconds": System::uptime().map_err(no)?, "booted_at": System::boot_time().map_err(no)? as i64 * 1000});
        }
        if has("disk") {
            let all = Disks::new_with_refreshed_list().map_err(no)?;
            v["disks"] = json!(
                all.iter()
                    .filter(|d| !d.is_removable() && d.total_space() > 0)
                    .map(|d| {
                        let used = d.total_space() - d.available_space().min(d.total_space());
                        json!({"mount": d.mount_point().to_string_lossy(), "label": d.name().to_string_lossy(), "format": d.file_system().to_string_lossy(), "total": d.total_space(), "available": d.available_space(), "used": used, "percent": percent(used, d.total_space())})
                    })
                    .collect::<Vec<_>>()
            );
        }
        Ok(v)
    })
    .await
}

pub async fn processes() -> Result<Value, Fail> {
    blocking(|| {
        let mut sys = System::new().map_err(no)?;
        let kind = ProcessRefreshKind::nothing().with_cpu().with_memory().with_exe(UpdateKind::OnlyIfNotSet);
        sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
        std::thread::sleep(SAMPLE);
        sys.refresh_processes_specifics(ProcessesToUpdate::All, true, kind);
        let cores = std::thread::available_parallelism().map_or(1, usize::from) as f32;
        let all: Vec<Value> = sys
            .processes()
            .values()
            .filter(|p| p.pid().as_u32() != 0)
            .map(|p| {
                let name = p.name().to_string_lossy();
                let name = name.strip_suffix(".exe").unwrap_or(&name);
                json!({"pid": p.pid().as_u32(), "name": name, "cpu": (p.cpu_usage() / cores * 10.0).round() / 10.0, "memory": p.memory(), "started_at": (p.start_time() > 0).then(|| p.start_time() as i64 * 1000), "session": p.session_id().map(|s| s.as_u32())})
            })
            .collect();
        Ok(json!({"processes": all}))
    })
    .await
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn reports_this_machine() {
        let v = super::status(vec!["cpu", "memory", "uptime", "disk"]).await.unwrap();
        assert!(v["memory"]["total"].as_u64().unwrap() > 1 << 20 && v["cpu"]["percent"].as_f64().unwrap() <= 100.0, "{v}");
        let p = super::processes().await.unwrap();
        let me = std::process::id();
        assert!(p["processes"].as_array().unwrap().iter().any(|p| p["pid"] == me));
    }
}
