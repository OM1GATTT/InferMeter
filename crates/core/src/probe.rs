use crate::{
    config::{Engine, Target},
    metrics::{Counters, METRICS, Scrape},
    series::MAX_SCRAPE_BYTES,
};
use reqwest::{Client, RequestBuilder, header::ACCEPT};
use serde::{Deserialize, Serialize};
use std::{
    fmt::{self, Display, Formatter},
    time::{Duration, Instant},
};

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckKind {
    Metrics,
    Models,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EndpointFailure {
    Timeout,
    Connect,
    Http { status: u16 },
    BodyInterrupted,
    TooLarge,
    InvalidBody,
}

impl Display for EndpointFailure {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Timeout => formatter.write_str("请求超时（5 秒）"),
            Self::Connect => formatter.write_str("无法连接端点"),
            Self::Http { status } => write!(formatter, "端点返回 HTTP {status}"),
            Self::BodyInterrupted => formatter.write_str("响应传输中断"),
            Self::TooLarge => formatter.write_str("响应超过大小限制"),
            Self::InvalidBody => formatter.write_str("响应格式无效"),
        }
    }
}

impl std::error::Error for EndpointFailure {}

#[derive(Serialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum CheckResult {
    Metrics {
        duration_ms: u64,
        engine: Engine,
        supported: [bool; METRICS],
    },
    Models {
        duration_ms: u64,
        models: Vec<String>,
    },
    Failed {
        failure: EndpointFailure,
    },
}

pub(crate) async fn check(client: &Client, target: &Target, kind: CheckKind) -> CheckResult {
    let result = match kind {
        CheckKind::Metrics => check_metrics(client, target).await,
        CheckKind::Models => check_models(client, target).await,
    };
    result.unwrap_or_else(|failure| CheckResult::Failed { failure })
}

async fn check_metrics(client: &Client, target: &Target) -> Result<CheckResult, EndpointFailure> {
    let (raw, duration_ms) = scrape_metrics(client, target).await?;
    let parsed =
        Scrape::parse(&raw, target.view.engine).map_err(|_| EndpointFailure::InvalidBody)?;
    let (sample, _) = parsed.normalize(0, &Counters::default(), 0.0);
    Ok(CheckResult::Metrics {
        duration_ms,
        engine: sample.engine,
        supported: sample.supported,
    })
}

pub(crate) async fn scrape_metrics(
    client: &Client,
    target: &Target,
) -> Result<(String, u64), EndpointFailure> {
    let started = Instant::now();
    let request = client
        .get(&target.view.metrics_url)
        .header(ACCEPT, "text/plain");
    let body = read_endpoint(request, target, MAX_SCRAPE_BYTES).await?;
    let text = String::from_utf8(body).map_err(|_| EndpointFailure::InvalidBody)?;
    Ok((text, started.elapsed().as_millis() as u64))
}

#[derive(Deserialize)]
struct ModelList {
    data: Vec<Model>,
}

#[derive(Deserialize)]
struct Model {
    id: String,
}

async fn check_models(client: &Client, target: &Target) -> Result<CheckResult, EndpointFailure> {
    let started = Instant::now();
    let request = client
        .get(target.api_url("models"))
        .header(ACCEPT, "application/json");
    let body = read_endpoint(request, target, 1024 * 1024).await?;
    let list: ModelList =
        serde_json::from_slice(&body).map_err(|_| EndpointFailure::InvalidBody)?;
    let mut models: Vec<_> = list
        .data
        .into_iter()
        .map(|model| model.id)
        .filter(|id| !id.trim().is_empty())
        .collect();
    models.sort_unstable();
    models.dedup();
    Ok(CheckResult::Models {
        duration_ms: started.elapsed().as_millis() as u64,
        models,
    })
}

async fn read_endpoint(
    mut request: RequestBuilder,
    target: &Target,
    limit: usize,
) -> Result<Vec<u8>, EndpointFailure> {
    request = request.timeout(Duration::from_secs(5));
    if let Some(token) = &target.token {
        request = request.bearer_auth(token);
    }
    let mut response = request.send().await.map_err(|error| {
        if error.is_timeout() {
            EndpointFailure::Timeout
        } else {
            EndpointFailure::Connect
        }
    })?;
    if !response.status().is_success() {
        return Err(EndpointFailure::Http {
            status: response.status().as_u16(),
        });
    }
    if response.content_length().unwrap_or(0) > limit as u64 {
        return Err(EndpointFailure::TooLarge);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| {
        if error.is_timeout() {
            EndpointFailure::Timeout
        } else {
            EndpointFailure::BodyInterrupted
        }
    })? {
        if chunk.len() > limit - body.len() {
            return Err(EndpointFailure::TooLarge);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}
