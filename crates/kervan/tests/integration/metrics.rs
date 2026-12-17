//! `api.metrics(..)`: the Prometheus text, labels by route template, the guard, startup errors.

use crate::common::each_backend;
use crate::common::schema::{ddl, users};
use kervan::RequestCtx;
use kervan::prelude::*;
use serde_json::json;

async fn scraper_only(ctx: RequestCtx<()>) -> HookResult<RequestCtx<()>> {
    if ctx.req.header("authorization") == Some("Bearer scrape") {
        Ok(ctx)
    } else {
        Err(ApiError::unauthorized("auth.required", "Sign in.").into())
    }
}

#[tokio::test]
async fn counts_by_route_template_behind_the_guard() {
    each_backend(ddl, |t| async move {
        let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
        // A prefix of its own: the counters belong to the process, which other tests share.
        let prefix = format!("/metrics-{}", t.name);
        api.prefix(Box::leak(prefix.clone().into_boxed_str()));
        let users_resource = api.resource("users", &users::TABLE);
        users_resource
            .insert()
            .fillable([users::EMAIL, users::NAME]);
        users_resource.show();
        api.metrics("/metrics").middleware(scraper_only);
        let client = api.build().expect("build").test_client();

        let r = client
            .post(&format!("{prefix}/users"), json!({ "email": "a@x.io", "name": "Ada" }))
            .await;
        assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        let id = r.body["id"].clone();
        assert_eq!(client.get(&format!("{prefix}/users/{id}")).await.status, 200, "[{}]", t.name);
        assert_eq!(client.get(&format!("{prefix}/users/999999")).await.status, 404, "[{}]", t.name);
        assert_eq!(client.get(&format!("{prefix}/nowhere/{id}")).await.status, 404, "[{}]", t.name);

        assert_eq!(client.get(&format!("{prefix}/metrics")).await.status, 401, "[{}]", t.name);
        let m = client
            .with_header("authorization", "Bearer scrape")
            .get(&format!("{prefix}/metrics"))
            .await;
        assert_eq!(m.status, 200, "[{}] {}", t.name, m.text);
        assert!(
            m.header("content-type")
                .unwrap_or_default()
                .starts_with("text/plain; version=0.0.4"),
            "[{}]",
            t.name
        );
        let text = m.text;
        let show = format!("route=\"{prefix}/users/{{id}}\",method=\"GET\"");
        assert!(text.contains(&format!("kervan_requests_total{{{show},status=\"200\"}} 1")), "[{}] {text}", t.name);
        assert!(text.contains(&format!("kervan_requests_total{{{show},status=\"404\"}} 1")), "[{}] {text}", t.name);
        assert!(text.contains(&format!("kervan_request_seconds_count{{{show}}} 2")), "[{}] {text}", t.name);
        assert!(
            text.contains(&format!("kervan_request_seconds_bucket{{{show},le=\"+Inf\"}} 2")),
            "[{}] {text}",
            t.name
        );
        assert!(
            text.contains("kervan_requests_total{route=\"unmatched\",method=\"GET\",status=\"404\"}"),
            "[{}]",
            t.name
        );
        assert!(!text.contains(&format!("{prefix}/users/{id}\"")), "[{}] a raw path became a label", t.name);
        assert!(!text.contains("nowhere"), "[{}] an unmatched path became a label", t.name);
        for name in [
            "kervan_db_pool_connections",
            "kervan_cache_hits_total",
            "kervan_search_queue_depth",
            "kervan_events_running",
        ] {
            assert!(text.contains(&format!("# TYPE {name} ")), "[{}] {name}", t.name);
        }
        t
    })
    .await;
}

#[tokio::test]
async fn an_open_endpoint_needs_a_reason() {
    let errors = |api: Api<()>| api.build().err().map(|e| e.to_string()).unwrap_or_default();

    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    api.metrics("/metrics");
    assert!(errors(api).contains("KERVAN-E102"));

    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    api.metrics("/metrics").public(" ");
    api.metrics("/metrics2")
        .middleware(scraper_only)
        .public("internal");
    assert_eq!(errors(api).matches("KERVAN-E102").count(), 3);

    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    api.metrics("/metrics")
        .public("only reachable inside the cluster network");
    let client = api.build().expect("build").test_client();
    assert_eq!(client.get("/metrics").await.status, 200);
}
