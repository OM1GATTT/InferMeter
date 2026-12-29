use axum::{Json, Router, extract::State, http::StatusCode, routing::post};
use infermeter_core::{
    config::{Engine, TargetInput},
    facts::{Facts, KeyInput, ModelRoute},
    gateway::GatewayServer,
};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    net::TcpListener,
    sync::{Barrier, Notify},
    task::JoinSet,
};

const CLIENTS: usize = 50;

#[derive(Default)]
struct Upstream {
    calls: AtomicUsize,
    arrived: Notify,
    release: Notify,
}

async fn upstream_chat(
    State(upstream): State<Arc<Upstream>>,
    Json(body): Json<Value>,
) -> Json<Value> {
    upstream.calls.fetch_add(1, Ordering::Relaxed);
    if body["hold"] == true {
        upstream.arrived.notify_one();
        upstream.release.notified().await;
    }
    Json(json!({"usage":{"total_tokens":5}}))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fifty_clients_cannot_exceed_request_quota_and_settle_independent_keys() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("facts.sqlite");
    let state = Arc::new(Upstream::default());
    let fixture = Router::new()
        .route("/v1/chat/completions", post(upstream_chat))
        .with_state(state.clone());
    let upstream = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let upstream_url = format!("http://{}", upstream.local_addr().unwrap());
    let upstream_task = tokio::spawn(async move { axum::serve(upstream, fixture).await.unwrap() });

    let facts = Arc::new(Facts::open(&path).unwrap());
    let target = facts
        .save_target(
            None,
            TargetInput {
                name: "Quota fixture".into(),
                url: upstream_url,
                metrics_url: None,
                engine: Engine::Auto,
                interval_ms: 500,
                token: None,
                enabled: true,
            },
        )
        .unwrap();
    facts
        .save_route(ModelRoute {
            model: "test".into(),
            target_id: target.view.id,
            upstream_model: "fixture".into(),
        })
        .unwrap();
    let create_key = |name: &str, requests, tokens| {
        facts
            .create_key(KeyInput {
                name: name.into(),
                daily_requests: requests,
                daily_tokens: tokens,
            })
            .unwrap()
            .secret
    };
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let gateway = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let address = gateway.local_addr().unwrap();
    let _gateway = GatewayServer::serve(gateway, address.port(), facts.clone(), client.clone());
    let endpoint = format!("http://{address}/v1/chat/completions");

    let shared = create_key("request limit", Some(20), None);
    let statuses = wave(&client, &endpoint, vec![shared; CLIENTS]).await;
    assert_eq!(
        (20, 30),
        (
            statuses
                .iter()
                .filter(|&&status| status == StatusCode::OK)
                .count(),
            statuses
                .iter()
                .filter(|&&status| status == StatusCode::TOO_MANY_REQUESTS)
                .count()
        )
    );
    assert_eq!(state.calls.load(Ordering::Relaxed), 20);
    assert_eq!(facts.usage().unwrap().len(), 20);

    let limited = create_key("token limit", None, Some(10));
    let held_request = tokio::spawn(send(
        client.clone(),
        endpoint.clone(),
        limited.clone(),
        true,
    ));
    tokio::time::timeout(Duration::from_secs(10), state.arrived.notified())
        .await
        .unwrap();
    let statuses = wave(&client, &endpoint, vec![limited.clone(); CLIENTS - 1]).await;
    assert!(
        statuses
            .iter()
            .all(|&status| status == StatusCode::TOO_MANY_REQUESTS)
    );
    assert_eq!(state.calls.load(Ordering::Relaxed), 21);
    state.release.notify_one();
    assert_eq!(held_request.await.unwrap(), StatusCode::OK);
    assert_eq!(
        send(client.clone(), endpoint.clone(), limited.clone(), false).await,
        StatusCode::OK
    );
    assert_eq!(
        send(client.clone(), endpoint.clone(), limited, false).await,
        StatusCode::TOO_MANY_REQUESTS
    );

    let keys = (0..CLIENTS)
        .map(|index| create_key(&format!("Client {index}"), None, Some(10)))
        .collect();
    let statuses = wave(&client, &endpoint, keys).await;
    assert!(statuses.iter().all(|&status| status == StatusCode::OK));
    assert_eq!(state.calls.load(Ordering::Relaxed), 72);
    let sqlite = rusqlite::Connection::open(&path).unwrap();
    let totals: (i64, i64, i64) = sqlite
        .query_row(
            "SELECT SUM(requests_used),SUM(tokens_used),SUM(pending_requests) FROM keys",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(totals, (72, 360, 0));
    let mismatches: i64 = sqlite.query_row("SELECT COUNT(*) FROM keys k
        JOIN (SELECT key_id,COUNT(*) AS requests,SUM(total_tokens) AS tokens FROM ledger GROUP BY key_id) l ON l.key_id=k.id
        WHERE k.requests_used<>l.requests OR k.tokens_used<>l.tokens", [], |row| row.get(0)).unwrap();
    assert_eq!(mismatches, 0);
    upstream_task.abort();
}

async fn wave(client: &reqwest::Client, endpoint: &str, keys: Vec<String>) -> Vec<StatusCode> {
    let barrier = Arc::new(Barrier::new(keys.len()));
    let mut tasks = JoinSet::new();
    for key in keys {
        let barrier = barrier.clone();
        let client = client.clone();
        let endpoint = endpoint.to_owned();
        tasks.spawn(async move {
            barrier.wait().await;
            send(client, endpoint, key, false).await
        });
    }
    let mut statuses = Vec::new();
    while let Some(result) = tasks.join_next().await {
        statuses.push(result.unwrap());
    }
    statuses
}

async fn send(client: reqwest::Client, endpoint: String, key: String, hold: bool) -> StatusCode {
    let response = client
        .post(endpoint)
        .bearer_auth(key)
        .json(&json!({"model":"test","messages":[],"hold":hold}))
        .send()
        .await
        .unwrap();
    let status = response.status();
    response.bytes().await.unwrap();
    status
}
