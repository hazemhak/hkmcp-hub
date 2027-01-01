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

/// Writes a new database with the same tables, leaving the named ones empty.
pub async fn copy_without(pool: &SqlitePool, to: &Path, skip: &[&str]) -> Result<()> {
    use sqlx::{ConnectOptions, Connection};
    let new = SqlitePoolOptions::new().max_connections(1).connect_with(options(to).journal_mode(SqliteJournalMode::Delete)).await?;
    MIGRATOR.run(&new).await?;
    new.close().await;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(to, std::fs::Permissions::from_mode(0o600))?;
    }
    // Its own connection, because an attached database stays with the connection.
    let source = pool.connect_options();
    let mut c = source.as_ref().clone().foreign_keys(false).connect().await?;
    sqlx::query("ATTACH DATABASE ? AS copy").bind(to.to_string_lossy().as_ref()).execute(&mut c).await?;
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM main.sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE '_sqlx_%' AND name NOT LIKE 'catalog_fts%'",
    )
    .fetch_all(&mut c)
    .await?;
    // One transaction, so that all tables are from the same moment.
    let mut tx = c.begin().await?;
    for t in tables.iter().filter(|t| !skip.contains(&t.as_str())) {
        sqlx::query(sqlx::AssertSqlSafe(format!("DELETE FROM copy.\"{t}\""))).execute(&mut *tx).await?;
        sqlx::query(sqlx::AssertSqlSafe(format!("INSERT INTO copy.\"{t}\" SELECT * FROM main.\"{t}\""))).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    sqlx::query("DETACH DATABASE copy").execute(&mut c).await?;
    c.close().await?;
    Ok(())
}

/// A transaction that takes the write lock at once. One that starts by reading and writes later
/// can fail immediately with "database is locked" when another writer was faster.
pub async fn write(pool: &SqlitePool) -> sqlx::Result<sqlx::Transaction<'static, sqlx::Sqlite>> {
    pool.begin_with("BEGIN IMMEDIATE").await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn copies_everything_but_the_named_tables() {
        let d = std::env::temp_dir().join(format!("hkmcp-copy-{}", crate::crypto::new_id()));
        std::fs::create_dir_all(&d).unwrap();
        let pool = open(&d).await.unwrap();
        for q in [
            "INSERT INTO settings(key,value) VALUES('k','v')",
            "UPDATE registries SET name='Renamed' WHERE id='official'",
            "DELETE FROM registries WHERE id='npm'",
            "INSERT INTO oauth_clients(id,name,redirect_uris,created_at) VALUES('c','c','[]',1)",
        ] {
            sqlx::query(q).execute(&pool).await.unwrap();
        }
        copy_without(&pool, &d.join("copy.db"), &["oauth_clients"]).await.unwrap();
        let copy = SqlitePoolOptions::new().connect_with(options(&d.join("copy.db"))).await.unwrap();
        let one = async |q: &'static str| sqlx::query_scalar::<_, i64>(q).fetch_one(&copy).await.unwrap();
        assert_eq!(one("SELECT count(*) FROM settings WHERE key='k' AND value='v'").await, 1);
        assert_eq!(one("SELECT count(*) FROM registries WHERE name='Renamed'").await, 1);
        assert_eq!(one("SELECT count(*) FROM registries WHERE id='npm'").await, 0, "rows a new database starts with do not come back");
        assert_eq!(one("SELECT count(*) FROM oauth_clients").await, 0);
        assert!(sqlx::query("PRAGMA foreign_key_check").fetch_all(&copy).await.unwrap().is_empty());
        copy.close().await;
        pool.close().await;
        let _ = std::fs::remove_dir_all(d);
    }

    /// An update from a version without the switch keeps what worked, and opens nothing that was closed.
    #[tokio::test]
    async fn devices_keep_their_access() {
        let dir = tempfile::tempdir().unwrap();
        let pool = SqlitePoolOptions::new().max_connections(1).connect_with(options(&dir.path().join(FILE))).await.unwrap();
        let old = sqlx::migrate::Migrator {
            migrations: MIGRATOR.iter().filter(|m| m.version < 4).cloned().collect::<Vec<_>>().into(),
            ..sqlx::migrate::Migrator::DEFAULT
        };
        old.run(&pool).await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO native_groups(id,manager,name) VALUES('g','ssh','Home');
             INSERT INTO native_targets(id,manager,name,host,group_id,enabled,created_at,updated_at) VALUES('a','ssh','used','h','g',1,1,1),('b','ssh','off','h',NULL,0,1,1),('c','windows','other','h',NULL,1,1,1);
             INSERT INTO native_host_keys(target_id,fingerprint) VALUES('a','SHA256:x');
             INSERT INTO native_presets(id,manager,name,command) VALUES('p','ssh','Logs','true');
             UPDATE servers SET enabled=1 WHERE native='ssh'; UPDATE servers SET enabled=0 WHERE native='windows';",
        )
        .execute(&pool)
        .await
        .unwrap();
        MIGRATOR.run(&pool).await.unwrap();
        let on: Vec<String> = sqlx::query_scalar("SELECT id FROM native_targets WHERE mcp_enabled=1").fetch_all(&pool).await.unwrap();
        assert_eq!(on, ["a"]);
        let kept: (String, i64, String) =
            sqlx::query_as("SELECT t.group_id,(SELECT count(*) FROM native_presets),k.fingerprint FROM native_targets t JOIN native_host_keys k ON k.target_id=t.id WHERE t.id='a'").fetch_one(&pool).await.unwrap();
        assert_eq!(kept, ("g".into(), 1, "SHA256:x".into()));
        let notice: String = sqlx::query_scalar("SELECT value FROM settings WHERE key='device_access_notice'").fetch_one(&pool).await.unwrap();
        assert_eq!(notice, r#"{"on":1,"off":2}"#);
    }
}
