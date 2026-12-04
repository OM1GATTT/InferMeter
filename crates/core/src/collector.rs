use crate::{
    config::{Target, now_ms},
    metrics::{Counters, METRICS, Sample, Scrape},
    series::{Capture, MAX_SCRAPE_BYTES, SeriesStore},
};
use anyhow::{Context, Result, ensure};
use reqwest::{Client, header::ACCEPT};
use serde::Serialize;
use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};
use tokio::{sync::mpsc, task::JoinHandle, time::MissedTickBehavior};

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reading {
    pub latest: Option<Sample>,
    pub last_success: Option<i64>,
    pub error: Option<String>,
    pub scrape_ms: Option<u64>,
}

struct Job {
    task: JoinHandle<()>,
    reading: Arc<RwLock<Reading>>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub struct Collector {
    client: Client,
    jobs: HashMap<String, Job>,
    captures: mpsc::Sender<Capture>,
    pub storage_error: Arc<RwLock<Option<String>>>,
}

impl Collector {
    pub fn new(client: Client, store: Arc<dyn SeriesStore>) -> Self {
        let (captures, queue) = mpsc::channel(64);
        let storage_error = Arc::new(RwLock::new(None));
        tokio::spawn(write_batches(store, queue, storage_error.clone()));
        Self {
            client,
            jobs: HashMap::new(),
            captures,
            storage_error,
        }
    }

    pub fn replace(&mut self, target: Target) {
        let id = target.view.id.clone();
        self.remove(&id);
        if target.view.enabled {
            let reading = Arc::new(RwLock::new(Reading::default()));
            let task = tokio::spawn(poll_target(
                self.client.clone(),
                target,
                reading.clone(),
                self.captures.clone(),
            ));
            self.jobs.insert(id, Job { task, reading });
        }
    }

    pub fn remove(&mut self, id: &str) {
        self.jobs.remove(id);
    }

    pub fn reading(&self, id: &str) -> Reading {
        self.jobs
            .get(id)
            .map(|job| {
                job.reading
                    .read()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone()
            })
            .unwrap_or_default()
    }
}

async fn poll_target(
    client: Client,
    target: Target,
    reading: Arc<RwLock<Reading>>,
    captures: mpsc::Sender<Capture>,
) {
    let mut interval = tokio::time::interval(Duration::from_millis(target.view.interval_ms));
    interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut previous = Counters::default();
    let mut previous_time = None::<Instant>;
    let mut offline = false;
    loop {
        interval.tick().await;
        let begin = Instant::now();
        let response = scrape(&client, &target).await;
        let timestamp = now_ms();
        let result = response.and_then(|(raw, duration)| {
            let parsed = Scrape::parse(&raw, target.view.engine)?;
            let elapsed =
                previous_time.map_or(0.0, |before| begin.duration_since(before).as_secs_f64());
            let (sample, counters) = parsed.normalize(timestamp, &previous, elapsed);
            Ok((raw, duration, sample, counters))
        });
        let capture = match result {
            Ok((raw, duration, sample, counters)) => {
                previous_time = Some(begin);
                previous = counters;
                offline = false;
                let mut reading = reading.write().unwrap_or_else(|p| p.into_inner());
                *reading = Reading {
                    latest: Some(sample.clone()),
                    last_success: Some(timestamp),
                    error: None,
                    scrape_ms: Some(duration),
                };
                Some(Capture {
                    target_id: target.view.id.clone(),
                    sample,
                    raw: Some(raw.into_bytes()),
                })
            }
            Err(error) => {
                set_error(&reading, error.to_string());
                previous = Counters::default();
                previous_time = None;
                let gap = (!offline).then(|| Capture {
                    target_id: target.view.id.clone(),
                    sample: Sample {
                        time: timestamp,
                        engine: target.view.engine,
                        values: [None; METRICS],
                        supported: [false; METRICS],
                    },
                    raw: None,
                });
                offline = true;
                gap
            }
        };
        if let Some(capture) = capture
            && captures.send(capture).await.is_err()
        {
            return;
        }
    }
}

fn set_error(reading: &RwLock<Reading>, error: String) {
    reading.write().unwrap_or_else(|p| p.into_inner()).error = Some(error);
}

async fn scrape(client: &Client, target: &Target) -> Result<(String, u64)> {
    let begin = Instant::now();
    let mut request = client
        .get(&target.view.metrics_url)
        .header(ACCEPT, "text/plain")
        .timeout(Duration::from_secs(5));
    if let Some(token) = &target.token {
        request = request.bearer_auth(token);
    }
    let mut response = request.send().await.map_err(|error| {
        if error.is_timeout() {
            anyhow::anyhow!("抓取超时（5 秒）")
        } else {
            anyhow::anyhow!("无法连接指标端点")
        }
    })?;
    ensure!(
        response.status().is_success(),
        "指标端点返回 HTTP {}",
        response.status().as_u16()
    );
    ensure!(
        response.content_length().unwrap_or(0) <= MAX_SCRAPE_BYTES as u64,
        "指标响应超过 4 MiB"
    );
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| anyhow::anyhow!("指标响应中断或超时"))?
    {
        ensure!(
            chunk.len() <= MAX_SCRAPE_BYTES - body.len(),
            "指标响应超过 4 MiB"
        );
        body.extend_from_slice(&chunk);
    }
    let text = String::from_utf8(body).context("指标响应须为 UTF-8 文本")?;
    Ok((text, begin.elapsed().as_millis() as u64))
}

async fn write_batches(
    store: Arc<dyn SeriesStore>,
    mut queue: mpsc::Receiver<Capture>,
    error: Arc<RwLock<Option<String>>>,
) {
    let mut maintenance = tokio::time::interval(Duration::from_secs(1_800));
    maintenance.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut maintenance_error = None;
    loop {
        let db = store.clone();
        let result = tokio::select! {
            biased;
            _ = maintenance.tick() => {
                maintenance_error = tokio::task::spawn_blocking(move || db.maintain(now_ms())).await
                    .map(|result| result.err().map(|error| format!("时序库清理失败：{error}")))
                    .unwrap_or_else(|error| Some(format!("时序库清理任务失败：{error}")));
                maintenance_error.clone()
            }
            first = queue.recv() => {
                let Some(first) = first else { return };
                let mut batch = vec![first];
                let deadline = tokio::time::Instant::now() + Duration::from_millis(200);
                while batch.len() < 32 {
                    match tokio::time::timeout_at(deadline, queue.recv()).await {
                        Ok(Some(capture)) => batch.push(capture),
                        _ => break,
                    }
                }
                match tokio::task::spawn_blocking(move || db.append(&batch)).await {
                    Ok(Ok(())) => maintenance_error.clone(),
                    Ok(Err(error)) => Some(format!("时序库写入失败：{error}")),
                    Err(error) => Some(format!("时序库写入任务失败：{error}")),
                }
            }
        };
        *error.write().unwrap_or_else(|p| p.into_inner()) = result;
    }
}
