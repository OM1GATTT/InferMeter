use crate::benchmark::{BenchmarkHistory, BenchmarkRun};
use crate::config::{Target, TargetInput, TargetView, normalize_token, now_ms};
use crate::migrations::{DAY_MS, migrate_facts};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    net::IpAddr,
    path::Path,
    sync::{Mutex, MutexGuard},
};
use uuid::Uuid;

pub struct Facts(Mutex<Connection>);

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GatewayConfig {
    pub enabled: bool,
    pub port: u16,
    pub bind_host: IpAddr,
    pub public_base_url: Option<String>,
    pub has_admin_token: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GatewayInput {
    pub enabled: bool,
    pub port: u16,
    pub bind_host: Option<IpAddr>,
    pub public_base_url: Option<String>,
    pub admin_token: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelRoute {
    pub model: String,
    pub target_id: String,
    pub upstream_model: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyInput {
    pub name: String,
    pub daily_requests: Option<i64>,
    pub daily_tokens: Option<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientKey {
    pub id: String,
    pub name: String,
    pub prefix: String,
    pub daily_requests: Option<i64>,
    pub daily_tokens: Option<i64>,
    pub revoked: bool,
}

#[derive(Serialize)]
pub struct NewKey {
    pub key: ClientKey,
    pub secret: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageRow {
    pub id: i64,
    pub time: i64,
    pub key_name: String,
    pub model: String,
    pub outcome: String,
    pub status: Option<u16>,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub total_tokens: Option<i64>,
    pub duration_ms: Option<i64>,
    pub first_content_ms: Option<i64>,
    pub failure_kind: Option<String>,
}

#[derive(Default, Clone, Copy)]
pub struct Usage {
    pub input: Option<i64>,
    pub output: Option<i64>,
    pub total: Option<i64>,
}

#[derive(Default)]
pub(crate) struct RequestResult {
    pub status: Option<u16>,
    pub usage: Usage,
    pub duration_ms: u64,
    pub first_content_ms: Option<u64>,
}

pub struct AdmittedRequest {
    pub id: i64,
    pub route: ModelRoute,
    pub target: Target,
}

pub enum AdmissionDenied {
    InvalidKey,
    UnknownModel,
    OverQuota,
}

impl Facts {
    pub fn open(path: &Path) -> Result<Self> {
        let mut connection = Connection::open(path)?;
        connection.execute_batch("PRAGMA busy_timeout=3000; PRAGMA foreign_keys=ON;")?;
        migrate_facts(&mut connection, now_ms())?;
        connection.execute_batch("PRAGMA journal_mode=WAL;")?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "UPDATE ledger SET outcome='interrupted',failure_kind='app_restart' WHERE outcome='pending'",
            [],
        )?;
        tx.execute(
            "UPDATE keys SET pending_requests=0 WHERE pending_requests<>0",
            [],
        )?;
        tx.commit()?;
        Ok(Self(Mutex::new(connection)))
    }

    fn connection(&self) -> Result<MutexGuard<'_, Connection>> {
        self.0
            .lock()
            .map_err(|_| anyhow::anyhow!("SQLite 锁已失效"))
    }

    pub fn targets(&self) -> Result<Vec<Target>> {
        let connection = self.connection()?;
        let mut stmt = connection.prepare("SELECT view, token FROM targets ORDER BY rowid")?;
        stmt.query_map([], read_target)?
            .collect::<rusqlite::Result<_>>()
            .map_err(Into::into)
    }

    pub(crate) fn target(&self, id: &str) -> Result<Target> {
        let connection = self.connection()?;
        get_target(&connection, id)
    }

    pub fn benchmarks(&self, target_id: &str) -> Result<BenchmarkHistory> {
        let runs: Option<(String, Option<String>)> = self
            .connection()?
            .query_row(
                "SELECT latest,baseline FROM benchmarks WHERE target_id=?1",
                [target_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((latest, baseline)) = runs else {
            return Ok(BenchmarkHistory::default());
        };
        Ok(BenchmarkHistory {
            latest: Some(serde_json::from_str(&latest)?),
            baseline: baseline.as_deref().map(serde_json::from_str).transpose()?,
        })
    }

    pub(crate) fn save_benchmark(&self, target_id: &str, run: &BenchmarkRun) -> Result<()> {
        self.connection()?.execute(
            "INSERT INTO benchmarks (target_id,latest) VALUES (?1,?2)
             ON CONFLICT(target_id) DO UPDATE SET latest=excluded.latest",
            params![target_id, serde_json::to_string(run)?],
        )?;
        Ok(())
    }

    pub fn save_baseline(&self, target_id: &str, run_id: &str) -> Result<()> {
        let mut connection = self.connection()?;
        let tx = connection.transaction()?;
        let latest: String = tx
            .query_row(
                "SELECT latest FROM benchmarks WHERE target_id=?1",
                [target_id],
                |row| row.get(0),
            )
            .optional()?
            .context("请先完成测速")?;
        let run: BenchmarkRun = serde_json::from_str(&latest)?;
        ensure!(run.id == run_id, "测速结果已更新，请刷新后重试");
        ensure!(
            run.cases
                .iter()
                .all(|case| case.samples.iter().any(|sample| sample.failure.is_none())),
            "短提示和长提示均需至少一次成功才可保存基线"
        );
        tx.execute(
            "UPDATE benchmarks SET baseline=latest WHERE target_id=?1",
            [target_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn save_target(&self, id: Option<&str>, input: TargetInput) -> Result<Target> {
        let connection = self.connection()?;
        let previous = id.map(|id| get_target(&connection, id)).transpose()?;
        let target = Target::from_input(input, previous)?;
        connection.execute(
            "INSERT INTO targets (id, view, token) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET view=excluded.view, token=excluded.token",
            params![
                target.view.id,
                serde_json::to_string(&target.view)?,
                target.token
            ],
        )?;
        Ok(target)
    }

    pub fn delete_target(&self, id: &str) -> Result<()> {
        self.connection()?
            .execute("DELETE FROM targets WHERE id=?1", [id])?;
        Ok(())
    }

    pub fn gateway(&self) -> Result<GatewayConfig> {
        self.connection()?
            .query_row(
                "SELECT enabled, port, bind_host, public_base_url, admin_hash IS NOT NULL FROM gateway WHERE id=1",
                [],
                |row| {
                    Ok(GatewayConfig {
                        enabled: row.get(0)?,
                        port: row.get(1)?,
                        bind_host: row.get::<_, String>(2)?.parse().map_err(|error| {
                            rusqlite::Error::FromSqlConversionFailure(2, rusqlite::types::Type::Text, Box::new(error))
                        })?,
                        public_base_url: row.get(3)?,
                        has_admin_token: row.get(4)?,
                    })
                },
            )
            .map_err(Into::into)
    }

    pub fn set_gateway(&self, input: GatewayInput) -> Result<GatewayConfig> {
        ensure!(input.port != 0, "端口须在 1–65535 之间");
        let host = input.bind_host.map(|host| host.to_string());
        let public_url = input.public_base_url.map(|value| value.trim().to_owned());
        if let Some(value) = public_url.as_deref().filter(|value| !value.is_empty()) {
            let parsed = url::Url::parse(value).context("Invalid public gateway URL")?;
            ensure!(
                matches!(parsed.scheme(), "http" | "https")
                    && parsed.host().is_some()
                    && parsed.username().is_empty()
                    && parsed.password().is_none()
                    && parsed.query().is_none()
                    && parsed.fragment().is_none()
                    && parsed.path().trim_end_matches('/').ends_with("/v1"),
                "Public gateway URL must be an HTTP(S) /v1 endpoint without credentials, query or fragment"
            );
        }
        let update_hash = input.admin_token.is_some();
        let hash = input
            .admin_token
            .map(normalize_token)
            .transpose()?
            .flatten()
            .as_deref()
            .map(secret_hash);
        let connection = self.connection()?;
        connection.execute(
            "UPDATE gateway SET enabled=?1, port=?2, bind_host=COALESCE(?3,bind_host),
             public_base_url=CASE WHEN ?4 IS NULL THEN public_base_url ELSE NULLIF(?4,'') END,
             admin_hash=CASE WHEN ?5 THEN ?6 ELSE admin_hash END WHERE id=1",
            params![
                input.enabled,
                input.port,
                host,
                public_url,
                update_hash,
                hash
            ],
        )?;
        drop(connection);
        self.gateway()
    }

    pub fn authorize_admin(&self, token: Option<&str>) -> Result<bool> {
        use subtle::ConstantTimeEq;
        let hash: Option<String> = self.connection()?.query_row(
            "SELECT admin_hash FROM gateway WHERE id=1",
            [],
            |row| row.get(0),
        )?;
        let Some(hash) = hash else { return Ok(true) };
        Ok(token
            .is_some_and(|token| bool::from(secret_hash(token).as_bytes().ct_eq(hash.as_bytes()))))
    }

    pub fn routes(&self) -> Result<Vec<ModelRoute>> {
        let connection = self.connection()?;
        let mut stmt = connection
            .prepare("SELECT model,target_id,upstream_model FROM routes ORDER BY model")?;
        stmt.query_map([], read_route)?
            .collect::<rusqlite::Result<_>>()
            .map_err(Into::into)
    }

    pub fn save_route(&self, route: ModelRoute) -> Result<()> {
        let model = route.model.trim();
        let upstream = route.upstream_model.trim();
        ensure!(
            !model.is_empty() && model.len() <= 256 && !model.chars().any(char::is_control),
            "请输入有效的网关模型名"
        );
        ensure!(
            !upstream.is_empty()
                && upstream.len() <= 256
                && !upstream.chars().any(char::is_control),
            "请输入有效的上游模型名"
        );
        let connection = self.connection()?;
        get_target(&connection, &route.target_id)?;
        connection.execute("INSERT INTO routes VALUES (?1,?2,?3)
            ON CONFLICT(model) DO UPDATE SET target_id=excluded.target_id, upstream_model=excluded.upstream_model",
            params![model, route.target_id, upstream])?;
        Ok(())
    }

    pub fn delete_route(&self, model: &str) -> Result<()> {
        self.connection()?
            .execute("DELETE FROM routes WHERE model=?1", [model])?;
        Ok(())
    }

    pub fn keys(&self) -> Result<Vec<ClientKey>> {
        let connection = self.connection()?;
        let mut stmt = connection.prepare("SELECT id,name,prefix,daily_requests,daily_tokens,revoked FROM keys ORDER BY rowid DESC")?;
        stmt.query_map([], |row| {
            Ok(ClientKey {
                id: row.get(0)?,
                name: row.get(1)?,
                prefix: row.get(2)?,
                daily_requests: row.get(3)?,
                daily_tokens: row.get(4)?,
                revoked: row.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()
        .map_err(Into::into)
    }

    pub fn create_key(&self, input: KeyInput) -> Result<NewKey> {
        let name = input.name.trim();
        ensure!(
            !name.is_empty() && name.chars().count() <= 64,
            "密钥名称须为 1–64 个字符"
        );
        ensure!(
            input
                .daily_requests
                .is_none_or(|v| (1..=1_000_000_000).contains(&v)),
            "每日请求配额超出范围"
        );
        ensure!(
            input
                .daily_tokens
                .is_none_or(|v| (1..=1_000_000_000_000).contains(&v)),
            "每日 token 配额超出范围"
        );
        let secret = format!(
            "sk-im-{}{}",
            Uuid::new_v4().simple(),
            Uuid::new_v4().simple()
        );
        let key = ClientKey {
            id: Uuid::new_v4().to_string(),
            name: name.to_owned(),
            prefix: secret[..14].to_owned(),
            daily_requests: input.daily_requests,
            daily_tokens: input.daily_tokens,
            revoked: false,
        };
        self.connection()?.execute("INSERT INTO keys (id,name,prefix,hash,daily_requests,daily_tokens) VALUES (?1,?2,?3,?4,?5,?6)",
            params![key.id, key.name, key.prefix, secret_hash(&secret), key.daily_requests, key.daily_tokens])?;
        Ok(NewKey { key, secret })
    }

    pub fn revoke_key(&self, id: &str) -> Result<()> {
        self.connection()?
            .execute("UPDATE keys SET revoked=1 WHERE id=?1", [id])?;
        Ok(())
    }

    pub fn authorize_client(&self, token: &str) -> Result<bool> {
        self.connection()?
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM keys WHERE hash=?1 AND revoked=0)",
                [secret_hash(token)],
                |row| row.get(0),
            )
            .map_err(Into::into)
    }

    pub fn admit(
        &self,
        token: &str,
        model: &str,
    ) -> Result<Result<AdmittedRequest, AdmissionDenied>> {
        self.admit_with_clock(token, model, now_ms)
    }

    fn admit_with_clock(
        &self,
        token: &str,
        model: &str,
        clock: impl FnOnce() -> i64,
    ) -> Result<Result<AdmittedRequest, AdmissionDenied>> {
        let mut connection = self.connection()?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let key_id = tx
            .query_row(
                "SELECT id FROM keys WHERE hash=?1 AND revoked=0",
                [secret_hash(token)],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        let Some(key_id) = key_id else {
            return Ok(Err(AdmissionDenied::InvalidKey));
        };
        let route = tx
            .query_row(
                "SELECT model,target_id,upstream_model FROM routes WHERE model=?1",
                [model],
                read_route,
            )
            .optional()?;
        let Some(route) = route else {
            return Ok(Err(AdmissionDenied::UnknownModel));
        };
        let target = get_target(&tx, &route.target_id)?;
        let now = clock();
        let day = now.div_euclid(DAY_MS);
        tx.execute(
            "UPDATE keys SET day=?2, requests_used=0, tokens_used=0, pending_requests=0, missing_usage=0
             WHERE id=?1 AND (day IS NULL OR day < ?2)",
            params![key_id, day],
        )?;
        let admitted = tx.execute(
            "UPDATE keys SET requests_used=requests_used+1, pending_requests=pending_requests+1
             WHERE id=?1 AND day=?2 AND (daily_requests IS NULL OR requests_used < daily_requests)
               AND (daily_tokens IS NULL OR (tokens_used < daily_tokens AND pending_requests=0 AND missing_usage=0))",
            params![key_id, day],
        )?;
        if admitted == 0 {
            return Ok(Err(AdmissionDenied::OverQuota));
        }
        tx.execute(
            "INSERT INTO ledger (time,key_id,model,outcome) VALUES (?1,?2,?3,'pending')",
            params![now, key_id, model],
        )?;
        let id = tx.last_insert_rowid();
        tx.commit()?;
        Ok(Ok(AdmittedRequest { id, route, target }))
    }

    pub(crate) fn finish(
        &self,
        id: i64,
        outcome: &str,
        failure_kind: Option<&str>,
        result: &RequestResult,
    ) -> Result<()> {
        let mut connection = self.connection()?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let request = tx.query_row(
            "UPDATE ledger SET outcome=?2,status=?3,input_tokens=?4,output_tokens=?5,total_tokens=?6,
                 duration_ms=?7,first_content_ms=?8,failure_kind=?9
             WHERE id=?1 AND outcome='pending' RETURNING key_id,time",
            params![id, outcome, result.status, result.usage.input, result.usage.output, result.usage.total,
                    result.duration_ms as i64, result.first_content_ms.map(|value| value as i64), failure_kind],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
        ).optional()?;
        if let Some((key_id, time)) = request {
            tx.execute(
                "UPDATE keys SET tokens_used=tokens_used+?3, pending_requests=pending_requests-1,
                     missing_usage=MAX(missing_usage,?4) WHERE id=?1 AND day=?2",
                params![
                    key_id,
                    time.div_euclid(DAY_MS),
                    result.usage.total.unwrap_or_default(),
                    outcome == "complete" && result.usage.total.is_none()
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn usage(&self) -> Result<Vec<UsageRow>> {
        let connection = self.connection()?;
        let mut stmt = connection.prepare("SELECT l.id,l.time,k.name,l.model,l.outcome,l.status,l.input_tokens,l.output_tokens,l.total_tokens,
                l.duration_ms,l.first_content_ms,l.failure_kind
            FROM ledger l JOIN keys k ON l.key_id=k.id ORDER BY l.id DESC LIMIT 100")?;
        stmt.query_map([], |r| {
            Ok(UsageRow {
                id: r.get(0)?,
                time: r.get(1)?,
                key_name: r.get(2)?,
                model: r.get(3)?,
                outcome: r.get(4)?,
                status: r.get(5)?,
                input_tokens: r.get(6)?,
                output_tokens: r.get(7)?,
                total_tokens: r.get(8)?,
                duration_ms: r.get(9)?,
                first_content_ms: r.get(10)?,
                failure_kind: r.get(11)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()
        .map_err(Into::into)
    }
}

fn get_target(connection: &Connection, id: &str) -> Result<Target> {
    connection
        .query_row(
            "SELECT view,token FROM targets WHERE id=?1",
            [id],
            read_target,
        )
        .optional()?
        .context("找不到该实例")
}

fn read_target(row: &rusqlite::Row<'_>) -> rusqlite::Result<Target> {
    let json: String = row.get(0)?;
    let view: TargetView = serde_json::from_str(&json).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(error))
    })?;
    Ok(Target {
        view,
        token: row.get(1)?,
    })
}

fn read_route(row: &rusqlite::Row<'_>) -> rusqlite::Result<ModelRoute> {
    Ok(ModelRoute {
        model: row.get(0)?,
        target_id: row.get(1)?,
        upstream_model: row.get(2)?,
    })
}

fn secret_hash(secret: &str) -> String {
    format!("{:x}", Sha256::digest(secret.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_ledger_migrates_without_filling_in_missing_timings() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("legacy.sqlite");
        let legacy = Connection::open(&path).unwrap();
        let time = now_ms();
        legacy.execute_batch("
            CREATE TABLE targets (id TEXT PRIMARY KEY, view TEXT NOT NULL, token TEXT);
            CREATE TABLE gateway (id INTEGER PRIMARY KEY, enabled INTEGER NOT NULL, port INTEGER NOT NULL, admin_hash TEXT);
            INSERT INTO gateway VALUES (1,0,8765,NULL);
            CREATE TABLE routes (model TEXT PRIMARY KEY, target_id TEXT NOT NULL REFERENCES targets(id), upstream_model TEXT NOT NULL);
            CREATE TABLE keys (
                id TEXT PRIMARY KEY, name TEXT NOT NULL, prefix TEXT NOT NULL, hash TEXT NOT NULL UNIQUE,
                daily_requests INTEGER, daily_tokens INTEGER, revoked INTEGER NOT NULL DEFAULT 0
            );
            INSERT INTO keys (id,name,prefix,hash,daily_tokens) VALUES ('key','legacy','prefix','hash',10);
            CREATE TABLE ledger (
                id INTEGER PRIMARY KEY, time INTEGER NOT NULL, key_id TEXT NOT NULL REFERENCES keys(id),
                model TEXT NOT NULL, outcome TEXT NOT NULL, status INTEGER,
                input_tokens INTEGER, output_tokens INTEGER, total_tokens INTEGER
            );
            CREATE INDEX ledger_key_time ON ledger(key_id,time);
        ").unwrap();
        legacy
            .execute(
                "INSERT INTO ledger VALUES (1,?1,'key','model','complete',200,2,3,5),
            (2,?1,'key','model','pending',NULL,NULL,NULL,NULL)",
                [time],
            )
            .unwrap();
        drop(legacy);
        let db = Facts::open(&path).unwrap();
        let rows = db.usage().unwrap();
        assert_eq!(rows[1].total_tokens, Some(5));
        assert_eq!(rows[1].duration_ms, None);
        assert_eq!(rows[1].first_content_ms, None);
        assert_eq!(rows[1].failure_kind, None);
        assert_eq!(rows[0].outcome, "interrupted");
        assert_eq!(rows[0].failure_kind.as_deref(), Some("app_restart"));
        assert_eq!(counters(&db), (2, 5, 0, false));
        drop(db);
        assert_eq!(Facts::open(&path).unwrap().usage().unwrap().len(), 2);
    }

    #[test]
    fn quota_settles_once_and_isolates_requests_across_utc_midnight() {
        use crate::config::Engine;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("facts.sqlite");
        let db = Facts::open(&path).unwrap();
        let target = db
            .save_target(
                None,
                TargetInput {
                    name: "Fixture".into(),
                    url: "http://127.0.0.1:9000".into(),
                    metrics_url: None,
                    engine: Engine::Auto,
                    interval_ms: 500,
                    token: None,
                    enabled: true,
                },
            )
            .unwrap();
        db.save_route(ModelRoute {
            model: "model".into(),
            target_id: target.view.id,
            upstream_model: "fixture".into(),
        })
        .unwrap();
        let key = db
            .create_key(KeyInput {
                name: "client".into(),
                daily_requests: None,
                daily_tokens: Some(10),
            })
            .unwrap();
        let midnight = 2 * DAY_MS;
        let admit = |time| db.admit_with_clock(&key.secret, "model", || time).unwrap();
        let old = admit(midnight - 1).ok().unwrap();
        assert!(matches!(
            admit(midnight - 1),
            Err(AdmissionDenied::OverQuota)
        ));
        let current = admit(midnight).ok().unwrap();
        let six_tokens = RequestResult {
            usage: Usage {
                total: Some(6),
                ..Usage::default()
            },
            ..RequestResult::default()
        };
        db.finish(old.id, "complete", None, &six_tokens).unwrap();
        assert_eq!(counters(&db), (1, 0, 1, false));
        assert!(matches!(admit(midnight), Err(AdmissionDenied::OverQuota)));

        db.connection()
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER fail_settlement BEFORE UPDATE OF tokens_used ON keys
            BEGIN SELECT RAISE(ABORT,'test settlement failure'); END;",
            )
            .unwrap();
        assert!(
            db.finish(current.id, "complete", None, &six_tokens)
                .is_err()
        );
        assert_eq!(db.usage().unwrap()[0].outcome, "pending");
        assert_eq!(counters(&db), (1, 0, 1, false));
        db.connection()
            .unwrap()
            .execute_batch("DROP TRIGGER fail_settlement")
            .unwrap();
        for _ in 0..2 {
            db.finish(current.id, "complete", None, &six_tokens)
                .unwrap();
        }
        assert_eq!(counters(&db), (1, 6, 0, false));

        let timeout = admit(midnight + 1).ok().unwrap();
        db.finish(
            timeout.id,
            "upstream_error",
            Some("timeout"),
            &RequestResult::default(),
        )
        .unwrap();
        let disconnected = admit(midnight + 2).ok().unwrap();
        db.finish(
            disconnected.id,
            "interrupted",
            Some("client_interrupted"),
            &RequestResult::default(),
        )
        .unwrap();
        let missing = admit(midnight + 3).ok().unwrap();
        db.finish(missing.id, "complete", None, &RequestResult::default())
            .unwrap();
        assert_eq!(counters(&db), (4, 6, 0, true));
        assert!(matches!(
            admit(midnight + 4),
            Err(AdmissionDenied::OverQuota)
        ));
        assert!(admit(3 * DAY_MS).is_ok());
        drop(db);
        let reopened = Facts::open(&path).unwrap();
        assert_eq!(
            reopened.usage().unwrap()[0].failure_kind.as_deref(),
            Some("app_restart")
        );
        assert_eq!(counters(&reopened), (1, 0, 0, false));
    }

    fn counters(db: &Facts) -> (i64, i64, i64, bool) {
        db.connection()
            .unwrap()
            .query_row(
                "SELECT requests_used,tokens_used,pending_requests,missing_usage FROM keys",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap()
    }
}
