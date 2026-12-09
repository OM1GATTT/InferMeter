use axum::{
    Json, Router,
    http::{StatusCode, header},
    response::IntoResponse,
    routing::{get, post},
};
use infermeter_core::{app::App, config::now_ms};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::{net::TcpListener, task::JoinHandle};

const ADMIN: &str = "fixture-admin-not-an-openai-key";

async fn serve(router: Router) -> (String, tokio::sync::oneshot::Sender<()>, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (stop, stopped) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(async move {
        axum::serve(listener, router)
            .with_graceful_shutdown(async {
                let _ = stopped.await;
            })
            .await
            .unwrap();
    });
    (url, stop, task)
}

async fn chat(Json(body): Json<Value>) -> impl IntoResponse {
    if body["stream"] == true {
        return ([(header::CONTENT_TYPE, "text/event-stream")], "data: {\"choices\":[{\"delta\":{\"content\":\"hello\"}}]}\n\ndata: {\"usage\":{\"total_tokens\":4}}\n\ndata: [DONE]\n\n").into_response();
    }
    Json(json!({"model":body["model"], "usage":{"total_tokens":3}})).into_response()
}

async fn operation(client: &reqwest::Client, root: &str, name: &str, body: Value) -> Value {
    let response = client
        .post(format!("{root}/api/commands/{name}"))
        .bearer_auth(ADMIN)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status();
    let body = response.text().await.unwrap();
    assert_eq!(status, StatusCode::OK, "{name}: {body}");
    serde_json::from_str(&body).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn management_is_authenticated_independent_and_persistent() {
    let temp = tempfile::tempdir().unwrap();
    let web = temp.path().join("dist");
    std::fs::create_dir_all(web.join("assets")).unwrap();
    std::fs::write(
        web.join("index.html"),
        "<html><head></head><body>InferMeter</body></html>",
    )
    .unwrap();
    std::fs::write(web.join("assets/fixture.js"), "export const ready = true;").unwrap();
    let data = temp.path().join("state");
    let (upstream, _stop_upstream, upstream_task) = serve(
        Router::new()
            .route(
                "/metrics",
                get(|| async { "vllm:num_requests_running 3\nfixture_metric 42\n" }),
            )
            .route("/v1/chat/completions", post(chat)),
    )
    .await;
    let app = Arc::new(App::open(&data).await.unwrap());
    let (management, stop_management, management_task) =
        serve(infermeter_server::management(app.clone(), &web, ADMIN).unwrap()).await;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();

    for endpoint in ["/healthz", "/readyz", "/assets/fixture.js"] {
        assert_eq!(
            client
                .get(format!("{management}{endpoint}"))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
    }
    let index = client.get(&management).send().await.unwrap();
    assert!(
        index
            .headers()
            .contains_key(header::CONTENT_SECURITY_POLICY)
    );
    assert!(index.text().await.unwrap().contains("infermeter-server"));
    assert_eq!(
        client
            .get(format!("{management}/api/status"))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        client
            .get(format!("{management}/v1/models"))
            .bearer_auth(ADMIN)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    let gateway = operation(&client, &management, "gateway", json!({})).await;
    assert_eq!(gateway["listening"], false);
    assert_eq!(gateway["config"]["bindHost"], "127.0.0.1");

    let start = now_ms() - 1000;
    let target = operation(
        &client,
        &management,
        "save_target",
        json!({"input":{
            "name":"Fixture", "url":upstream, "engine":"vllm", "intervalMs":100, "enabled":true
        }}),
    )
    .await;
    let id = target["id"].as_str().unwrap();
    let history = tokio::time::timeout(Duration::from_secs(6), async {
        loop {
            let history = operation(
                &client,
                &management,
                "history",
                json!({"id":id,"start":start,"end":now_ms()}),
            )
            .await;
            if !history["points"][4].as_array().unwrap().is_empty() {
                break history;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap();
    assert!(
        history["points"][4]
            .as_array()
            .unwrap()
            .iter()
            .any(|point| point[1] == 3.0)
    );
    let raw = client
        .post(format!("{management}/api/metrics/raw"))
        .bearer_auth(ADMIN)
        .json(&json!({"id":id,"start":start,"end":now_ms()}))
        .send()
        .await
        .unwrap();
    assert_eq!(raw.status(), StatusCode::OK);
    assert!(raw.text().await.unwrap().contains("fixture_metric 42"));
    let benchmark = client.post(format!("{management}/api/benchmarks/run")).bearer_auth(ADMIN)
        .json(&json!({"id":"web-benchmark","targetId":id,"input":{"model":"fixture","settings":"","cacheCondition":"as_is"}}))
        .send().await.unwrap();
    assert_eq!(benchmark.status(), StatusCode::OK);
    let events: Vec<Value> = benchmark
        .text()
        .await
        .unwrap()
        .lines()
        .map(|event| serde_json::from_str(event).unwrap())
        .collect();
    assert!(events.iter().any(|event| event["progress"].is_array()));
    assert_eq!(
        events.last().unwrap()["result"]["cases"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    operation(
        &client,
        &management,
        "save_route",
        json!({"route":{"model":"fixture","targetId":id,"upstreamModel":"model"}}),
    )
    .await;
    let key = operation(
        &client,
        &management,
        "create_key",
        json!({"input":{"name":"Test","dailyRequests":4}}),
    )
    .await;
    let key = key["secret"].as_str().unwrap();
    assert_eq!(
        client
            .get(format!("{management}/api/usage"))
            .bearer_auth(key)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );

    let reserved = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = reserved.local_addr().unwrap().port();
    drop(reserved);
    operation(
        &client,
        &management,
        "configure_gateway",
        json!({"input":{"enabled":true,"port":port,"bindHost":"127.0.0.1"}}),
    )
    .await;
    let gateway = format!("http://127.0.0.1:{port}");
    assert_eq!(
        client
            .get(format!("{gateway}/api/status"))
            .bearer_auth(ADMIN)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        client
            .get(format!("{gateway}/v1/models"))
            .bearer_auth(ADMIN)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    for stream in [false, true] {
        let response = client
            .post(format!("{gateway}/v1/chat/completions"))
            .bearer_auth(key)
            .json(&json!({"model":"fixture","stream":stream}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(response.headers().contains_key("x-request-id"));
        assert!(response.text().await.unwrap().contains(if stream {
            "[DONE]"
        } else {
            "total_tokens"
        }));
    }
    let occupied = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let failed = client.post(format!("{management}/api/commands/configure_gateway")).bearer_auth(ADMIN)
        .json(&json!({"input":{"enabled":true,"port":occupied.local_addr().unwrap().port(),"bindHost":"127.0.0.1"}})).send().await.unwrap();
    assert_eq!(failed.status(), StatusCode::BAD_REQUEST);
    let failed = client.post(format!("{management}/api/commands/configure_gateway")).bearer_auth(ADMIN)
        .json(&json!({"input":{"enabled":true,"port":port,"bindHost":"0.0.0.0","publicBaseUrl":"https://user:password@example.invalid/v1"}})).send().await.unwrap();
    assert_eq!(failed.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        operation(&client, &management, "gateway", json!({})).await["listenAddress"],
        format!("127.0.0.1:{port}")
    );
    assert_eq!(
        client
            .get(format!("{gateway}/v1/models"))
            .bearer_auth(key)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    operation(
        &client,
        &management,
        "configure_gateway",
        json!({"input":{"enabled":true,"port":port,"bindHost":"0.0.0.0"}}),
    )
    .await;

    stop_management.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(5), management_task)
        .await
        .unwrap()
        .unwrap();
    app.shutdown().await;
    drop(app);
    let reopened = App::open(&data).await.unwrap();
    assert_eq!(reopened.dashboard().unwrap().cards[0].target.id, id);
    assert!(!reopened.history(id, start, now_ms(), 100).unwrap().points[4].is_empty());
    assert_eq!(
        reopened
            .gateway()
            .await
            .unwrap()
            .listen_address
            .unwrap()
            .to_string(),
        format!("0.0.0.0:{port}")
    );
    assert_eq!(reopened.facts.usage().unwrap().len(), 2);
    if let Ok(ipv6) = TcpListener::bind("[::1]:0").await {
        let address = ipv6.local_addr().unwrap();
        drop(ipv6);
        reopened
            .set_gateway(infermeter_core::facts::GatewayInput {
                enabled: true,
                port: address.port(),
                bind_host: Some(address.ip()),
                public_base_url: Some("https://gateway.example.test/v1".into()),
                admin_token: None,
            })
            .await
            .unwrap();
        let info = reopened.gateway().await.unwrap();
        assert_eq!(info.listen_address, Some(address));
        assert_eq!(
            info.config.public_base_url.as_deref(),
            Some("https://gateway.example.test/v1")
        );
    }
    reopened.shutdown().await;
    upstream_task.abort();
}
