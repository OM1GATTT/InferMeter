use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::IntoResponse,
    routing::{get, post},
};
use infermeter_core::{
    app::App,
    config::{Engine, TargetInput, now_ms},
    facts::{GatewayInput, KeyInput, ModelRoute},
};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::net::TcpListener;

#[tokio::test(flavor = "multi_thread")]
async fn collects_exports_and_proxies_two_local_instances() {
    let counter = Arc::new(AtomicU64::new(0));
    let upstream = Router::new()
        .route("/{instance}/metrics", get(fixture_metrics))
        .route("/{instance}/v1/chat/completions", post(fixture_chat))
        .with_state(counter.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_url = format!("http://{}", listener.local_addr().unwrap());
    let fixture = tokio::spawn(async { axum::serve(listener, upstream).await.unwrap() });
    let temp = tempfile::tempdir().unwrap();
    let app = App::open(temp.path()).await.unwrap();
    assert!(App::open(temp.path()).await.is_err());

    let started = now_ms() - 1_000;
    let mut ids = Vec::new();
    for instance in ["alpha", "beta"] {
        let target = app
            .save_target(
                None,
                TargetInput {
                    name: instance.into(),
                    url: format!("{upstream_url}/{instance}"),
                    metrics_url: None,
                    engine: Engine::Auto,
                    interval_ms: 100,
                    token: Some("upstream-secret".into()),
                    enabled: true,
                },
            )
            .unwrap();
        ids.push(target.id.clone());
        app.facts
            .save_route(ModelRoute {
                model: format!("local-{instance}"),
                target_id: target.id,
                upstream_model: format!("actual-{instance}"),
            })
            .unwrap();
    }

    let client_key = app
        .facts
        .create_key(KeyInput {
            name: "fixture".into(),
            daily_requests: Some(2),
            daily_tokens: None,
        })
        .unwrap()
        .secret;
    let token_key = app
        .facts
        .create_key(KeyInput {
            name: "token quota".into(),
            daily_requests: None,
            daily_tokens: Some(3),
        })
        .unwrap();
    let port_probe = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = port_probe.local_addr().unwrap().port();
    drop(port_probe);
    app.set_gateway(GatewayInput {
        enabled: true,
        port,
        admin_token: Some("admin-secret".into()),
    })
    .await
    .unwrap();

    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let base = format!("http://127.0.0.1:{port}");
    let models = format!("{base}/v1/models");
    let chat = format!("{base}/v1/chat/completions");
    let unauthenticated = client.get(&models).send().await.unwrap();
    assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);
    let listed = client
        .get(&models)
        .bearer_auth(&client_key)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(listed["data"].as_array().unwrap().len(), 2);
    let admin = format!("{base}/api/status");
    let status = client
        .get(&admin)
        .bearer_auth(&client_key)
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let status = client
        .get(&admin)
        .bearer_auth("admin-secret")
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(status, StatusCode::OK);

    let response = client
        .post(&chat)
        .bearer_auth(&client_key)
        .json(&json!({"model":"local-alpha","messages":[]}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.json::<Value>().await.unwrap()["model"],
        "actual-alpha"
    );
    let stream = client
        .post(&chat)
        .bearer_auth(&client_key)
        .json(&json!({"model":"local-beta","messages":[],"stream":true}))
        .send()
        .await
        .unwrap();
    assert_eq!(stream.status(), StatusCode::OK);
    assert!(stream.text().await.unwrap().contains("data: [DONE]"));
    let blocked = client
        .post(&chat)
        .bearer_auth(&client_key)
        .json(&json!({"model":"local-alpha","messages":[]}))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked.status(), StatusCode::TOO_MANY_REQUESTS);
    let usage = app.facts.usage().unwrap();
    assert_eq!(usage[0].model, "local-beta");
    assert_eq!(usage[0].total_tokens, Some(7));
    assert_eq!(usage[1].total_tokens, Some(5));

    let first = client
        .post(&chat)
        .bearer_auth(&token_key.secret)
        .json(&json!({"model":"local-alpha","messages":[]}))
        .send()
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    first.bytes().await.unwrap();
    let blocked = client
        .post(&chat)
        .bearer_auth(&token_key.secret)
        .json(&json!({"model":"local-alpha","messages":[]}))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked.status(), StatusCode::TOO_MANY_REQUESTS);
    app.facts.revoke_key(&token_key.key.id).unwrap();
    assert_eq!(
        client
            .get(&models)
            .bearer_auth(&token_key.secret)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );

    app.set_gateway(GatewayInput {
        enabled: false,
        port,
        admin_token: None,
    })
    .await
    .unwrap();
    let previous = counter.load(Ordering::Relaxed);
    let export = temp.path().join("capture.prom");
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if counter.load(Ordering::Relaxed) > previous + 3
                && app.export_raw(&ids[0], started, now_ms(), &export).is_ok()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap();
    assert!(
        std::fs::read_to_string(export)
            .unwrap()
            .contains("fixture_extra_metric 42")
    );
    let cards = app.dashboard().unwrap().cards;
    assert!(
        cards
            .iter()
            .all(|card| card.reading.latest.as_ref().unwrap().values[4] == Some(3.0))
    );
    let history = app.history(&ids[0], started, now_ms(), 300).unwrap();
    assert!(history.points[4].iter().any(|point| point.1 == Some(3.0)));
    fixture.abort();
}

async fn fixture_metrics(
    State(counter): State<Arc<AtomicU64>>,
    headers: HeaderMap,
) -> impl IntoResponse {
    if !authorized_upstream(&headers) {
        return (StatusCode::UNAUTHORIZED, String::new());
    }
    let count = counter.fetch_add(1, Ordering::Relaxed);
    (
        StatusCode::OK,
        format!(
            "vllm:generation_tokens_total {count}\nvllm:num_requests_running 3\nfixture_extra_metric 42\n"
        ),
    )
}

async fn fixture_chat(
    Path(instance): Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    let model = format!("actual-{instance}");
    if !authorized_upstream(&headers) || body["model"] != model {
        return StatusCode::BAD_REQUEST.into_response();
    }
    if body["stream"] == true {
        if body["stream_options"]["include_usage"] != true {
            return StatusCode::BAD_REQUEST.into_response();
        }
        let chunks = async_stream::stream! {
            yield Ok::<_, std::convert::Infallible>("data: {\"choices\":[],\"usa");
            yield Ok("ge\":{\"prompt_tokens\":3,\"completion_tokens\":4,\"total_tokens\":7}}\r\n\r\ndata: [DONE]\r\n\r\n");
        };
        return (
            [(header::CONTENT_TYPE, "text/event-stream")],
            axum::body::Body::from_stream(chunks),
        )
            .into_response();
    }
    Json(
        json!({"model": model, "usage":{"prompt_tokens":2,"completion_tokens":3,"total_tokens":5}}),
    )
    .into_response()
}

fn authorized_upstream(headers: &HeaderMap) -> bool {
    headers
        .get(header::AUTHORIZATION)
        .is_some_and(|value| value == "Bearer upstream-secret")
}
