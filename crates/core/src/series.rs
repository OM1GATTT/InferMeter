use crate::{
    config::now_ms,
    metrics::{METRICS, Sample},
};
use anyhow::{Context, Result, ensure};
use duckdb::{Connection, OptionalExt, params};
use serde::Serialize;
use std::{
    array,
    io::Read,
    path::Path,
    sync::{Mutex, MutexGuard},
};

const RAW_AGE: i64 = 2 * 86_400_000;
const TEN_SECOND_AGE: i64 = 7 * 86_400_000;
pub const RETENTION_MS: i64 = 30 * 86_400_000;
pub const MAX_SCRAPE_BYTES: usize = 4 * 1024 * 1024;

pub type Point = (i64, Option<f64>);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct History {
    pub points: [Vec<Point>; METRICS],
}

pub struct Capture {
    pub target_id: String,
    pub sample: Sample,
    pub raw: Option<Vec<u8>>,
}

pub struct RawCapture {
    pub time: i64,
    pub body: Vec<u8>,
}

pub trait SeriesStore: Send + Sync {
    fn append(&self, batch: &[Capture]) -> Result<()>;
    fn history(&self, target: &str, start: i64, end: i64, max_points: usize) -> Result<History>;
    fn raw(&self, target: &str, start: i64, end: i64) -> Result<RawCapture>;
    fn maintain(&self, now: i64) -> Result<()>;
}

pub struct DuckSeries {
    writer: Mutex<Connection>,
    reader: Mutex<Connection>,
}

impl DuckSeries {
    pub fn open(path: &Path) -> Result<Self> {
        let connection = Connection::open(path)?;
        connection.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS samples (
                target_id VARCHAR, time BIGINT, v0 DOUBLE, v1 DOUBLE, v2 DOUBLE,
                v3 DOUBLE, v4 DOUBLE, v5 DOUBLE
            );
            CREATE TABLE IF NOT EXISTS raw_metrics (target_id VARCHAR, time BIGINT, body BLOB);
        ",
        )?;
        let rollup_columns = (0..METRICS)
            .flat_map(|i| [format!("lo{i} DOUBLE"), format!("hi{i} DOUBLE")])
            .collect::<Vec<_>>()
            .join(",");
        for table in ["rollup_10s", "rollup_60s"] {
            connection.execute_batch(&format!(
                "CREATE TABLE IF NOT EXISTS {table} (
                target_id VARCHAR, time BIGINT, {rollup_columns}, PRIMARY KEY (target_id,time)
            )"
            ))?;
        }
        let reader = connection.try_clone()?;
        Ok(Self {
            writer: Mutex::new(connection),
            reader: Mutex::new(reader),
        })
    }
}

impl SeriesStore for DuckSeries {
    fn append(&self, batch: &[Capture]) -> Result<()> {
        let mut connection = lock(&self.writer)?;
        let tx = connection.transaction()?;
        {
            let mut samples = tx.appender("samples")?;
            let mut raw_metrics = tx.appender("raw_metrics")?;
            let mut compressor = zstd::bulk::Compressor::new(1)?;
            for item in batch {
                let [v0, v1, v2, v3, v4, v5] = item.sample.values;
                samples.append_row(params![
                    item.target_id,
                    item.sample.time,
                    v0,
                    v1,
                    v2,
                    v3,
                    v4,
                    v5
                ])?;
                if let Some(body) = &item.raw {
                    let compressed = compressor.compress(body)?;
                    raw_metrics.append_row(params![
                        item.target_id,
                        item.sample.time,
                        compressed
                    ])?;
                }
            }
            samples.flush()?;
            raw_metrics.flush()?;
        }
        tx.commit()?;
        Ok(())
    }

    fn history(&self, target: &str, start: i64, end: i64, max_points: usize) -> Result<History> {
        validate_range(start, end)?;
        let buckets = (max_points.clamp(64, 1600) / 2) as i64;
        let step = ((end - start) / buckets + 1).max(1);
        let raw_columns = (0..METRICS)
            .map(|i| format!("v{i} AS lo{i},v{i} AS hi{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let rollup_columns = (0..METRICS)
            .map(|i| format!("lo{i},hi{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let envelope = (0..METRICS).map(|i| format!(
            "arg_min(time, struct_pack(v := lo{i}, t := time)) FILTER (WHERE lo{i} IS NOT NULL), min(lo{i}),
             arg_max(time, struct_pack(v := hi{i}, t := time)) FILTER (WHERE hi{i} IS NOT NULL), max(hi{i})"
        )).collect::<Vec<_>>().join(",");
        let query = format!("WITH visible AS (
            SELECT time,{raw_columns} FROM samples WHERE target_id=$1 AND time BETWEEN $2 AND $3
            UNION ALL SELECT time,{rollup_columns} FROM rollup_10s WHERE target_id=$1 AND time BETWEEN $2 AND $3
            UNION ALL SELECT time,{rollup_columns} FROM rollup_60s WHERE target_id=$1 AND time BETWEEN $2 AND $3
        ) SELECT min(time), {envelope} FROM visible GROUP BY (time - $2) // $4 ORDER BY 1");
        let connection = lock(&self.reader)?;
        let mut stmt = connection.prepare(&query)?;
        let mut rows = stmt.query(params![target, start, end, step])?;
        let mut points: [Vec<Point>; METRICS] = array::from_fn(|_| Vec::new());
        while let Some(row) = rows.next()? {
            let time = row.get(0)?;
            for (index, series) in points.iter_mut().enumerate() {
                let column = index * 4 + 1;
                let low = (
                    row.get::<_, Option<i64>>(column)?.unwrap_or(time),
                    row.get::<_, Option<f64>>(column + 1)?,
                );
                let high = (
                    row.get::<_, Option<i64>>(column + 2)?.unwrap_or(time),
                    row.get::<_, Option<f64>>(column + 3)?,
                );
                series.push(if low.0 <= high.0 { low } else { high });
                if low != high {
                    series.push(if low.0 <= high.0 { high } else { low });
                }
            }
        }
        Ok(History { points })
    }

    fn raw(&self, target: &str, start: i64, end: i64) -> Result<RawCapture> {
        validate_range(start, end)?;
        let connection = lock(&self.reader)?;
        let (time, compressed): (i64, Vec<u8>) = connection
            .query_row(
                "SELECT time, body FROM raw_metrics WHERE target_id=?1 AND time BETWEEN ?2 AND ?3
             ORDER BY time DESC LIMIT 1",
                params![target, start, end],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?
            .context("该时间范围内没有原始抓取记录")?;
        drop(connection);
        let mut body = Vec::new();
        zstd::stream::read::Decoder::new(&compressed[..])?
            .take(MAX_SCRAPE_BYTES as u64 + 1)
            .read_to_end(&mut body)?;
        ensure!(body.len() <= MAX_SCRAPE_BYTES, "原始指标超过导出限制");
        Ok(RawCapture { time, body })
    }

    fn maintain(&self, now: i64) -> Result<()> {
        let mut connection = lock(&self.writer)?;
        let tx = connection.transaction()?;
        let raw_cut = (now - RAW_AGE).div_euclid(60_000) * 60_000;
        let ten_cut = (now - TEN_SECOND_AGE).div_euclid(60_000) * 60_000;
        let old_cut = (now - RETENTION_MS).div_euclid(60_000) * 60_000;
        compact(&tx, "samples", "rollup_10s", 10_000, raw_cut, false)?;
        tx.execute("DELETE FROM raw_metrics WHERE time < ?1", [raw_cut])?;
        compact(&tx, "rollup_10s", "rollup_60s", 60_000, ten_cut, true)?;
        tx.execute("DELETE FROM rollup_60s WHERE time < ?1", [old_cut])?;
        tx.commit()?;
        Ok(())
    }
}

fn compact(
    connection: &Connection,
    source: &str,
    dest: &str,
    step: i64,
    cut: i64,
    rolled_up: bool,
) -> Result<()> {
    let aggregates = (0..METRICS)
        .map(|i| {
            if rolled_up {
                format!("min(lo{i}),max(hi{i})")
            } else {
                format!("min(v{i}),max(v{i})")
            }
        })
        .collect::<Vec<_>>()
        .join(",");
    let merge = (0..METRICS).map(|i| format!(
        "lo{i}=least({dest}.lo{i},excluded.lo{i}), hi{i}=greatest({dest}.hi{i},excluded.hi{i})"
    )).collect::<Vec<_>>().join(",");
    connection.execute(&format!("INSERT INTO {dest}
        SELECT target_id,(time // {step}) * {step},{aggregates} FROM {source} WHERE time < ?1 GROUP BY 1,2
        ON CONFLICT(target_id,time) DO UPDATE SET {merge}"), [cut])?;
    connection.execute(&format!("DELETE FROM {source} WHERE time < ?1"), [cut])?;
    Ok(())
}

fn lock(connection: &Mutex<Connection>) -> Result<MutexGuard<'_, Connection>> {
    connection
        .lock()
        .map_err(|_| anyhow::anyhow!("DuckDB 锁已失效"))
}

fn validate_range(start: i64, end: i64) -> Result<()> {
    ensure!(
        start >= 0 && end > start && end <= now_ms() + 60_000 && end - start <= RETENTION_MS,
        "请选择有效的时间范围（最长 30 天）"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serves_six_series_from_200k_samples_and_retains_peaks_through_rollups() {
        let folder = tempfile::tempdir().unwrap();
        let store = DuckSeries::open(&folder.path().join("history.duckdb")).unwrap();
        let end = now_ms() - 1_000;
        let start = end - 200_000 * 500;
        store
            .writer
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO samples SELECT 'target', ?1 + i * 500,
                CASE WHEN i=177777 THEN 9999 ELSE 10 END, i%100, 35, i%5, i%10, 240
                FROM range(200000) x(i)",
                [start],
            )
            .unwrap();
        let query = std::time::Instant::now();
        let history = store.history("target", start, end, 1200).unwrap();
        println!("Six 200k series queried in {:?}", query.elapsed());
        assert!(
            history
                .points
                .iter()
                .all(|series| !series.is_empty() && series.len() <= 1200)
        );
        assert!(
            history.points[0]
                .iter()
                .any(|point| point.1 == Some(9999.0))
        );
        store.maintain(end + TEN_SECOND_AGE + 60_000).unwrap();
        let rolled_up = store.history("target", start - 60_000, end, 1200).unwrap();
        assert!(
            rolled_up.points[0]
                .iter()
                .any(|point| point.1 == Some(9999.0))
        );
    }
}
