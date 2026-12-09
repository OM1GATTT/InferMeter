use anyhow::{Context, Result, ensure};
use infermeter_core::app::App;
use std::{env, net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};
use tokio::net::TcpListener;
use tracing_subscriber::{EnvFilter, filter::filter_fn, prelude::*};

#[tokio::main]
async fn main() -> std::process::ExitCode {
    tracing_subscriber::registry()
        .with(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .with(
            tracing_subscriber::fmt::layer()
                .json()
                .with_filter(filter_fn(|metadata| {
                    metadata.target().starts_with("infermeter")
                })),
        )
        .init();
    if let Err(error) = run().await {
        tracing::error!(reason = %error, "server stopped with an error");
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}

async fn run() -> Result<()> {
    let mut data = env::var_os("INFERMETER_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| "data".into());
    let mut web = env::var_os("INFERMETER_WEB_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| "dist".into());
    let mut bind =
        env::var("INFERMETER_MANAGEMENT_BIND").unwrap_or_else(|_| "127.0.0.1:8750".into());
    let mut args = env::args_os().skip(1);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--help" | "-h") => {
                println!(
                    "infermeter-server [--data-dir PATH] [--web-dir PATH] [--management-bind IP:PORT]\nSet INFERMETER_ADMIN_TOKEN or INFERMETER_ADMIN_TOKEN_FILE before starting."
                );
                return Ok(());
            }
            Some("--data-dir") => data = args.next().context("--data-dir requires a path")?.into(),
            Some("--web-dir") => web = args.next().context("--web-dir requires a path")?.into(),
            Some("--management-bind") => {
                bind = args
                    .next()
                    .and_then(|value| value.into_string().ok())
                    .context("--management-bind requires an IP and port")?
            }
            _ => anyhow::bail!("Unknown option. See --help."),
        }
    }
    let bind: SocketAddr = bind
        .parse()
        .map_err(|_| anyhow::anyhow!("Invalid management listen address"))?;
    ensure!(bind.port() != 0, "Management listen port must be nonzero");
    let token = match (
        env::var("INFERMETER_ADMIN_TOKEN").ok(),
        env::var_os("INFERMETER_ADMIN_TOKEN_FILE"),
    ) {
        (Some(_), Some(_)) => anyhow::bail!("Choose one management token source"),
        (Some(token), None) => token,
        (None, Some(path)) => {
            std::fs::read_to_string(path).context("Could not read management token file")?
        }
        (None, None) => anyhow::bail!("Set INFERMETER_ADMIN_TOKEN or INFERMETER_ADMIN_TOKEN_FILE"),
    };
    // Reserve the management port before starting a persisted model listener.
    let listener = TcpListener::bind(bind)
        .await
        .context("Could not bind the management listener")?;
    let app = Arc::new(
        App::open(&data)
            .await
            .context("Could not open the InferMeter data directory")?,
    );
    let router = infermeter_server::management(app.clone(), &web, token.trim())?;
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let server = axum::serve(listener, router).with_graceful_shutdown(async move {
        let _ = stopped.await;
    });
    let mut task = tokio::spawn(async move { server.await });
    tracing::info!(address = %bind, version = env!("CARGO_PKG_VERSION"), "management server listening");
    tokio::select! {
        result = &mut task => result??,
        signal = shutdown_signal() => {
            signal?;
            tracing::info!("shutdown requested");
            let _ = stop.send(());
            let (result, ()) = tokio::join!(tokio::time::timeout(Duration::from_secs(9), &mut task), app.shutdown());
            match result {
                Ok(result) => result??,
                Err(_) => { task.abort(); tracing::warn!("management shutdown grace period expired"); }
            }
        }
    }
    Ok(())
}

async fn shutdown_signal() -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut terminate = signal(SignalKind::terminate())?;
        tokio::select! {
            result = tokio::signal::ctrl_c() => result,
            _ = terminate.recv() => Ok(()),
        }
    }
    #[cfg(not(unix))]
    tokio::signal::ctrl_c().await
}
