use crate::metrics::METRICS;
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, TransactionBehavior, params};

pub(crate) const DAY_MS: i64 = 86_400_000;
const FACTS_VERSION: i64 = 3;
const SERIES_VERSION: i64 = 1;
const INITIAL_FACTS: &str = include_str!("../migrations/sqlite/001_initial.sql");
const INITIAL_BENCHMARKS: &str = include_str!("../migrations/sqlite/001_benchmarks.sql");
const INITIAL_SERIES: &str = include_str!("../migrations/duckdb/001_initial.sql");

pub(crate) fn migrate_facts(connection: &mut Connection, now: i64) -> Result<()> {
    loop {
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let version: i64 = tx.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        ensure!(
            (0..=FACTS_VERSION).contains(&version),
            "Unsupported SQLite schema version {version}"
        );
        if version == FACTS_VERSION {
            return Ok(());
        }
        let next = version + 1;
        match next {
            1 => initialize_facts(&tx).context("SQLite migration 001 failed")?,
            2 => {
                tx.execute_batch(include_str!("../migrations/sqlite/002_quota.sql"))
                    .context("SQLite migration 002 failed")?;
                let day = now.div_euclid(DAY_MS);
                tx.execute(
                    include_str!("../migrations/sqlite/002_quota_backfill.sql"),
                    params![day, day * DAY_MS, (day + 1) * DAY_MS],
                )
                .context("SQLite quota backfill failed")?;
            }
            3 => tx
                .execute_batch(include_str!(
                    "../migrations/sqlite/003_gateway_listener.sql"
                ))
                .context("SQLite migration 003 failed")?,
            _ => unreachable!(),
        }
        tx.pragma_update(None, "user_version", next)?;
        tx.commit()?;
        tracing::info!(database = "sqlite", version = next, "database migrated");
    }
}

fn initialize_facts(connection: &Connection) -> Result<()> {
    let mut statement = connection.prepare("SELECT name FROM sqlite_schema WHERE type='table' AND name NOT GLOB 'sqlite_*' ORDER BY name")?;
    let tables = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if tables.is_empty() {
        connection.execute_batch(INITIAL_FACTS)?;
        connection.execute_batch(INITIAL_BENCHMARKS)?;
        return Ok(());
    }

    let has_benchmarks = tables.first().is_some_and(|table| table == "benchmarks");
    ensure!(
        tables[usize::from(has_benchmarks)..] == ["gateway", "keys", "ledger", "routes", "targets"],
        "Unrecognized unversioned SQLite tables: {}",
        tables.join(", ")
    );
    for (table, expected) in [
        ("targets", &["id", "view", "token"][..]),
        ("gateway", &["id", "enabled", "port", "admin_hash"]),
        ("routes", &["model", "target_id", "upstream_model"]),
        (
            "keys",
            &[
                "id",
                "name",
                "prefix",
                "hash",
                "daily_requests",
                "daily_tokens",
                "revoked",
            ],
        ),
    ] {
        ensure!(
            sqlite_columns(connection, table)? == expected,
            "Unrecognized SQLite table {table}"
        );
    }
    let ledger = sqlite_columns(connection, "ledger")?;
    let original = [
        "id",
        "time",
        "key_id",
        "model",
        "outcome",
        "status",
        "input_tokens",
        "output_tokens",
        "total_tokens",
    ];
    let diagnostics = [
        ("duration_ms", "INTEGER"),
        ("first_content_ms", "INTEGER"),
        ("failure_kind", "TEXT"),
    ];
    ensure!(
        ledger.len() >= original.len()
            && ledger[..original.len()] == original
            && ledger[original.len()..]
                .iter()
                .all(|column| diagnostics.iter().any(|(name, _)| column == name)),
        "Unrecognized SQLite table ledger"
    );
    for (column, data_type) in diagnostics {
        if !ledger.iter().any(|name| name == column) {
            connection.execute(
                &format!("ALTER TABLE ledger ADD COLUMN {column} {data_type}"),
                [],
            )?;
        }
    }
    connection.execute(
        "INSERT INTO gateway (id, enabled, port, admin_hash) VALUES (1, 0, 8765, NULL)
         ON CONFLICT(id) DO NOTHING",
        [],
    )?;
    if has_benchmarks {
        ensure!(
            sqlite_columns(connection, "benchmarks")? == ["target_id", "latest", "baseline"],
            "Unrecognized SQLite table benchmarks"
        );
    } else {
        connection.execute_batch(INITIAL_BENCHMARKS)?;
    }
    Ok(())
}

fn sqlite_columns(connection: &Connection, table: &str) -> Result<Vec<String>> {
    let mut statement =
        connection.prepare("SELECT name FROM pragma_table_info(?1) ORDER BY cid")?;
    let values = statement.query_map([table], |row| row.get(0))?;
    Ok(values.collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn migrate_series(connection: &mut duckdb::Connection) -> Result<()> {
    let tx = connection.transaction()?;
    let tables = {
        let mut statement = tx.prepare(
            "SELECT table_name FROM information_schema.tables
            WHERE table_catalog=current_database() AND table_schema='main' ORDER BY table_name",
        )?;
        statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<duckdb::Result<Vec<_>>>()?
    };
    if tables.iter().any(|table| table == "schema_migrations") {
        let version: i64 = tx.query_row(
            "SELECT COALESCE(MAX(version),0) FROM schema_migrations",
            [],
            |row| row.get(0),
        )?;
        ensure!(
            version == SERIES_VERSION,
            "Unsupported DuckDB schema version {version}"
        );
        return Ok(());
    }
    if tables.is_empty() {
        tx.execute_batch(INITIAL_SERIES)?;
    } else {
        ensure!(
            tables == ["raw_metrics", "rollup_10s", "rollup_60s", "samples"],
            "Unrecognized unversioned DuckDB tables: {}",
            tables.join(", ")
        );
        for table in &tables {
            let mut statement = tx.prepare("SELECT column_name, data_type FROM information_schema.columns
                WHERE table_catalog=current_database() AND table_schema='main' AND table_name=?1 ORDER BY ordinal_position")?;
            let actual = statement
                .query_map([table], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<duckdb::Result<Vec<_>>>()?;
            let mut expected = vec![
                ("target_id".into(), "VARCHAR".into()),
                ("time".into(), "BIGINT".into()),
            ];
            match table.as_str() {
                "raw_metrics" => expected.push(("body".into(), "BLOB".into())),
                "samples" => {
                    expected.extend((0..METRICS).map(|i| (format!("v{i}"), "DOUBLE".into())))
                }
                _ => expected.extend((0..METRICS).flat_map(|i| {
                    [
                        (format!("lo{i}"), "DOUBLE".into()),
                        (format!("hi{i}"), "DOUBLE".into()),
                    ]
                })),
            }
            ensure!(actual == expected, "Unrecognized DuckDB table {table}");
        }
    }
    tx.execute_batch("CREATE TABLE schema_migrations (version BIGINT PRIMARY KEY)")?;
    tx.execute(
        "INSERT INTO schema_migrations VALUES (?1)",
        [SERIES_VERSION],
    )?;
    tx.commit()?;
    tracing::info!(
        database = "duckdb",
        version = SERIES_VERSION,
        "database migrated"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_sqlite_migration_rolls_back_columns_and_can_be_retried() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(INITIAL_FACTS).unwrap();
        connection.execute_batch(INITIAL_BENCHMARKS).unwrap();
        connection
            .execute_batch("PRAGMA user_version=1; ALTER TABLE keys ADD COLUMN missing_usage INT;")
            .unwrap();
        assert!(migrate_facts(&mut connection, 0).is_err());
        assert_eq!(
            connection
                .query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert!(
            !sqlite_columns(&connection, "keys")
                .unwrap()
                .contains(&"day".into())
        );
        connection
            .execute_batch("ALTER TABLE keys DROP COLUMN missing_usage")
            .unwrap();
        migrate_facts(&mut connection, 0).unwrap();
        assert_eq!(
            connection
                .query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            FACTS_VERSION
        );
        connection
            .pragma_update(None, "user_version", FACTS_VERSION + 1)
            .unwrap();
        assert!(
            migrate_facts(&mut connection, 0)
                .unwrap_err()
                .to_string()
                .contains("Unsupported")
        );
    }

    #[test]
    fn sqlite_recognizes_unversioned_benchmarks_and_diagnostic_columns() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(INITIAL_FACTS).unwrap();
        connection.execute_batch(INITIAL_BENCHMARKS).unwrap();
        connection.execute_batch("INSERT INTO targets VALUES ('target','{}',NULL);
            INSERT INTO benchmarks VALUES ('target','latest','baseline');
            INSERT INTO keys(id,name,prefix,hash) VALUES ('key','name','prefix','hash');
            INSERT INTO ledger(id,time,key_id,model,outcome,duration_ms) VALUES (1,0,'key','model','complete',42);").unwrap();
        migrate_facts(&mut connection, 100).unwrap();
        migrate_facts(&mut connection, 100).unwrap();
        assert_eq!(
            connection
                .query_row("SELECT baseline FROM benchmarks", [], |row| row
                    .get::<_, String>(0))
                .unwrap(),
            "baseline"
        );
        assert_eq!(
            connection
                .query_row("SELECT duration_ms FROM ledger", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            42
        );
        assert_eq!(
            connection
                .query_row("SELECT missing_usage FROM keys", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            1
        );
    }

    #[test]
    fn duckdb_adopts_existing_data_and_rejects_future_version() {
        let mut connection = duckdb::Connection::open_in_memory().unwrap();
        connection.execute_batch(INITIAL_SERIES).unwrap();
        connection
            .execute_batch(
                "INSERT INTO samples (target_id,time,v0) VALUES ('target',10,42);
            INSERT INTO rollup_10s (target_id,time,lo0,hi0) VALUES ('target',100,1,42);
            INSERT INTO raw_metrics VALUES ('target',10,'raw'::BLOB);",
            )
            .unwrap();
        migrate_series(&mut connection).unwrap();
        migrate_series(&mut connection).unwrap();
        for (sql, expected) in [
            ("SELECT v0 FROM samples", 42),
            ("SELECT hi0 FROM rollup_10s", 42),
            ("SELECT octet_length(body) FROM raw_metrics", 3),
        ] {
            assert_eq!(
                connection
                    .query_row(sql, [], |row| row.get::<_, i64>(0))
                    .unwrap(),
                expected
            );
        }
        connection
            .execute(
                "INSERT INTO schema_migrations VALUES (?1)",
                [SERIES_VERSION + 1],
            )
            .unwrap();
        assert!(
            migrate_series(&mut connection)
                .unwrap_err()
                .to_string()
                .contains("Unsupported")
        );
    }
}
