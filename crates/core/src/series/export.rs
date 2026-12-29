use crate::{config::Engine, metrics::METRICS};
use anyhow::Result;
use duckdb::{Connection, params};
use serde_json::json;
use std::io::{self, BufWriter, Write};

const MAX_EXPORT_BYTES: usize = 128 * 1024 * 1024;
const DEFINITIONS: [(&str, &str, &str); METRICS] = [
    (
        "ttft",
        "ms",
        "Mean time to first token from histogram deltas",
    ),
    (
        "throughput",
        "tok/s",
        "Generation counter rate or engine-provided rate",
    ),
    ("kv", "%", "Reported KV cache utilization"),
    ("waiting", "count", "Queued requests"),
    ("running", "count", "Running requests"),
    (
        "latency",
        "ms",
        "Mean end-to-end duration from histogram deltas",
    ),
];

pub(super) fn write(
    connection: &Connection,
    target: &str,
    engine: Engine,
    start: i64,
    end: i64,
    output: &mut dyn Write,
) -> Result<()> {
    let values = (0..METRICS)
        .map(|i| format!("v{i},v{i}"))
        .collect::<Vec<_>>()
        .join(",");
    let bounds = (0..METRICS)
        .map(|i| format!("lo{i},hi{i}"))
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!("SELECT * FROM (
        SELECT time,0 AS step,rowid AS ordinal,{values} FROM samples WHERE target_id=$1 AND time >= $2 AND time < $3
        UNION ALL SELECT time,10000,0,{bounds} FROM rollup_10s WHERE target_id=$1 AND time >= $2-9999 AND time < $3
        UNION ALL SELECT time,60000,0,{bounds} FROM rollup_60s WHERE target_id=$1 AND time >= $2-59999 AND time < $3
    ) AS retained ORDER BY time,step,ordinal");
    let mut statement = connection.prepare(&sql)?;
    let mut rows = statement.query(params![target, start, end])?;
    let mut writer = BufWriter::new(Limited {
        output,
        remaining: MAX_EXPORT_BYTES,
    });
    let metrics: Vec<_> = DEFINITIONS
        .iter()
        .map(|(id, unit, definition)| json!({"id":id,"unit":unit,"definition":definition}))
        .collect();
    let metadata = serde_json::to_vec(&json!({
        "schemaVersion":1,"targetId":target,"configuredEngine":engine,
        "range":{"startMs":start,"endMsExclusive":end},"timeUnit":"unix-ms-utc",
        "metrics":metrics,"resolutionMs":[0,10000,60000],
        "missing":{"null":"unobserved","rollup":"bounds use observed values; gaps within a bucket may be lost"},
    }))?;
    writer.write_all(&metadata[..metadata.len() - 1])?;
    writer.write_all(b",\"points\":[")?;
    let mut first = None;
    let mut until = None;
    while let Some(row) = rows.next()? {
        let time: i64 = row.get(0)?;
        let step: i64 = row.get(1)?;
        let mut low = [None::<f64>; METRICS];
        let mut high = [None::<f64>; METRICS];
        for (index, (lo, hi)) in low.iter_mut().zip(&mut high).enumerate() {
            *lo = row.get(3 + index * 2)?;
            *hi = row.get(4 + index * 2)?;
        }
        if first.is_some() {
            writer.write_all(b",")?;
        }
        first.get_or_insert(time.max(start));
        until = Some(until.unwrap_or(start).max((time + step.max(1)).min(end)));
        let point = if step == 0 {
            json!({"timeMs":time,"resolutionMs":0,"values":low})
        } else {
            json!({"bucketStartMs":time,"bucketEndMsExclusive":time+step,"resolutionMs":step,"min":low,"max":high})
        };
        serde_json::to_writer(&mut writer, &point)?;
    }
    writer.write_all(b"],\"coverage\":")?;
    serde_json::to_writer(
        &mut writer,
        &json!({"firstMs":first,"endMsExclusive":until}),
    )?;
    writer.write_all(b"}\n")?;
    writer.flush()?;
    Ok(())
}

struct Limited<'a> {
    output: &'a mut dyn Write,
    remaining: usize,
}

impl Write for Limited<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.remaining {
            return Err(io::Error::other(
                "Metrics JSON exceeds 128 MiB; select a shorter interval",
            ));
        }
        let written = self.output.write(bytes)?;
        self.remaining -= written;
        Ok(written)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.output.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::series::{DuckSeries, SeriesStore};

    #[test]
    fn includes_overlapping_buckets_and_preserves_zero_missing_and_end_boundary() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("metrics.duckdb");
        let store = DuckSeries::open(&path).unwrap();
        store.writer.lock().unwrap().execute_batch("INSERT INTO rollup_60s(target_id,time,lo1,hi1) VALUES ('target',0,0,4);
            INSERT INTO rollup_10s(target_id,time,lo1,hi1) VALUES ('target',60000,1,5);
            INSERT INTO samples(target_id,time,v1) VALUES ('target',70000,0),('target',71000,9),('other',70000,8);").unwrap();
        let mut bytes = Vec::new();
        store
            .write_metrics("target", Engine::Vllm, 50_000, 71_000, &mut bytes)
            .unwrap();
        let data: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(data["metrics"][1]["unit"], "tok/s");
        assert_eq!(data["points"].as_array().unwrap().len(), 3);
        assert_eq!(data["points"][0]["bucketStartMs"], 0);
        assert_eq!(data["points"][1]["resolutionMs"], 10_000);
        assert_eq!(data["points"][2]["values"][1], 0.0);
        assert!(data["points"][2]["values"][0].is_null());
        assert_eq!(data["coverage"]["firstMs"], 50_000);
        bytes.clear();
        store
            .write_metrics("empty", Engine::Auto, 0, 10, &mut bytes)
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["points"],
            json!([])
        );
    }
}
