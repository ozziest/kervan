//! `GET /api/health` (`src/routes/health.rs`).

use kervan::serde_json::json;

use crate::common::each_backend;

#[tokio::test]
async fn health_is_a_custom_route() {
    each_backend(|env| async move {
        let r = env.client.get("/api/health").await;
        assert_eq!((r.status, &r.body), (200, &json!({ "status": "ok" })), "[{}]", env.backend);
    })
    .await;
}
