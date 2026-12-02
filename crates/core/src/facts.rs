use crate::config::{Target, TargetInput, TargetView, normalize_token, now_ms};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    path::Path,
    sync::{Mutex, MutexGuard},
};
use uuid::Uuid;

const DAY_MS: i64 = 86_400_000;

pub struct Facts(Mutex<Connection>);

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GatewayConfig {
    pub enabled: bool,
    pub port: u16,
    pub has_admin_token: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GatewayInput {
    pub enabled: bool,
    pub port: u16,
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
    pub time: i64,
    pub key_name: String,
    pub model: String,
    pub outcome: String,
    pub status: Option<u16>,
    pub input_tokens: Option<i64>,
    pub output_tokens: Option<i64>,
    pub total_tokens: Option<i64>,
}

#[derive(Default, Clone, Copy)]
pub struct Usage {
    pub input: Option<i64>,
    pub output: Option<i64>,
    pub total: Option<i64>,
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
        let connection = Connection::open(path)?;
        connection.execute_batch("
            PRAGMA journal_mode=WAL;
            PRAGMA foreign_keys=ON;
            PRAGMA busy_timeout=3000;
            CREATE TABLE IF NOT EXISTS targets (
                id TEXT PRIMARY KEY, view TEXT NOT NULL, token TEXT
            );
            CREATE TABLE IF NOT EXISTS gateway (
                id INTEGER PRIMARY KEY CHECK(id=1), enabled INTEGER NOT NULL,
                port INTEGER NOT NULL, admin_hash TEXT
            );
            INSERT OR IGNORE INTO gateway VALUES (1, 0, 8765, NULL);
            CREATE TABLE IF NOT EXISTS routes (
                model TEXT PRIMARY KEY, target_id TEXT NOT NULL REFERENCES targets(id) ON DELETE CASCADE,
                upstream_model TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS keys (
                id TEXT PRIMARY KEY, name TEXT NOT NULL, prefix TEXT NOT NULL, hash TEXT NOT NULL UNIQUE,
                daily_requests INTEGER, daily_tokens INTEGER, revoked INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS ledger (
                id INTEGER PRIMARY KEY, time INTEGER NOT NULL, key_id TEXT NOT NULL REFERENCES keys(id),
                model TEXT NOT NULL, outcome TEXT NOT NULL, status INTEGER,
                input_tokens INTEGER, output_tokens INTEGER, total_tokens INTEGER
            );
            CREATE INDEX IF NOT EXISTS ledger_key_time ON ledger(key_id, time);
            UPDATE ledger SET outcome='interrupted' WHERE outcome='pending';
        ")?;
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
                "SELECT enabled, port, admin_hash IS NOT NULL FROM gateway WHERE id=1",
                [],
                |row| {
                    Ok(GatewayConfig {
                        enabled: row.get(0)?,
                        port: row.get(1)?,
                        has_admin_token: row.get(2)?,
                    })
                },
            )
            .map_err(Into::into)
    }

    pub fn set_gateway(&self, input: GatewayInput) -> Result<GatewayConfig> {
        ensure!(input.port != 0, "端口须在 1–65535 之间");
        let connection = self.connection()?;
        if let Some(token) = input.admin_token {
            let hash = normalize_token(token)?.as_deref().map(secret_hash);
            connection.execute(
                "UPDATE gateway SET enabled=?1, port=?2, admin_hash=?3 WHERE id=1",
                params![input.enabled, input.port, hash],
            )?;
        } else {
            connection.execute(
                "UPDATE gateway SET enabled=?1, port=?2 WHERE id=1",
                params![input.enabled, input.port],
            )?;
        }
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
        let mut connection = self.connection()?;
        let tx = connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let user = tx
            .query_row(
                "SELECT id,daily_requests,daily_tokens FROM keys WHERE hash=?1 AND revoked=0",
                [secret_hash(token)],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<i64>>(1)?,
                        r.get::<_, Option<i64>>(2)?,
                    ))
                },
            )
            .optional()?;
        let Some((key_id, requests_limit, tokens_limit)) = user else {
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
        let now = now_ms();
        if requests_limit.is_some() || tokens_limit.is_some() {
            let (requests, tokens, unsettled): (i64, i64, bool) = tx.query_row(
                "SELECT COUNT(*), COALESCE(SUM(total_tokens),0),
                        COALESCE(MAX(outcome='pending' OR (outcome='complete' AND total_tokens IS NULL)),0)
                 FROM ledger WHERE key_id=?1 AND time>=?2",
                params![key_id, now.div_euclid(DAY_MS) * DAY_MS],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            if requests_limit.is_some_and(|limit| requests >= limit)
                || tokens_limit.is_some_and(|limit| tokens >= limit || unsettled)
            {
                return Ok(Err(AdmissionDenied::OverQuota));
            }
        }
        tx.execute(
            "INSERT INTO ledger (time,key_id,model,outcome) VALUES (?1,?2,?3,'pending')",
            params![now, key_id, model],
        )?;
        let id = tx.last_insert_rowid();
        tx.commit()?;
        Ok(Ok(AdmittedRequest { id, route, target }))
    }

    pub fn finish(&self, id: i64, outcome: &str, status: Option<u16>, usage: Usage) -> Result<()> {
        self.connection()?.execute(
            "UPDATE ledger SET outcome=?2,status=?3,input_tokens=?4,output_tokens=?5,total_tokens=?6 WHERE id=?1 AND outcome='pending'",
            params![id, outcome, status, usage.input, usage.output, usage.total],
        )?;
        Ok(())
    }

    pub fn usage(&self) -> Result<Vec<UsageRow>> {
        let connection = self.connection()?;
        let mut stmt = connection.prepare("SELECT l.time,k.name,l.model,l.outcome,l.status,l.input_tokens,l.output_tokens,l.total_tokens
            FROM ledger l JOIN keys k ON l.key_id=k.id ORDER BY l.id DESC LIMIT 100")?;
        stmt.query_map([], |r| {
            Ok(UsageRow {
                time: r.get(0)?,
                key_name: r.get(1)?,
                model: r.get(2)?,
                outcome: r.get(3)?,
                status: r.get(4)?,
                input_tokens: r.get(5)?,
                output_tokens: r.get(6)?,
                total_tokens: r.get(7)?,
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
