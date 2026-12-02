use crate::facts::{AdmissionDenied, AdmittedRequest, Facts, Usage};
use anyhow::{Context, Result};
use axum::{
    Json, Router,
    body::Body,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use reqwest::Client;
use serde_json::{Value, json};
use std::{
    net::{Ipv4Addr, SocketAddrV4},
    sync::Arc,
    time::Duration,
};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

const USAGE_BUFFER_LIMIT: usize = 2 * 1024 * 1024;
const HOP_HEADER: &str = "x-infermeter-hop";

#[derive(Clone)]
struct Proxy {
    facts: Arc<Facts>,
    client: Client,
}

pub struct GatewayServer {
    pub port: u16,
    stop: CancellationToken,
}

impl Drop for GatewayServer {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

impl GatewayServer {
    pub async fn bind(port: u16) -> Result<TcpListener> {
        TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port))
            .await
            .with_context(|| format!("无法监听 127.0.0.1:{port}"))
    }

    pub fn serve(listener: TcpListener, port: u16, facts: Arc<Facts>, client: Client) -> Self {
        let router = Router::new()
            .route("/api/status", get(admin_status))
            .route("/api/instances", get(admin_instances))
            .route("/api/usage", get(admin_usage))
            .route("/v1/models", get(models))
            .route("/v1/chat/completions", post(chat))
            .route("/v1/completions", post(completions))
            .route("/v1/embeddings", post(embeddings))
            .route("/v1/responses", post(responses))
            .layer(DefaultBodyLimit::max(16 * 1024 * 1024))
            .with_state(Proxy { facts, client });
        let stop = CancellationToken::new();
        let shutdown = stop.clone();
        tokio::spawn(async move {
            if let Err(error) = axum::serve(listener, router)
                .with_graceful_shutdown(shutdown.cancelled_owned())
                .await
            {
                eprintln!("InferMeter gateway: {error}");
            }
        });
        Self { port, stop }
    }
}

async fn admin_status(State(proxy): State<Proxy>, headers: HeaderMap) -> ApiResult {
    authorize_admin(&proxy, &headers)?;
    Ok(Json(proxy.facts.gateway().map_err(internal)?).into_response())
}

async fn admin_instances(State(proxy): State<Proxy>, headers: HeaderMap) -> ApiResult {
    authorize_admin(&proxy, &headers)?;
    let cards = proxy
        .facts
        .targets()
        .map_err(internal)?
        .into_iter()
        .map(|target| target.view)
        .collect::<Vec<_>>();
    Ok(Json(cards).into_response())
}

async fn admin_usage(State(proxy): State<Proxy>, headers: HeaderMap) -> ApiResult {
    authorize_admin(&proxy, &headers)?;
    Ok(Json(proxy.facts.usage().map_err(internal)?).into_response())
}

fn authorize_admin(proxy: &Proxy, headers: &HeaderMap) -> Result<(), ApiError> {
    if !proxy
        .facts
        .authorize_admin(bearer(headers))
        .map_err(internal)?
    {
        return Err(unauthorized());
    }
    Ok(())
}

async fn models(State(proxy): State<Proxy>, headers: HeaderMap) -> ApiResult {
    let token = bearer(&headers).ok_or_else(unauthorized)?;
    if !proxy.facts.authorize_client(token).map_err(internal)? {
        return Err(unauthorized());
    }
    let data = proxy
        .facts
        .routes()
        .map_err(internal)?
        .into_iter()
        .map(|route| json!({"id":route.model,"object":"model","created":0,"owned_by":"infermeter"}))
        .collect::<Vec<_>>();
    Ok(Json(json!({"object":"list","data":data})).into_response())
}

async fn chat(
    State(proxy): State<Proxy>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> ApiResult {
    forward(proxy, headers, body, "chat/completions").await
}

async fn completions(
    State(proxy): State<Proxy>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> ApiResult {
    forward(proxy, headers, body, "completions").await
}

async fn embeddings(
    State(proxy): State<Proxy>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> ApiResult {
    forward(proxy, headers, body, "embeddings").await
}

async fn responses(
    State(proxy): State<Proxy>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> ApiResult {
    forward(proxy, headers, body, "responses").await
}

async fn forward(proxy: Proxy, headers: HeaderMap, mut body: Value, endpoint: &str) -> ApiResult {
    let token = bearer(&headers).ok_or_else(unauthorized)?;
    if headers.contains_key(HOP_HEADER) {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "proxy_loop",
            "InferMeter proxy loop",
        ));
    }
    let model = body
        .get("model")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or(ApiError(
            StatusCode::BAD_REQUEST,
            "invalid_request_error",
            "model is required",
        ))?;
    let AdmittedRequest { id, route, target } =
        match proxy.facts.admit(token, model).map_err(internal)? {
            Ok(request) => request,
            Err(AdmissionDenied::InvalidKey) => return Err(unauthorized()),
            Err(AdmissionDenied::UnknownModel) => {
                return Err(ApiError(
                    StatusCode::NOT_FOUND,
                    "model_not_found",
                    "No route for this model",
                ));
            }
            Err(AdmissionDenied::OverQuota) => {
                return Err(ApiError(
                    StatusCode::TOO_MANY_REQUESTS,
                    "rate_limit_exceeded",
                    "Daily quota reached, or prior token usage is pending or unavailable",
                ));
            }
        };
    let mut ledger = Ledger {
        facts: proxy.facts,
        id,
        usage: Usage::default(),
        status: None,
        finished: false,
    };
    body["model"] = Value::String(route.upstream_model);
    let stream_requested = body.get("stream").and_then(Value::as_bool) == Some(true);
    if endpoint == "chat/completions" && stream_requested && body.get("stream_options").is_none() {
        body["stream_options"] = json!({"include_usage":true});
    }
    let mut request = proxy
        .client
        .post(target.api_url(endpoint))
        .header(HOP_HEADER, "1")
        .header(
            header::ACCEPT,
            if stream_requested {
                "text/event-stream, application/json"
            } else {
                "application/json"
            },
        )
        .timeout(Duration::from_secs(900))
        .json(&body);
    if let Some(token) = target.token {
        request = request.bearer_auth(token);
    }
    let mut upstream = match request.send().await {
        Ok(upstream) => upstream,
        Err(error) => {
            let timeout = error.is_timeout();
            let status = if timeout {
                StatusCode::GATEWAY_TIMEOUT
            } else {
                StatusCode::BAD_GATEWAY
            };
            ledger.status = Some(status.as_u16());
            ledger.finish("upstream_error");
            return Err(ApiError(
                status,
                "upstream_error",
                "Unable to reach upstream model",
            ));
        }
    };
    let status = upstream.status();
    ledger.status = Some(status.as_u16());
    let content_type = upstream
        .headers()
        .get(header::CONTENT_TYPE)
        .cloned()
        .unwrap_or_else(|| header::HeaderValue::from_static("application/json"));
    let stream = content_type
        .to_str()
        .is_ok_and(|value| value.starts_with("text/event-stream"));
    let safe_content_type = if stream {
        header::HeaderValue::from_static("text/event-stream")
    } else {
        header::HeaderValue::from_static("application/json")
    };
    let body = async_stream::stream! {
        let mut usage = UsageReader::new(stream);
        loop {
            match upstream.chunk().await {
                Ok(Some(chunk)) => {
                    usage.push(&chunk);
                    ledger.usage = usage.usage;
                    yield Ok::<_, reqwest::Error>(chunk);
                }
                Ok(None) => {
                    usage.complete();
                    ledger.usage = usage.usage;
                    ledger.finish(if status.is_success() && !usage.failed { "complete" } else { "upstream_error" });
                    break;
                }
                Err(error) => {
                    ledger.finish("upstream_error");
                    yield Err(error);
                    break;
                }
            }
        }
    };
    Ok((
        status,
        [
            (header::CONTENT_TYPE, safe_content_type),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                header::HeaderValue::from_static("nosniff"),
            ),
            (
                header::CACHE_CONTROL,
                header::HeaderValue::from_static("no-store"),
            ),
        ],
        Body::from_stream(body),
    )
        .into_response())
}

struct Ledger {
    facts: Arc<Facts>,
    id: i64,
    usage: Usage,
    status: Option<u16>,
    finished: bool,
}

impl Ledger {
    fn finish(&mut self, outcome: &str) {
        match self.facts.finish(self.id, outcome, self.status, self.usage) {
            Ok(()) => self.finished = true,
            Err(error) => eprintln!("InferMeter ledger: {error}"),
        }
    }
}

impl Drop for Ledger {
    fn drop(&mut self) {
        if !self.finished {
            self.finish("interrupted");
        }
    }
}

struct UsageReader {
    stream: bool,
    buffer: Vec<u8>,
    data: Vec<u8>,
    discard: bool,
    usage: Usage,
    failed: bool,
}

impl UsageReader {
    fn new(stream: bool) -> Self {
        Self {
            stream,
            buffer: Vec::new(),
            data: Vec::new(),
            discard: false,
            usage: Usage::default(),
            failed: false,
        }
    }

    fn push(&mut self, chunk: &[u8]) {
        if !self.stream {
            if self.buffer.len() + chunk.len() > USAGE_BUFFER_LIMIT {
                self.discard = true;
                self.buffer.clear();
            }
            if !self.discard {
                self.buffer.extend(chunk);
            }
            return;
        }
        for line in chunk.split_inclusive(|&byte| byte == b'\n') {
            if self.buffer.len() + line.len() > USAGE_BUFFER_LIMIT {
                self.discard = true;
                self.buffer.clear();
            }
            if !self.discard {
                self.buffer.extend(line);
            }
            if line.ends_with(b"\n") {
                if self.discard {
                    self.data.clear();
                } else {
                    self.process_line();
                }
                self.discard = false;
                self.buffer.clear();
            }
        }
    }

    fn process_line(&mut self) {
        let line = self.buffer.strip_suffix(b"\n").unwrap_or(&self.buffer);
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() {
            self.process_event();
        } else if let Some(value) = line.strip_prefix(b"data:") {
            let value = value.strip_prefix(b" ").unwrap_or(value);
            if self.data.len() + value.len() < USAGE_BUFFER_LIMIT {
                if !self.data.is_empty() {
                    self.data.push(b'\n');
                }
                self.data.extend(value);
            } else {
                self.data.clear();
            }
        }
    }

    fn process_event(&mut self) {
        if let Ok(value) = serde_json::from_slice(&self.data) {
            self.capture(value);
        }
        self.data.clear();
    }

    fn complete(&mut self) {
        if self.stream {
            self.process_line();
            self.process_event();
        } else if let Ok(value) = serde_json::from_slice(&self.buffer) {
            self.capture(value);
        }
    }

    fn capture(&mut self, value: Value) {
        self.failed |= value.get("error").is_some_and(|error| !error.is_null())
            || value.get("type").and_then(Value::as_str) == Some("response.failed");
        let usage = value
            .get("usage")
            .or_else(|| value.pointer("/response/usage"));
        let Some(usage) = usage else { return };
        let count = |field| {
            usage
                .get(field)
                .and_then(Value::as_i64)
                .filter(|v| (0..=1_000_000_000).contains(v))
        };
        let input = count("prompt_tokens").or_else(|| count("input_tokens"));
        let output = count("completion_tokens").or_else(|| count("output_tokens"));
        let total = count("total_tokens").or_else(|| Some(input? + output?));
        if total.is_some() || input.is_some() || output.is_some() {
            self.usage = Usage {
                input,
                output,
                total,
            };
        }
    }
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    let (scheme, secret) = headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .split_once(' ')?;
    (scheme.eq_ignore_ascii_case("bearer") && !secret.is_empty()).then_some(secret)
}

type ApiResult = Result<Response, ApiError>;
struct ApiError(StatusCode, &'static str, &'static str);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.0,
            Json(json!({"error":{"message":self.2,"type":self.1,"code":self.1}})),
        )
            .into_response()
    }
}

fn unauthorized() -> ApiError {
    ApiError(
        StatusCode::UNAUTHORIZED,
        "invalid_api_key",
        "A valid Bearer key is required",
    )
}

fn internal(error: anyhow::Error) -> ApiError {
    eprintln!("InferMeter gateway: {error}");
    ApiError(
        StatusCode::INTERNAL_SERVER_ERROR,
        "internal_error",
        "Gateway storage error",
    )
}
