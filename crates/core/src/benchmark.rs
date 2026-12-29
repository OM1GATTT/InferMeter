use crate::{
    config::{Target, now_ms},
    response::{ResponseReader, is_event_stream},
};
use anyhow::{Result, anyhow, ensure};
use reqwest::{Client, header};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const REPETITIONS: u8 = 3;
const MAX_TOKENS: u32 = 64;

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchmarkInput {
    pub model: String,
    pub settings: String,
    pub cache_condition: CacheCondition,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CacheCondition {
    AsIs,
    ClearedBeforeRun,
}

#[derive(Default, Serialize)]
pub struct BenchmarkHistory {
    pub latest: Option<BenchmarkRun>,
    pub baseline: Option<BenchmarkRun>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchmarkRun {
    pub id: String,
    pub started_at: i64,
    pub service_url: String,
    pub suite_version: u8,
    pub input: BenchmarkInput,
    pub cases: Vec<BenchmarkCase>,
}

#[derive(Deserialize, Serialize)]
pub struct BenchmarkCase {
    pub name: String,
    pub warmup: BenchmarkSample,
    pub samples: Vec<BenchmarkSample>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BenchmarkSample {
    pub first_content_ms: Option<u64>,
    pub duration_ms: u64,
    pub failure: Option<BenchmarkFailure>,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BenchmarkFailure {
    Timeout,
    Connect,
    Http { status: u16 },
    NotStreaming,
    BodyInterrupted,
    ResponseError,
    NoText,
}

#[derive(Default)]
pub(crate) struct BenchmarkJob(Mutex<Option<(String, CancellationToken)>>);

impl BenchmarkJob {
    pub fn start(&self, id: String) -> Result<BenchmarkLease<'_>> {
        let mut active = self.0.lock().map_err(|_| anyhow!("测速状态不可用"))?;
        ensure!(active.is_none(), "已有测速正在运行");
        let cancel = CancellationToken::new();
        *active = Some((id, cancel.clone()));
        Ok(BenchmarkLease { job: self, cancel })
    }

    pub fn cancel(&self, id: &str) -> Result<()> {
        let active = self.0.lock().map_err(|_| anyhow!("测速状态不可用"))?;
        if let Some((running, token)) = active.as_ref()
            && running == id
        {
            token.cancel();
        }
        Ok(())
    }
}

pub(crate) struct BenchmarkLease<'a> {
    job: &'a BenchmarkJob,
    pub cancel: CancellationToken,
}

impl Drop for BenchmarkLease<'_> {
    fn drop(&mut self) {
        *self.job.0.lock().unwrap_or_else(|error| error.into_inner()) = None;
    }
}

pub(crate) async fn measure(
    client: &Client,
    target: &Target,
    mut input: BenchmarkInput,
    cancel: &CancellationToken,
    progress: impl Fn(u8, u8),
) -> Result<Option<BenchmarkRun>> {
    input.model = input.model.trim().to_owned();
    input.settings = input.settings.trim().to_owned();
    ensure!(
        !input.model.is_empty() && input.model.chars().count() <= 256,
        "请填写有效的上游模型名"
    );
    ensure!(
        input.settings.chars().count() <= 120,
        "配置备注最多 120 个字符"
    );

    let started_at = now_ms();
    let short = "Describe one everyday benefit of local inference in two short sentences.";
    let context = "A small observatory logs cloud cover, temperature, and visibility before every nightly calibration. ";
    let long = format!(
        "{}\nSummarize the observatory procedure in two short sentences.",
        context.repeat(128)
    );
    let workloads = [("short", short), ("long", long.as_str())];
    let total = workloads.len() as u8 * (REPETITIONS + 1);
    let mut completed = 0;
    let mut cases = Vec::new();
    progress(completed, total);

    for (name, prompt) in workloads {
        let mut samples = Vec::new();
        for _ in 0..=REPETITIONS {
            let sample = tokio::select! {
                biased;
                _ = cancel.cancelled() => return Ok(None),
                sample = request(client, target, &input.model, prompt) => sample,
            };
            samples.push(sample);
            completed += 1;
            progress(completed, total);
        }
        let warmup = samples.remove(0);
        cases.push(BenchmarkCase {
            name: name.into(),
            warmup,
            samples,
        });
    }
    if cancel.is_cancelled() {
        return Ok(None);
    }
    Ok(Some(BenchmarkRun {
        id: Uuid::new_v4().to_string(),
        started_at,
        service_url: target.view.url.clone(),
        suite_version: 1,
        input,
        cases,
    }))
}

async fn request(client: &Client, target: &Target, model: &str, prompt: &str) -> BenchmarkSample {
    let started = Instant::now();
    let mut request = client
        .post(target.api_url("chat/completions"))
        .header(header::ACCEPT, "text/event-stream")
        .timeout(Duration::from_secs(120))
        .json(&json!({
            "model": model, "stream": true, "temperature": 0, "max_tokens": MAX_TOKENS,
            "messages": [{"role": "user", "content": prompt}],
        }));
    if let Some(token) = &target.token {
        request = request.bearer_auth(token);
    }
    let mut reader = ResponseReader::new(true);
    let failure = read_stream(request, &mut reader, started).await.err();
    BenchmarkSample {
        first_content_ms: reader.first_content_ms,
        duration_ms: started.elapsed().as_millis() as u64,
        failure,
    }
}

async fn read_stream(
    request: reqwest::RequestBuilder,
    reader: &mut ResponseReader,
    started: Instant,
) -> std::result::Result<(), BenchmarkFailure> {
    let mut response = request.send().await.map_err(|error| {
        if error.is_timeout() {
            BenchmarkFailure::Timeout
        } else {
            BenchmarkFailure::Connect
        }
    })?;
    if !response.status().is_success() {
        return Err(BenchmarkFailure::Http {
            status: response.status().as_u16(),
        });
    }
    if !response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(is_event_stream)
    {
        return Err(BenchmarkFailure::NotStreaming);
    }
    while let Some(chunk) = response.chunk().await.map_err(|error| {
        if error.is_timeout() {
            BenchmarkFailure::Timeout
        } else {
            BenchmarkFailure::BodyInterrupted
        }
    })? {
        reader.push(&chunk, started.elapsed().as_millis() as u64);
    }
    reader.complete(started.elapsed().as_millis() as u64);
    if reader.failed {
        return Err(BenchmarkFailure::ResponseError);
    }
    if !reader.terminated {
        return Err(BenchmarkFailure::BodyInterrupted);
    }
    if reader.first_content_ms.is_none() {
        return Err(BenchmarkFailure::NoText);
    }
    Ok(())
}
