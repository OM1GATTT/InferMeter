#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod updater;

use infermeter_core::{
    app::{App, Dashboard, GatewayOverview},
    benchmark::{BenchmarkHistory, BenchmarkInput, BenchmarkRun},
    config::{TargetInput, TargetView},
    facts::{GatewayInput, KeyInput, ModelRoute, NewKey, UsageRow},
    probe::{CheckKind, CheckResult},
    series::History,
};
use std::{path::PathBuf, sync::Arc};
use tauri::{Manager, State, async_runtime, ipc::Channel};
use tracing_subscriber::{EnvFilter, filter::filter_fn, prelude::*};

type Desktop<'a> = State<'a, Arc<App>>;
type Reply<T> = Result<T, String>;

fn message(error: anyhow::Error) -> String {
    format!("{error:#}")
}

async fn blocking<T: Send + 'static>(
    app: Desktop<'_>,
    job: impl FnOnce(Arc<App>) -> anyhow::Result<T> + Send + 'static,
) -> Reply<T> {
    let app = app.inner().clone();
    async_runtime::spawn_blocking(move || job(app))
        .await
        .map_err(|error| error.to_string())?
        .map_err(message)
}

#[tauri::command]
async fn dashboard(app: Desktop<'_>) -> Reply<Dashboard> {
    blocking(app, |app| app.dashboard()).await
}

#[tauri::command]
async fn save_target(
    app: Desktop<'_>,
    id: Option<String>,
    input: TargetInput,
) -> Reply<TargetView> {
    blocking(app, move |app| app.save_target(id.as_deref(), input)).await
}

#[tauri::command]
async fn check_target(
    app: Desktop<'_>,
    id: Option<String>,
    input: TargetInput,
    kind: CheckKind,
) -> Reply<CheckResult> {
    app.check_target(id.as_deref(), input, kind)
        .await
        .map_err(message)
}

#[tauri::command]
async fn list_target_models(app: Desktop<'_>, target_id: String) -> Reply<CheckResult> {
    app.list_target_models(&target_id).await.map_err(message)
}

#[tauri::command]
async fn benchmarks(app: Desktop<'_>, target_id: String) -> Reply<BenchmarkHistory> {
    blocking(app, move |app| app.facts.benchmarks(&target_id)).await
}

#[tauri::command]
async fn run_benchmark(
    app: Desktop<'_>,
    id: String,
    target_id: String,
    input: BenchmarkInput,
    progress: Channel<(u8, u8)>,
) -> Reply<Option<BenchmarkRun>> {
    app.run_benchmark(id, &target_id, input, move |done, total| {
        let _ = progress.send((done, total));
    })
    .await
    .map_err(message)
}

#[tauri::command]
async fn cancel_benchmark(app: Desktop<'_>, id: String) -> Reply<()> {
    app.cancel_benchmark(&id).map_err(message)
}

#[tauri::command]
async fn save_baseline(app: Desktop<'_>, target_id: String, run_id: String) -> Reply<()> {
    blocking(app, move |app| app.facts.save_baseline(&target_id, &run_id)).await
}

#[tauri::command]
async fn delete_target(app: Desktop<'_>, id: String) -> Reply<()> {
    blocking(app, move |app| app.delete_target(&id)).await
}

#[tauri::command]
async fn history(
    app: Desktop<'_>,
    id: String,
    start: i64,
    end: i64,
    max_points: usize,
) -> Reply<History> {
    blocking(app, move |app| app.history(&id, start, end, max_points)).await
}

#[tauri::command]
async fn export_raw(
    app: Desktop<'_>,
    id: String,
    start: i64,
    end: i64,
    path: PathBuf,
) -> Reply<i64> {
    blocking(app, move |app| app.export_raw(&id, start, end, &path)).await
}

#[tauri::command]
async fn gateway(app: Desktop<'_>) -> Reply<GatewayOverview> {
    app.gateway().await.map_err(message)
}

#[tauri::command]
async fn export_metrics(
    app: Desktop<'_>,
    id: String,
    start: i64,
    end: i64,
    path: PathBuf,
) -> Reply<()> {
    blocking(app, move |app| app.export_metrics(&id, start, end, &path)).await
}

#[tauri::command]
async fn configure_gateway(app: Desktop<'_>, input: GatewayInput) -> Reply<()> {
    app.set_gateway(input).await.map_err(message)
}

#[tauri::command]
async fn save_route(app: Desktop<'_>, route: ModelRoute) -> Reply<()> {
    blocking(app, move |app| app.facts.save_route(route)).await
}

#[tauri::command]
async fn delete_route(app: Desktop<'_>, model: String) -> Reply<()> {
    blocking(app, move |app| app.facts.delete_route(&model)).await
}

#[tauri::command]
async fn create_key(app: Desktop<'_>, input: KeyInput) -> Reply<NewKey> {
    blocking(app, move |app| app.facts.create_key(input)).await
}

#[tauri::command]
async fn revoke_key(app: Desktop<'_>, id: String) -> Reply<()> {
    blocking(app, move |app| app.facts.revoke_key(&id)).await
}

#[tauri::command]
async fn usage(app: Desktop<'_>) -> Reply<Vec<UsageRow>> {
    blocking(app, |app| app.facts.usage()).await
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|handle| {
            let path = handle.path().app_local_data_dir()?;
            let logs = tracing_appender::rolling::Builder::new()
                .rotation(tracing_appender::rolling::Rotation::DAILY)
                .filename_prefix("infermeter")
                .filename_suffix("jsonl")
                .max_log_files(7)
                .build(path.join("logs"))?;
            let (writer, guard) = tracing_appender::non_blocking(logs);
            let filter =
                EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
            if tracing_subscriber::registry()
                .with(filter)
                .with(
                    tracing_subscriber::fmt::layer()
                        .with_writer(writer)
                        .json()
                        .with_filter(filter_fn(|metadata| {
                            metadata.target().starts_with("infermeter")
                        })),
                )
                .try_init()
                .is_ok()
            {
                handle.manage(guard);
            }
            tracing::info!(version = env!("CARGO_PKG_VERSION"), "desktop starting");
            let app = async_runtime::block_on(App::open(&path))?;
            handle.manage(Arc::new(app));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            dashboard,
            save_target,
            check_target,
            list_target_models,
            benchmarks,
            run_benchmark,
            cancel_benchmark,
            save_baseline,
            delete_target,
            history,
            export_raw,
            export_metrics,
            updater::check_update,
            updater::install_update,
            gateway,
            configure_gateway,
            save_route,
            delete_route,
            create_key,
            revoke_key,
            usage
        ])
        .run(tauri::generate_context!())
        .expect("InferMeter could not start");
}
