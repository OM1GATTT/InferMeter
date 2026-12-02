use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};
use url::Url;
use uuid::Uuid;

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Engine {
    #[default]
    Auto,
    Vllm,
    Sglang,
    Strata,
    Ninfer,
    LlamaCpp,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetInput {
    pub name: String,
    pub url: String,
    pub metrics_url: Option<String>,
    pub engine: Engine,
    pub interval_ms: u64,
    pub token: Option<String>,
    pub enabled: bool,
}

#[derive(Clone)]
pub struct Target {
    pub view: TargetView,
    pub token: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetView {
    pub id: String,
    pub name: String,
    pub url: String,
    pub metrics_url: String,
    pub engine: Engine,
    pub interval_ms: u64,
    pub enabled: bool,
    pub has_token: bool,
}

impl Target {
    pub fn from_input(input: TargetInput, previous: Option<Self>) -> Result<Self> {
        let mut base = parse_url(&input.url)?;
        let supplied_metrics = base.path().trim_end_matches('/').ends_with("/metrics");
        let automatic_metrics = if supplied_metrics {
            base.clone()
        } else {
            let mut metrics = base.clone();
            let path = base_path(&base);
            metrics.set_path(&format!("{path}/metrics"));
            metrics.set_query(None);
            metrics
        };
        let path = base_path(&base);
        base.set_path(&path);
        base.set_query(None);
        let metrics = match input
            .metrics_url
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            Some(url) => parse_url(url)?,
            None => automatic_metrics,
        };
        let name = input.name.trim();
        ensure!(name.chars().count() <= 64, "实例名称最多 64 个字符");
        ensure!(
            (100..=60_000).contains(&input.interval_ms),
            "采集间隔须在 100–60000 ms 之间"
        );
        let id = previous
            .as_ref()
            .map_or_else(|| Uuid::new_v4().to_string(), |t| t.view.id.clone());
        let token = match input.token {
            Some(token) => normalize_token(token)?,
            None => previous.and_then(|t| t.token),
        };
        let hostname = &base[url::Position::BeforeHost..url::Position::AfterPort];
        Ok(Self {
            view: TargetView {
                id,
                name: if name.is_empty() {
                    hostname.to_owned()
                } else {
                    name.to_owned()
                },
                url: base.as_str().trim_end_matches('/').to_owned(),
                metrics_url: metrics.to_string(),
                engine: input.engine,
                interval_ms: input.interval_ms,
                enabled: input.enabled,
                has_token: token.is_some(),
            },
            token,
        })
    }

    pub fn api_url(&self, endpoint: &str) -> String {
        format!("{}/v1/{endpoint}", self.view.url)
    }
}

pub fn normalize_token(token: String) -> Result<Option<String>> {
    let token = token.trim();
    ensure!(
        token.len() <= 4096 && token.bytes().all(|b| b.is_ascii_graphic()),
        "凭据须为有效的 Bearer token"
    );
    Ok((!token.is_empty()).then(|| token.to_owned()))
}

fn parse_url(value: &str) -> Result<Url> {
    use anyhow::Context;
    let url = Url::parse(value.trim()).context("请输入完整的 http:// 或 https:// URL")?;
    ensure!(
        matches!(url.scheme(), "http" | "https")
            && url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none(),
        "URL 必须使用 HTTP(S)，且不能含嵌入式凭据或片段"
    );
    Ok(url)
}

fn base_path(url: &Url) -> String {
    let path = url.path().trim_end_matches('/');
    let path = path
        .strip_suffix("/metrics")
        .unwrap_or(path)
        .trim_end_matches('/');
    path.strip_suffix("/v1").unwrap_or(path).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supports_proxy_prefix_and_explicit_metrics_query() {
        let target = Target::from_input(
            TargetInput {
                name: String::new(),
                url: "http://localhost:8000/proxy/v1/".into(),
                metrics_url: Some("http://localhost:8001/metrics?model=abc".into()),
                engine: Engine::Auto,
                interval_ms: 500,
                token: None,
                enabled: true,
            },
            None,
        )
        .unwrap();
        assert_eq!(target.view.name, "localhost:8000");
        assert_eq!(
            target.view.metrics_url,
            "http://localhost:8001/metrics?model=abc"
        );
        assert_eq!(
            target.api_url("chat/completions"),
            "http://localhost:8000/proxy/v1/chat/completions"
        );
    }
}
