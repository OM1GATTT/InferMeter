use anyhow::{Context, Result, ensure};
use axum::{
    Json, Router,
    body::Body,
    extract::{DefaultBodyLimit, Path, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use infermeter_core::{
    app::App,
    benchmark::BenchmarkInput,
    config::{TargetInput, TargetView},
    facts::{GatewayConfig, GatewayInput, KeyInput, ModelRoute},
    probe::CheckKind,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{convert::Infallible, io::Seek, path, sync::Arc};
use subtle::ConstantTimeEq;
use tower_http::services::ServeDir;

#[derive(Clone)]
struct Management {
    app: Arc<App>,
    token: [u8; 32],
}

pub fn management(app: Arc<App>, web: &path::Path, token: &str) -> Result<Router> {
    ensure!(
        !token.is_empty()
            && token.len() <= 4096
            && !token.starts_with("sk-im-")
            && token.bytes().all(|byte| byte.is_ascii_graphic()),
        "Invalid management token"
    );
    let index = std::fs::read_to_string(web.join("index.html"))
        .context("Could not open frontend index.html. Build it with npm run build.")?;
    ensure!(index.contains("</head>"), "Invalid frontend index.html");
    let index = index.replacen(
        "</head>",
        "<meta name=\"infermeter-server\" content=\"1\" /></head>",
        1,
    );
    let state = Management {
        app,
        token: Sha256::digest(token.as_bytes()).into(),
    };

    let admin = Router::new()
        .route("/status", get(status))
        .route("/instances", get(instances))
        .route("/usage", get(usage))
        .route("/commands/{name}", post(command))
        .route("/metrics/raw", post(export_raw))
        .route("/metrics/json", post(export_metrics))
        .route("/benchmarks/run", post(run_benchmark))
        .layer(DefaultBodyLimit::max(1024 * 1024))
        .route_layer(middleware::from_fn_with_state(state.clone(), authenticate));
    Ok(Router::new()
        .route("/", get(move || async move { Html(index) }))
        .route("/healthz", get(|| async { StatusCode::OK }))
        .route("/readyz", get(ready))
        .nest("/api", admin)
        .nest_service(
            "/assets",
            ServeDir::new(web.join("assets")).append_index_html_on_directories(false),
        )
        .layer(middleware::from_fn(browser_headers))
        .with_state(state))
}

async fn browser_headers(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static("default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

async fn authenticate(
    State(state): State<Management>,
    headers: HeaderMap,
    request: Request,
    next: Next,
) -> Response {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("Bearer"))
        .map(|(_, token)| Sha256::digest(token.as_bytes()));
    let mut response = if token.is_some_and(|token| bool::from(state.token.ct_eq(token.as_slice())))
    {
        next.run(request).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer")],
            Json(json!({"error":"A valid management token is required"})),
        )
            .into_response()
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn ready(State(state): State<Management>) -> StatusCode {
    if state.app.storage_ready() {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    }
}

async fn status(State(state): State<Management>) -> Reply<GatewayConfig> {
    blocking(state.app, |app| app.facts.gateway())
        .await
        .map(Json)
}

async fn instances(State(state): State<Management>) -> Reply<Vec<TargetView>> {
    blocking(state.app, |app| {
        Ok(app
            .facts
            .targets()?
            .into_iter()
            .map(|target| target.view)
            .collect())
    })
    .await
    .map(Json)
}

async fn usage(State(state): State<Management>) -> Reply<Vec<infermeter_core::facts::UsageRow>> {
    blocking(state.app, |app| app.facts.usage()).await.map(Json)
}

#[derive(Deserialize)]
struct Id {
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TargetId {
    target_id: String,
}

#[derive(Deserialize)]
struct TargetForm {
    id: Option<String>,
    input: TargetInput,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Range {
    id: String,
    start: i64,
    end: i64,
    #[serde(default = "default_max_points")]
    max_points: usize,
}

fn default_max_points() -> usize {
    920
}

async fn command(
    State(state): State<Management>,
    Path(name): Path<String>,
    Json(body): Json<Value>,
) -> Reply<Value> {
    let app = state.app;
    let value = match name.as_str() {
        "gateway" => encode(app.gateway().await.map_err(ApiError::operation)?)?,
        "configure_gateway" => {
            #[derive(Deserialize)]
            struct Config {
                input: GatewayInput,
            }
            let mut args: Config = decode(body)?;
            args.input.admin_token = None;
            app.set_gateway(args.input)
                .await
                .map_err(ApiError::operation)?;
            Value::Null
        }
        "check_target" => {
            #[derive(Deserialize)]
            struct Check {
                #[serde(flatten)]
                target: TargetForm,
                kind: CheckKind,
            }
            let args: Check = decode(body)?;
            encode(
                app.check_target(args.target.id.as_deref(), args.target.input, args.kind)
                    .await
                    .map_err(ApiError::operation)?,
            )?
        }
        "list_target_models" => {
            let args: TargetId = decode(body)?;
            encode(
                app.list_target_models(&args.target_id)
                    .await
                    .map_err(ApiError::operation)?,
            )?
        }
        _ => tokio::task::spawn_blocking(move || sync_command(&app, &name, body))
            .await
            .map_err(|_| ApiError::internal())??,
    };
    Ok(Json(value))
}

fn sync_command(app: &App, name: &str, body: Value) -> Result<Value, ApiError> {
    match name {
        "dashboard" => encode(app.dashboard().map_err(ApiError::operation)?),
        "history" => {
            let args: Range = decode(body)?;
            encode(
                app.history(&args.id, args.start, args.end, args.max_points)
                    .map_err(ApiError::operation)?,
            )
        }
        "save_target" => {
            let args: TargetForm = decode(body)?;
            encode(
                app.save_target(args.id.as_deref(), args.input)
                    .map_err(ApiError::operation)?,
            )
        }
        "delete_target" => {
            let args: Id = decode(body)?;
            encode(app.delete_target(&args.id).map_err(ApiError::operation)?)
        }
        "save_route" => {
            #[derive(Deserialize)]
            struct Route {
                route: ModelRoute,
            }
            let args: Route = decode(body)?;
            encode(
                app.facts
                    .save_route(args.route)
                    .map_err(ApiError::operation)?,
            )
        }
        "delete_route" => {
            #[derive(Deserialize)]
            struct Model {
                model: String,
            }
            let args: Model = decode(body)?;
            encode(
                app.facts
                    .delete_route(&args.model)
                    .map_err(ApiError::operation)?,
            )
        }
        "create_key" => {
            #[derive(Deserialize)]
            struct Key {
                input: KeyInput,
            }
            let args: Key = decode(body)?;
            encode(
                app.facts
                    .create_key(args.input)
                    .map_err(ApiError::operation)?,
            )
        }
        "revoke_key" => {
            let args: Id = decode(body)?;
            encode(
                app.facts
                    .revoke_key(&args.id)
                    .map_err(ApiError::operation)?,
            )
        }
        "usage" => encode(app.facts.usage().map_err(ApiError::operation)?),
        "benchmarks" => {
            let args: TargetId = decode(body)?;
            encode(
                app.facts
                    .benchmarks(&args.target_id)
                    .map_err(ApiError::operation)?,
            )
        }
        "save_baseline" => {
            #[derive(Deserialize)]
            #[serde(rename_all = "camelCase")]
            struct Baseline {
                target_id: String,
                run_id: String,
            }
            let args: Baseline = decode(body)?;
            encode(
                app.facts
                    .save_baseline(&args.target_id, &args.run_id)
                    .map_err(ApiError::operation)?,
            )
        }
        "cancel_benchmark" => {
            let args: Id = decode(body)?;
            encode(
                app.cancel_benchmark(&args.id)
                    .map_err(ApiError::operation)?,
            )
        }
        _ => Err(ApiError(
            StatusCode::NOT_FOUND,
            "Unknown management operation".into(),
        )),
    }
}

async fn export_raw(
    State(state): State<Management>,
    Json(args): Json<Range>,
) -> Result<Response, ApiError> {
    let raw = blocking(state.app, move |app| {
        app.raw_capture(&args.id, args.start, args.end)
    })
    .await?;
    Ok((
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8".to_owned()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"infermeter-{}.prom\"", raw.time),
            ),
            (
                "x-infermeter-scrape-time".parse().expect("valid header"),
                raw.time.to_string(),
            ),
        ],
        raw.body,
    )
        .into_response())
}

async fn export_metrics(
    State(state): State<Management>,
    Json(args): Json<Range>,
) -> Result<Response, ApiError> {
    let (file, size) = blocking(state.app, move |app| {
        let mut file = tempfile::tempfile()?;
        app.write_metrics(&args.id, args.start, args.end, &mut file)?;
        let size = file.stream_position()?;
        file.rewind()?;
        Ok((file, size))
    })
    .await?;
    let stream = tokio_util::io::ReaderStream::new(tokio::fs::File::from_std(file));
    Ok((
        [
            (header::CONTENT_TYPE, "application/json".to_owned()),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"infermeter-metrics.json\"".to_owned(),
            ),
            (header::CONTENT_LENGTH, size.to_string()),
        ],
        Body::from_stream(stream),
    )
        .into_response())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Benchmark {
    id: String,
    target_id: String,
    input: BenchmarkInput,
}

async fn run_benchmark(State(state): State<Management>, Json(args): Json<Benchmark>) -> Response {
    let stream = async_stream::stream! {
        let (progress, mut updates) = tokio::sync::mpsc::unbounded_channel();
        let job = state.app.run_benchmark(args.id, &args.target_id, args.input, move |done, total| { let _ = progress.send((done, total)); });
        tokio::pin!(job);
        loop {
            tokio::select! {
                result = &mut job => {
                    let event = match result {
                        Ok(value) => json!({"result":value}),
                        Err(error) => json!({"error":ApiError::operation(error).1}),
                    };
                    yield Ok::<_, Infallible>(format!("{event}\n"));
                    break;
                }
                update = updates.recv() => {
                    if let Some(value) = update {
                        yield Ok(format!("{}\n", json!({"progress":value})));
                    }
                }
            }
        }
    };
    (
        [
            (header::CONTENT_TYPE, "application/x-ndjson"),
            ("x-accel-buffering".parse().expect("valid header"), "no"),
        ],
        Body::from_stream(stream),
    )
        .into_response()
}

type Reply<T> = Result<Json<T>, ApiError>;

struct ApiError(StatusCode, String);

impl ApiError {
    fn operation(error: anyhow::Error) -> Self {
        Self(StatusCode::BAD_REQUEST, error.to_string())
    }

    fn internal() -> Self {
        tracing::error!("management operation failed");
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Management operation failed".into(),
        )
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}

fn decode<T: DeserializeOwned>(body: Value) -> Result<T, ApiError> {
    serde_json::from_value(body)
        .map_err(|_| ApiError(StatusCode::BAD_REQUEST, "Invalid management request".into()))
}

fn encode(value: impl Serialize) -> Result<Value, ApiError> {
    serde_json::to_value(value).map_err(|_| ApiError::internal())
}

async fn blocking<T: Send + 'static>(
    app: Arc<App>,
    operation: impl FnOnce(&App) -> anyhow::Result<T> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(move || operation(&app))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(ApiError::operation)
}
