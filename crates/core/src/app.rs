use crate::{
    collector::{Collector, Reading},
    config::{TargetInput, TargetView},
    facts::{ClientKey, Facts, GatewayConfig, GatewayInput, ModelRoute},
    gateway::GatewayServer,
    series::{DuckSeries, History, SeriesStore},
};
use anyhow::{Context, Result, ensure};
use reqwest::{Client, redirect::Policy};
use serde::Serialize;
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

pub struct App {
    pub facts: Arc<Facts>,
    series: Arc<dyn SeriesStore>,
    collector: Mutex<Collector>,
    client: Client,
    gateway: tokio::sync::Mutex<GatewayState>,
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
    error: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GatewayOverview {
    pub config: GatewayConfig,
    pub listening: bool,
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
            error: None,
        };
        if config.enabled {
            match GatewayServer::bind(config.port).await {
                Ok(listener) => {
                    gateway.server = Some(GatewayServer::serve(
                        listener,
                        config.port,
                        facts.clone(),
                        client.clone(),
                    ))
                }
                Err(error) => gateway.error = Some(error.to_string()),
            }
        }
        Ok(Self {
            facts,
            series,
            client,
            collector: Mutex::new(collector),
            gateway: tokio::sync::Mutex::new(gateway),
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
        let raw = self.series.raw(id, start, end)?;
        let parent = path.parent().context("无法确定导出目录")?;
        let mut temporary = tempfile::NamedTempFile::new_in(parent).context("无法创建导出文件")?;
        temporary.write_all(&raw.body).context("无法写入导出文件")?;
        temporary.persist(path).context("无法保存导出文件")?;
        Ok(raw.time)
    }

    pub async fn gateway(&self) -> Result<GatewayOverview> {
        let state = self.gateway.lock().await;
        Ok(GatewayOverview {
            config: self.facts.gateway()?,
            listening: state.server.is_some(),
            error: state.error.clone(),
            routes: self.facts.routes()?,
            keys: self.facts.keys()?,
        })
    }

    pub async fn set_gateway(&self, input: GatewayInput) -> Result<()> {
        let mut state = self.gateway.lock().await;
        ensure!(input.port != 0, "端口须在 1–65535 之间");
        let listener =
            if input.enabled && state.server.as_ref().is_none_or(|s| s.port != input.port) {
                Some(GatewayServer::bind(input.port).await?)
            } else {
                None
            };
        let config = self.facts.set_gateway(input)?;
        if let Some(listener) = listener {
            state.server = Some(GatewayServer::serve(
                listener,
                config.port,
                self.facts.clone(),
                self.client.clone(),
            ));
        } else if !config.enabled {
            state.server = None;
        }
        state.error = None;
        Ok(())
    }
}
