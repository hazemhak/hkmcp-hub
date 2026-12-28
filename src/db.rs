use crate::error::anyhow_lite::{Context, Result};
use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous},
};
use std::{path::Path, time::Duration};

pub const FILE: &str = "hub.db";
static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

pub fn options(path: &Path) -> SqliteConnectOptions {
    SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(10))
        .pragma("cache_size", "-4000")
        .pragma("temp_store", "MEMORY")
        .pragma("journal_size_limit", "16777216")
}

/// Opens the database. When an existing database needs migrating, a copy is written to
/// `backups/pre-migration-*.db` first.
pub async fn open(data_dir: &Path) -> Result<SqlitePool> {
    let path = data_dir.join(FILE);
    let existed = path.exists();
    let pool = SqlitePoolOptions::new()
        .max_connections(6)
        .min_connections(1)
        .idle_timeout(Duration::from_secs(60))
        .connect_with(options(&path))
        .await
        .context(format!("cannot open {}", path.display()))?;
    if existed {
        let applied: i64 = sqlx::query_scalar("SELECT coalesce(max(version),0) FROM _sqlx_migrations").fetch_one(&pool).await.unwrap_or(0);
        if applied > 0 && applied < latest_schema() {
            let dir = data_dir.join("backups");
            std::fs::create_dir_all(&dir)?;
            let to = dir.join(format!("pre-migration-{applied}-{}.db", chrono::Utc::now().format("%Y%m%d%H%M%S")));
            vacuum_into(&pool, &to).await.context("backup before migration")?;
            tracing::info!("database copied to {} before migrating", to.display());
        }
    }
    MIGRATOR.run(&pool).await.context("database migration failed")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(pool)
}

pub fn latest_schema() -> i64 {
    MIGRATOR.iter().map(|m| m.version).max().unwrap_or(0)
}

pub async fn vacuum_into(pool: &SqlitePool, to: &Path) -> Result<()> {
    sqlx::query("VACUUM INTO ?").bind(to.to_string_lossy().as_ref()).execute(pool).await?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(to, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// A transaction that takes the write lock at once. One that starts by reading and writes later
/// can fail immediately with "database is locked" when another writer was faster.
pub async fn write(pool: &SqlitePool) -> sqlx::Result<sqlx::Transaction<'static, sqlx::Sqlite>> {
    pool.begin_with("BEGIN IMMEDIATE").await
}
