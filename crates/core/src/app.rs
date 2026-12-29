use crate::{
    benchmark::{self, BenchmarkInput, BenchmarkJob, BenchmarkRun},
    collector::{Collector, Reading},
    config::{Target, TargetInput, TargetView},
    facts::{ClientKey, Facts, GatewayConfig, GatewayInput, ModelRoute},
    gateway::GatewayServer,
    probe::{self, CheckKind, CheckResult},
    series::{DuckSeries, History, RawCapture, SeriesStore},
};
use anyhow::{Context, Result, ensure};
use reqwest::{Client, redirect::Policy};
use serde::Serialize;
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    net::SocketAddr,
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use tokio::net::TcpListener;

pub struct App {
    pub facts: Arc<Facts>,
    series: Arc<dyn SeriesStore>,
    collector: Mutex<Collector>,
    client: Client,
    gateway: tokio::sync::Mutex<GatewayState>,
    benchmark: BenchmarkJob,
    _lease: File,
}

#[derive(Serialize)]
pub struct Card {
    pub target: TargetView,
    pub reading: Reading,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Dashboard {
    pub cards: Vec<Card>,
    pub storage_error: Option<String>,
}

struct GatewayState {
    server: Option<GatewayServer>,
    draining: Vec<GatewayServer>,
    stopping: bool,
    error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GatewayOverview {
    pub config: GatewayConfig,
    pub listening: bool,
    pub listen_address: Option<SocketAddr>,
    pub error: Option<String>,
    pub routes: Vec<ModelRoute>,
    pub keys: Vec<ClientKey>,
}

impl App {
    pub async fn open(directory: &Path) -> Result<Self> {
        fs::create_dir_all(directory)?;
        let lease = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(directory.join("infermeter.lock"))?;
        lease
            .try_lock()
            .context("已打开一个 InferMeter 实例，或数据目录不可用")?;
        let facts = Arc::new(Facts::open(&directory.join("facts.sqlite"))?);
        let series = Arc::new(DuckSeries::open(&directory.join("metrics.duckdb"))?);
        let client = Client::builder()
            .redirect(Policy::none())
            .no_proxy()
            .connect_timeout(Duration::from_secs(4))
            .read_timeout(Duration::from_secs(120))
            .user_agent(concat!("InferMeter/", env!("CARGO_PKG_VERSION")))
            .build()?;
        let mut collector = Collector::new(client.clone(), series.clone());
        for target in facts.targets()? {
            collector.replace(target);
        }
        let config = facts.gateway()?;
        let mut gateway = GatewayState {
            server: None,
            draining: Vec::new(),
            stopping: false,
            error: None,
        };
        if config.enabled {
            let address = SocketAddr::new(config.bind_host, config.port);
            match bind_gateway(address, false).await {
                Ok(listener) => {
                    gateway.server = Some(GatewayServer::serve(
                        listener,
                        address,
                        facts.clone(),
                        client.clone(),
                    ))
                }
                Err(error) => {
                    tracing::warn!(%address, "configured gateway could not start");
                    gateway.error = Some(error.to_string());
                }
            }
        }
        Ok(Self {
            facts,
            series,
            client,
            collector: Mutex::new(collector),
            gateway: tokio::sync::Mutex::new(gateway),
            benchmark: BenchmarkJob::default(),
            _lease: lease,
        })
    }

    fn collector(&self) -> Result<MutexGuard<'_, Collector>> {
        self.collector
            .lock()
            .map_err(|_| anyhow::anyhow!("采集器锁已失效"))
    }

    pub fn dashboard(&self) -> Result<Dashboard> {
        let collector = self.collector()?;
        let cards = self
            .facts
            .targets()?
            .into_iter()
            .map(|target| {
                let reading = collector.reading(&target.view.id);
                Card {
                    target: target.view,
                    reading,
                }
            })
            .collect();
        let storage_error = collector
            .storage_error
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        Ok(Dashboard {
            cards,
            storage_error,
        })
    }

    pub fn storage_ready(&self) -> bool {
        self.collector().is_ok_and(|collector| {
            collector
                .storage_error
                .read()
                .is_ok_and(|error| error.is_none())
        })
    }

    pub async fn check_target(
        &self,
        id: Option<&str>,
        input: TargetInput,
        kind: CheckKind,
    ) -> Result<CheckResult> {
        let previous = id.map(|id| self.facts.target(id)).transpose()?;
        let target = Target::from_input(input, previous)?;
        Ok(probe::check(&self.client, &target, kind).await)
    }

    pub async fn list_target_models(&self, target_id: &str) -> Result<CheckResult> {
        let target = self.facts.target(target_id)?;
        Ok(probe::check(&self.client, &target, CheckKind::Models).await)
    }

    pub async fn run_benchmark(
        &self,
        id: String,
        target_id: &str,
        input: BenchmarkInput,
        progress: impl Fn(u8, u8),
    ) -> Result<Option<BenchmarkRun>> {
        let job = self.benchmark.start(id)?;
        let target = self.facts.target(target_id)?;
        let run = benchmark::measure(&self.client, &target, input, &job.cancel, progress).await?;
        if let Some(run) = &run {
            self.facts.save_benchmark(target_id, run)?;
        }
        Ok(run)
    }

    pub fn cancel_benchmark(&self, id: &str) -> Result<()> {
        self.benchmark.cancel(id)
    }

    pub fn save_target(&self, id: Option<&str>, input: TargetInput) -> Result<TargetView> {
        let mut collector = self.collector()?;
        let target = self.facts.save_target(id, input)?;
        let view = target.view.clone();
        collector.replace(target);
        Ok(view)
    }

    pub fn delete_target(&self, id: &str) -> Result<()> {
        let mut collector = self.collector()?;
        self.facts.delete_target(id)?;
        collector.remove(id);
        Ok(())
    }

    pub fn history(&self, id: &str, start: i64, end: i64, max_points: usize) -> Result<History> {
        self.series.history(id, start, end, max_points)
    }

    pub fn export_raw(&self, id: &str, start: i64, end: i64, path: &Path) -> Result<i64> {
        ensure!(path.is_absolute(), "请选择绝对导出路径");
        ensure!(
            path.extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("prom") || ext.eq_ignore_ascii_case("txt")
                }),
            "导出文件须为 .prom 或 .txt"
        );
        let raw = self.raw_capture(id, start, end)?;
        let parent = path.parent().context("无法确定导出目录")?;
        let mut temporary = tempfile::NamedTempFile::new_in(parent).context("无法创建导出文件")?;
        temporary.write_all(&raw.body).context("无法写入导出文件")?;
        temporary.persist(path).context("无法保存导出文件")?;
        Ok(raw.time)
    }

    pub fn raw_capture(&self, id: &str, start: i64, end: i64) -> Result<RawCapture> {
        self.series.raw(id, start, end)
    }

    pub fn write_metrics(
        &self,
        id: &str,
        start: i64,
        end: i64,
        destination: &mut dyn Write,
    ) -> Result<()> {
        let target = self.facts.target(id)?;
        self.series
            .write_metrics(id, target.view.engine, start, end, destination)
    }

    pub fn export_metrics(&self, id: &str, start: i64, end: i64, path: &Path) -> Result<()> {
        ensure!(path.is_absolute(), "请选择绝对导出路径");
        ensure!(
            path.extension()
                .and_then(|value| value.to_str())
                .is_some_and(|value| value.eq_ignore_ascii_case("json")),
            "导出文件须为 .json"
        );
        let parent = path.parent().context("无法确定导出目录")?;
        let mut temporary = tempfile::NamedTempFile::new_in(parent).context("无法创建导出文件")?;
        self.write_metrics(id, start, end, &mut temporary)?;
        temporary.persist(path).context("无法保存导出文件")?;
        Ok(())
    }

    pub async fn gateway(&self) -> Result<GatewayOverview> {
        let state = self.gateway.lock().await;
        let listen_address = state
            .server
            .as_ref()
            .filter(|server| !server.is_finished())
            .map(|server| server.address);
        Ok(GatewayOverview {
            config: self.facts.gateway()?,
            listening: listen_address.is_some(),
            listen_address,
            error: state.error.clone(),
            routes: self.facts.routes()?,
            keys: self.facts.keys()?,
        })
    }

    pub async fn set_gateway(&self, input: GatewayInput) -> Result<()> {
        let mut state = self.gateway.lock().await;
        ensure!(!state.stopping, "InferMeter is stopping");
        ensure!(input.port != 0, "端口须在 1–65535 之间");
        state.draining.retain(|server| !server.is_finished());
        let previous = self.facts.gateway()?;
        let address = SocketAddr::new(input.bind_host.unwrap_or(previous.bind_host), input.port);
        let current = state
            .server
            .as_ref()
            .filter(|server| !server.is_finished())
            .map(|server| server.address);
        let same_port = input.enabled
            && current.is_some_and(|old| old != address && old.port() == address.port());
        if same_port {
            retire_gateway(&mut state);
        }
        let configured = async {
            let listener = if input.enabled && current != Some(address) {
                Some(bind_gateway(address, same_port).await?)
            } else {
                None
            };
            self.facts
                .set_gateway(input)
                .map(|config| (listener, config.enabled))
        }
        .await;
        let (listener, enabled) = match configured {
            Ok(value) => value,
            Err(error) => {
                if let Some(old) = current.filter(|_| same_port) {
                    match bind_gateway(old, true).await {
                        Ok(listener) => {
                            state.server = Some(GatewayServer::serve(
                                listener,
                                old,
                                self.facts.clone(),
                                self.client.clone(),
                            ))
                        }
                        Err(restore) => {
                            state.error = Some(restore.to_string());
                            return Err(error.context(format!(
                                "Previous gateway listener could not be restored: {restore}"
                            )));
                        }
                    }
                }
                return Err(error);
            }
        };
        if let Some(listener) = listener {
            retire_gateway(&mut state);
            state.server = Some(GatewayServer::serve(
                listener,
                address,
                self.facts.clone(),
                self.client.clone(),
            ));
        } else if !enabled {
            retire_gateway(&mut state);
        }
        state.error = None;
        Ok(())
    }

    pub async fn shutdown(&self) {
        let mut state = self.gateway.lock().await;
        state.stopping = true;
        retire_gateway(&mut state);
        let mut pending = tokio::task::JoinSet::new();
        for mut server in state.draining.drain(..) {
            pending.spawn(async move { server.drain().await });
        }
        drop(state);
        let writer = self
            .collector()
            .ok()
            .and_then(|mut collector| collector.stop());
        if let Some(writer) = writer {
            let _ = writer.await;
        }
        while pending.join_next().await.is_some() {}
    }
}

fn retire_gateway(state: &mut GatewayState) {
    if let Some(server) = state.server.take() {
        server.stop();
        state.draining.push(server);
    }
}

async fn bind_gateway(address: SocketAddr, retry: bool) -> Result<TcpListener> {
    let deadline = tokio::time::Instant::now() + Duration::from_millis(400);
    loop {
        match TcpListener::bind(address).await {
            Ok(listener) => return Ok(listener),
            Err(error)
                if retry
                    && error.kind() == std::io::ErrorKind::AddrInUse
                    && tokio::time::Instant::now() < deadline =>
            {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            Err(error) => {
                return Err(error).with_context(|| format!("Unable to listen on {address}"));
            }
        }
    }
}
