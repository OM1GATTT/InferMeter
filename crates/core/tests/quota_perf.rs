use infermeter_core::{
    config::{Engine, TargetInput, now_ms},
    facts::{Facts, KeyInput, ModelRoute},
};
use rusqlite::{Connection, params};
use std::{sync::Barrier, thread, time::Instant};

#[test]
#[ignore = "performance report, run with --ignored --nocapture"]
fn compares_admission_with_small_and_large_daily_ledgers() {
    const CLIENTS: usize = 50;
    const ROUNDS: usize = 5;

    for existing in [0, 100_000_i64] {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("facts.sqlite");
        let facts = Facts::open(&path).unwrap();
        let target = facts
            .save_target(
                None,
                TargetInput {
                    name: "Test upstream".into(),
                    url: "http://127.0.0.1:8765".into(),
                    metrics_url: None,
                    engine: Engine::Auto,
                    interval_ms: 500,
                    token: None,
                    enabled: true,
                },
            )
            .unwrap();
        facts
            .save_route(ModelRoute {
                model: "model".into(),
                target_id: target.view.id,
                upstream_model: "fixture".into(),
            })
            .unwrap();
        let key = facts
            .create_key(KeyInput {
                name: "Quota benchmark".into(),
                daily_requests: Some(existing + (CLIENTS * ROUNDS) as i64),
                daily_tokens: None,
            })
            .unwrap();
        let connection = Connection::open(&path).unwrap();
        let day_ms = now_ms().div_euclid(86_400_000) * 86_400_000;
        connection.execute("WITH RECURSIVE seed(n) AS (SELECT 1 WHERE ?1 > 0 UNION ALL SELECT n+1 FROM seed WHERE n<?1)
            INSERT INTO ledger (time,key_id,model,outcome,status,total_tokens)
            SELECT ?2,?3,'model','complete',200,5 FROM seed", params![existing, day_ms, key.key.id]).unwrap();
        // Seed the cache too when exercising the incremental version with the same fixture.
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        if version >= 2 {
            connection
                .execute(
                    "UPDATE keys SET day=?1, requests_used=?2, tokens_used=?2*5 WHERE id=?3",
                    params![day_ms / 86_400_000, existing, key.key.id],
                )
                .unwrap();
        }

        let mut latencies = Vec::with_capacity(CLIENTS * ROUNDS);
        let mut elapsed = 0.0;
        for _ in 0..ROUNDS {
            let barrier = Barrier::new(CLIENTS + 1);
            thread::scope(|scope| {
                let clients: Vec<_> = (0..CLIENTS)
                    .map(|_| {
                        scope.spawn(|| {
                            barrier.wait();
                            let start = Instant::now();
                            let admitted = facts.admit(&key.secret, "model");
                            let latency = start.elapsed().as_secs_f64() * 1_000.0;
                            (latency, admitted)
                        })
                    })
                    .collect();
                let start = Instant::now();
                barrier.wait();
                for client in clients {
                    let (latency, admitted) = client.join().unwrap();
                    assert!(admitted.unwrap().is_ok());
                    latencies.push(latency);
                }
                elapsed += start.elapsed().as_secs_f64();
            });
        }

        let expected = existing + (CLIENTS * ROUNDS) as i64;
        let ledger: i64 = connection
            .query_row(
                "SELECT count(*) FROM ledger WHERE key_id=?1",
                [&key.key.id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(ledger, expected);
        if version >= 2 {
            let used: i64 = connection
                .query_row(
                    "SELECT requests_used FROM keys WHERE id=?1",
                    [&key.key.id],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(used, expected);
        }
        latencies.sort_unstable_by(f64::total_cmp);
        let percentile = |percent: usize| latencies[(latencies.len() * percent).div_ceil(100) - 1];
        println!(
            "version={version} seeded={existing} accepted={} rejected=0 sqlite_errors=0 rps={:.1} admission_ms_p50={:.3} p95={:.3} p99={:.3}",
            latencies.len(),
            latencies.len() as f64 / elapsed,
            percentile(50),
            percentile(95),
            percentile(99)
        );
    }
}
