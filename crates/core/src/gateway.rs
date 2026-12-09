use crate::{
    facts::{AdmissionDenied, AdmittedRequest, Facts, RequestResult},
    response::{ResponseReader, is_event_stream},
};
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
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{net::TcpListener, task::JoinHandle};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const HOP_HEADER: &str = "x-infermeter-hop";

#[derive(Clone)]
struct Proxy {
    facts: Arc<Facts>,
    client: Client,
}

pub struct GatewayServer {
    pub address: SocketAddr,
    stop: CancellationToken,
    task: JoinHandle<()>,
}

impl Drop for GatewayServer {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

impl GatewayServer {
    pub(crate) fn stop(&self) {
        self.stop.cancel();
    }

    pub(crate) fn is_finished(&self) -> bool {
        self.task.is_finished()
    }

    pub(crate) async fn drain(&mut self) {
        self.stop();
        if tokio::time::timeout(Duration::from_secs(8), &mut self.task)
            .await
            .is_err()
        {
            self.task.abort();
        }
    }

    pub fn serve(
        listener: TcpListener,
        address: SocketAddr,
        facts: Arc<Facts>,
        client: Client,
    ) -> Self {
        let router = Router::new()
            .route("/v1/models", get(models))
            .route("/v1/chat/completions", post(chat))
            .route("/v1/completions", post(completions))
            .route("/v1/embeddings", post(embeddings))
            .route("/v1/responses", post(responses))
            .layer(DefaultBodyLimit::max(16 * 1024 * 1024))
            .with_state(Proxy { facts, client });
        let stop = CancellationToken::new();
        let shutdown = stop.clone();
        let task = tokio::spawn(async move {
            if axum::serve(listener, router)
                .with_graceful_shutdown(shutdown.cancelled_owned())
                .await
                .is_err()
            {
                tracing::error!(%address, "gateway listener failed");
            }
        });
        tracing::info!(%address, "gateway listening");
        Self {
            address,
            stop,
            task,
        }
    }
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

async fn forward(proxy: Proxy, headers: HeaderMap, body: Value, endpoint: &str) -> ApiResult {
    let request_id = Uuid::new_v4();
    let result = forward_request(proxy, headers, body, endpoint, request_id).await;
    let mut response = match result {
        Ok(response) => response,
        Err(error) => {
            tracing::debug!(%request_id, endpoint, status = error.0.as_u16(), reason = error.1, "gateway request rejected or failed");
            error.into_response()
        }
    };
    response.headers_mut().insert(
        "x-request-id",
        request_id
            .to_string()
            .parse()
            .expect("UUID is a valid header"),
    );
    Ok(response)
}

async fn forward_request(
    proxy: Proxy,
    headers: HeaderMap,
    mut body: Value,
    endpoint: &str,
    request_id: Uuid,
) -> ApiResult {
    let started = Instant::now();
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
    tracing::debug!(%request_id, ledger_id = id, target_id = %target.view.id, endpoint, "gateway request admitted");
    let mut ledger = Ledger {
        facts: proxy.facts,
        id,
        request_id,
        started,
        result: RequestResult::default(),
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
            ledger.result.status = Some(status.as_u16());
            ledger.finish(
                "upstream_error",
                Some(if timeout { "timeout" } else { "connect" }),
            );
            return Err(ApiError(
                status,
                "upstream_error",
                "Unable to reach upstream model",
            ));
        }
    };
    let status = upstream.status();
    ledger.result.status = Some(status.as_u16());
    let content_type = upstream
        .headers()
        .get(header::CONTENT_TYPE)
        .cloned()
        .unwrap_or_else(|| header::HeaderValue::from_static("application/json"));
    let stream = content_type.to_str().is_ok_and(is_event_stream);
    let safe_content_type = if stream {
        header::HeaderValue::from_static("text/event-stream")
    } else {
        header::HeaderValue::from_static("application/json")
    };
    let body = async_stream::stream! {
        let mut reader = ResponseReader::new(stream);
        loop {
            match upstream.chunk().await {
                Ok(Some(chunk)) => {
                    reader.push(&chunk, ledger.elapsed_ms());
                    ledger.result.usage = reader.usage;
                    ledger.result.first_content_ms = reader.first_content_ms;
                    yield Ok::<_, reqwest::Error>(chunk);
                }
                Ok(None) => {
                    reader.complete(ledger.elapsed_ms());
                    ledger.result.usage = reader.usage;
                    ledger.result.first_content_ms = reader.first_content_ms;
                    if !status.is_success() {
                        ledger.finish("upstream_error", Some("http"));
                    } else if reader.failed {
                        ledger.finish("upstream_error", Some("response_error"));
                    } else {
                        ledger.finish("complete", None);
                    }
                    break;
                }
                Err(error) => {
                    ledger.finish("upstream_error", Some(if error.is_timeout() { "timeout" } else { "body_interrupted" }));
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
    request_id: Uuid,
    started: Instant,
    result: RequestResult,
    finished: bool,
}

impl Ledger {
    fn elapsed_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    fn finish(&mut self, outcome: &str, failure_kind: Option<&str>) {
        self.result.duration_ms = self.elapsed_ms();
        match self
            .facts
            .finish(self.id, outcome, failure_kind, &self.result)
        {
            Ok(()) => {
                self.finished = true;
                tracing::info!(request_id = %self.request_id, ledger_id = self.id, status = self.result.status,
                    elapsed_ms = self.result.duration_ms, outcome, failure_kind, "gateway request settled");
            }
            Err(_) => {
                tracing::error!(request_id = %self.request_id, ledger_id = self.id, "gateway settlement failed")
            }
        }
    }
}

impl Drop for Ledger {
    fn drop(&mut self) {
        if !self.finished {
            self.finish("interrupted", Some("client_interrupted"));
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

fn internal(_: anyhow::Error) -> ApiError {
    tracing::error!("gateway storage operation failed");
    ApiError(
        StatusCode::INTERNAL_SERVER_ERROR,
        "internal_error",
        "Gateway storage error",
    )
}
