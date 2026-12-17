//! `kervan::otel`: spans and metrics reach an OTLP/HTTP collector; SQL parameters do not;
//! `traceparent` is honored only from a trusted proxy.

use std::sync::{Arc, Mutex};

use crate::common::each_backend;
use crate::common::schema::{ddl, users};
use kervan::ClientIp;
use kervan::prelude::*;
use serde_json::json;
use tracing_subscriber::Layer;
use tracing_subscriber::layer::SubscriberExt;

type Received = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

/// A collector on its own thread and runtime: the exporter's flush blocks the test's thread.
fn collector() -> (u16, Received) {
    let received: Received = Arc::default();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    listener.set_nonblocking(true).expect("nonblocking");
    let store = Arc::clone(&received);
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Runtime::new().expect("runtime");
        runtime.block_on(async move {
            let app = axum::Router::new().fallback(move |uri: axum::http::Uri, body: axum::body::Bytes| {
                let store = Arc::clone(&store);
                async move {
                    store
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .push((uri.path().to_string(), body.to_vec()));
                    ""
                }
            });
            let listener = tokio::net::TcpListener::from_std(listener).expect("listener");
            let _ = axum::serve(listener, app).await;
        });
    });
    (port, received)
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

fn bytes(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex"))
        .collect()
}

#[tokio::test(flavor = "current_thread")]
async fn spans_and_metrics_reach_the_collector() {
    let (port, received) = collector();
    let (layer, guard) = kervan::otel::layer(&format!("http://127.0.0.1:{port}"), "otel-test").expect("otel");
    let subscriber = tracing_subscriber::registry()
        .with(layer.with_filter(tracing_subscriber::EnvFilter::new("info,kervan::sql=debug,kervan::step=debug")));
    let _default = tracing::subscriber::set_default(subscriber);

    let trusted = "4bf92f3577b34da6a3ce929d0e0e4736";
    let foreign = "0af7651916cd43dd8448eb211c80319c";
    each_backend(ddl, |t| async move {
        let config = AppConfig { client_ip: ClientIp::forwarded_for(["10.0.0.0/8"]), ..AppConfig::default() };
        let mut api = Api::new(config, t.db.clone(), ());
        api.prefix("/otel");
        let users_resource = api.resource("users", &users::TABLE);
        users_resource
            .insert()
            .fillable([users::EMAIL, users::NAME]);
        users_resource.show();
        let client = api.build().expect("build").test_client();
        let proxy = client
            .from_peer("10.0.0.1")
            .with_header("traceparent", &format!("00-{trusted}-00f067aa0ba902b7-01"));
        let r = proxy
            .post("/otel/users", json!({ "email": "hidden-value@x.io", "name": "Ada" }))
            .await;
        assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        let stranger = client
            .from_peer("203.0.113.9")
            .with_header("traceparent", &format!("00-{foreign}-00f067aa0ba902b7-01"));
        assert_eq!(
            stranger
                .get(&format!("/otel/users/{}", r.body["id"]))
                .await
                .status,
            200,
            "[{}]",
            t.name
        );
        t
    })
    .await;
    drop(guard); // flushes both exporters

    let received = received.lock().unwrap_or_else(|p| p.into_inner()).clone();
    let traces: Vec<u8> = received
        .iter()
        .filter(|(p, _)| p == "/v1/traces")
        .flat_map(|(_, b)| b.clone())
        .collect();
    let metrics: Vec<u8> = received
        .iter()
        .filter(|(p, _)| p == "/v1/metrics")
        .flat_map(|(_, b)| b.clone())
        .collect();
    assert!(!traces.is_empty(), "no traces arrived: {:?}", received.iter().map(|(p, _)| p).collect::<Vec<_>>());
    assert!(contains(&traces, b"POST /otel/users"), "request span name");
    assert!(contains(&traces, b"GET /otel/users/{id}"), "route template, not the raw path");
    assert!(contains(&traces, b"INSERT INTO"), "SQL span");
    assert!(contains(&traces, b"otel-test"), "service name");
    assert!(!contains(&traces, b"hidden-value"), "a parameter value reached a span");
    assert!(contains(&traces, &bytes(trusted)), "the trusted proxy's trace is continued");
    assert!(!contains(&traces, &bytes(foreign)), "a stranger's traceparent was honored");
    assert!(contains(&metrics, b"kervan_request_seconds"), "the duration histogram");
}
