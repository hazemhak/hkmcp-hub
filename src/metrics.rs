//! Request statistics. Everything shown in the dashboard comes from requests that really ran.
use crate::{error::anyhow_lite::Result, settings::now_ms};
use dashmap::DashMap;
use serde::Serialize;
use sqlx::SqlitePool;
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{
        Mutex,
        atomic::{AtomicI64, AtomicU64, Ordering},
    },
};
use tokio::sync::mpsc;

/// Log-scaled latency histogram: 8 buckets per power of two, about 9% wide.
const BUCKETS: usize = 256;
#[derive(Clone)]
pub struct Hist(Box<[u32; BUCKETS]>);
impl Default for Hist {
    fn default() -> Self {
        Self(Box::new([0; BUCKETS]))
    }
}
impl Hist {
    fn index(us: u64) -> usize {
        let us = us.max(1);
        let exp = 63 - us.leading_zeros() as usize;
        let frac = if exp >= 3 { (us >> (exp - 3)) & 7 } else { (us << (3 - exp)) & 7 } as usize;
        (exp * 8 + frac).min(BUCKETS - 1)
    }
    fn upper(i: usize) -> f64 {
        2f64.powi((i / 8) as i32) * (1.0 + (i % 8 + 1) as f64 / 8.0)
    }
    pub fn add(&mut self, us: u64) {
        self.0[Self::index(us)] += 1;
    }
    pub fn merge(&mut self, o: &Self) {
        self.0.iter_mut().zip(o.0.iter()).for_each(|(a, b)| *a += b);
    }
    /// Milliseconds at quantile `q`, or `None` without data.
    pub fn quantile(&self, q: f64) -> Option<f64> {
        let total: u64 = self.0.iter().map(|c| u64::from(*c)).sum();
        if total == 0 {
            return None;
        }
        let want = (q * total as f64).ceil().max(1.0) as u64;
        let mut seen = 0;
        for (i, c) in self.0.iter().enumerate() {
            seen += u64::from(*c);
            if seen >= want {
                return Some(Self::upper(i) / 1000.0);
            }
        }
        None
    }
    /// Sparse encoding: (index u8, count u32) pairs.
    fn encode(&self) -> Vec<u8> {
        let mut v = Vec::new();
        for (i, c) in self.0.iter().enumerate().filter(|(_, c)| **c > 0) {
            v.push(i as u8);
            v.extend(c.to_le_bytes());
        }
        v
    }
    fn decode(b: &[u8]) -> Self {
        let mut h = Self::default();
        for c in b.as_chunks::<5>().0 {
            h.0[c[0] as usize] = u32::from_le_bytes([c[1], c[2], c[3], c[4]]);
        }
        h
    }
}

#[derive(Default, Clone)]
struct Cell {
    count: u64,
    errors: u64,
    sum_us: u64,
    hist: Hist,
}
impl Cell {
    fn merge(&mut self, o: &Self) {
        self.count += o.count;
        self.errors += o.errors;
        self.sum_us += o.sum_us;
        self.hist.merge(&o.hist);
    }
}

#[derive(Debug, Clone)]
pub struct RequestRecord {
    pub method: &'static str,
    pub server_id: Option<String>,
    pub server: Option<String>,
    pub tool: Option<String>,
    pub group: String,
    pub user_id: String,
    pub credential: String,
    pub client: Option<String>,
    pub ok: bool,
    pub duration_us: u64,
    pub upstream_us: u64,
    pub error: Option<String>,
}

pub struct Metrics {
    live: DashMap<(i64, String), Cell>,
    recent: Mutex<VecDeque<(i64, bool)>>,
    log: mpsc::Sender<(i64, RequestRecord)>,
    rx: Mutex<Option<mpsc::Receiver<(i64, RequestRecord)>>>,
    pub dropped: AtomicU64,
    pub in_flight: AtomicI64,
}

#[derive(Debug, Serialize, Default)]
pub struct Summary {
    pub requests: u64,
    pub errors: u64,
    pub avg_ms: Option<f64>,
    pub p50_ms: Option<f64>,
    pub p95_ms: Option<f64>,
    pub p99_ms: Option<f64>,
}
#[derive(Debug, Serialize)]
pub struct Point {
    pub ts: i64,
    #[serde(flatten)]
    pub s: Summary,
}

fn summary(c: &Cell) -> Summary {
    Summary {
        requests: c.count,
        errors: c.errors,
        avg_ms: (c.count > 0).then_some(c.sum_us as f64 / c.count as f64 / 1000.0),
        p50_ms: c.hist.quantile(0.5),
        p95_ms: c.hist.quantile(0.95),
        p99_ms: c.hist.quantile(0.99),
    }
}

impl Default for Metrics {
    fn default() -> Self {
        let (log, rx) = mpsc::channel(8192);
        Self { live: DashMap::new(), recent: Default::default(), log, rx: Mutex::new(Some(rx)), dropped: AtomicU64::new(0), in_flight: AtomicI64::new(0) }
    }
}

impl Metrics {
    pub fn record(&self, r: RequestRecord) {
        let now = now_ms();
        let minute = now / 60_000;
        for id in [Some(String::new()), r.server_id.clone()].into_iter().flatten() {
            let mut c = self.live.entry((minute, id)).or_default();
            c.count += 1;
            c.errors += u64::from(!r.ok);
            c.sum_us += r.duration_us;
            c.hist.add(r.duration_us);
        }
        {
            let mut q = self.recent.lock().unwrap();
            q.push_back((now, r.ok));
            while q.front().is_some_and(|(t, _)| *t < now - 60_000) {
                q.pop_front();
            }
        }
        // Never slow a request down for its log line: when the writer is behind, count the loss.
        if self.log.try_send((now, r)).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub fn requests_last_minute(&self) -> usize {
        let cutoff = now_ms() - 60_000;
        self.recent.lock().unwrap().iter().filter(|(t, _)| *t >= cutoff).count()
    }

    /// Writes request rows in batches until the channel closes.
    pub async fn writer(&self, db: SqlitePool) {
        let Some(mut rx) = self.rx.lock().unwrap().take() else { return };
        let mut buf = Vec::with_capacity(512);
        while rx.recv_many(&mut buf, 512).await > 0 {
            if let Err(e) = write_batch(&db, &buf).await {
                tracing::warn!(target: "hub::metrics", "request log write failed: {e}");
            }
            buf.clear();
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
    }

    /// Moves minutes that are over (or everything, at shutdown) into the database.
    pub async fn flush(&self, db: &SqlitePool, all: bool) -> Result<()> {
        let current = now_ms() / 60_000;
        let keys: Vec<_> = self.live.iter().map(|e| e.key().clone()).filter(|k| all || k.0 < current).collect();
        if keys.is_empty() {
            return Ok(());
        }
        let mut tx = crate::db::write(db).await?;
        let mut done = Vec::new();
        for k in keys {
            let Some(mut cell) = self.live.get(&k).map(|c| c.clone()) else { continue };
            let old: Option<(i64, i64, i64, Vec<u8>)> = sqlx::query_as("SELECT count,errors,sum_us,hist FROM metrics_minute WHERE minute=? AND server_id=?")
                .bind(k.0)
                .bind(&k.1)
                .fetch_optional(&mut *tx)
                .await?;
            if let Some((c, e, s, h)) = old {
                cell.merge(&Cell { count: c as u64, errors: e as u64, sum_us: s as u64, hist: Hist::decode(&h) });
            }
            sqlx::query("INSERT OR REPLACE INTO metrics_minute(minute,server_id,count,errors,sum_us,hist) VALUES(?,?,?,?,?,?)")
                .bind(k.0)
                .bind(&k.1)
                .bind(cell.count as i64)
                .bind(cell.errors as i64)
                .bind(cell.sum_us as i64)
                .bind(cell.hist.encode())
                .execute(&mut *tx)
                .await?;
            done.push(k);
        }
        tx.commit().await?;
        for k in done {
            self.live.remove(&k);
        }
        Ok(())
    }

    async fn cells(&self, db: &SqlitePool, server: &str, since_minute: i64) -> Result<BTreeMap<i64, Cell>> {
        let rows: Vec<(i64, i64, i64, i64, Vec<u8>)> =
            sqlx::query_as("SELECT minute,count,errors,sum_us,hist FROM metrics_minute WHERE server_id=? AND minute>=?")
                .bind(server)
                .bind(since_minute)
                .fetch_all(db)
                .await?;
        let mut out: BTreeMap<i64, Cell> = BTreeMap::new();
        for (m, c, e, s, h) in rows {
            out.entry(m).or_default().merge(&Cell { count: c as u64, errors: e as u64, sum_us: s as u64, hist: Hist::decode(&h) });
        }
        for e in self.live.iter().filter(|e| e.key().1 == server && e.key().0 >= since_minute) {
            out.entry(e.key().0).or_default().merge(e.value());
        }
        Ok(out)
    }

    /// Totals and an evenly spaced series for the last `minutes`.
    pub async fn series(&self, db: &SqlitePool, server: &str, minutes: i64, points: i64) -> Result<(Summary, Vec<Point>)> {
        let now = now_ms() / 60_000;
        let step = (minutes / points.max(1)).max(1);
        let end = now / step * step;
        let start = end - (minutes / step - 1) * step;
        let cells = self.cells(db, server, start).await?;
        let mut total = Cell::default();
        let mut out = Vec::new();
        let mut t = start;
        while t <= end {
            let mut c = Cell::default();
            cells.range(t..t + step).for_each(|(_, x)| c.merge(x));
            total.merge(&c);
            out.push(Point { ts: t * 60_000, s: summary(&c) });
            t += step;
        }
        Ok((summary(&total), out))
    }

    pub async fn prune(&self, db: &SqlitePool, request_days: u32, audit_days: u32) -> Result<()> {
        let now = now_ms();
        sqlx::query("DELETE FROM request_log WHERE ts<?").bind(now - i64::from(request_days) * 86_400_000).execute(db).await?;
        sqlx::query("DELETE FROM metrics_minute WHERE minute<?").bind((now - i64::from(request_days.max(30)) * 86_400_000) / 60_000).execute(db).await?;
        sqlx::query("DELETE FROM audit_log WHERE ts<?").bind(now - i64::from(audit_days) * 86_400_000).execute(db).await?;
        Ok(())
    }
}

async fn write_batch(db: &SqlitePool, rows: &[(i64, RequestRecord)]) -> Result<()> {
    let mut tx = crate::db::write(db).await?;
    for (ts, r) in rows {
        sqlx::query(
            "INSERT INTO request_log(ts,method,server_id,server,tool,group_slug,user_id,credential,client,ok,duration_us,upstream_us,error)
             VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?)",
        )
        .bind(ts)
        .bind(r.method)
        .bind(&r.server_id)
        .bind(&r.server)
        .bind(&r.tool)
        .bind(&r.group)
        .bind(&r.user_id)
        .bind(&r.credential)
        .bind(&r.client)
        .bind(r.ok)
        .bind(r.duration_us as i64)
        .bind(r.upstream_us as i64)
        .bind(r.error.as_deref().map(|e| crate::logs::redact(&e.chars().take(500).collect::<String>())))
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantiles_are_close() {
        let mut h = Hist::default();
        (1..=1000u64).for_each(|ms| h.add(ms * 1000));
        for (q, want) in [(0.5, 500.0), (0.95, 950.0), (0.99, 990.0)] {
            let got = h.quantile(q).unwrap();
            assert!((got - want).abs() / want < 0.13, "{q}: {got}");
        }
        assert_eq!(Hist::decode(&h.encode()).quantile(0.5), h.quantile(0.5));
        assert!(Hist::default().quantile(0.5).is_none());
    }
}
