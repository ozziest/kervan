//! TLS to PostgreSQL (rustls). The test server (docker-compose.yml) has TLS on with a
//! self-signed certificate.

use kervan::{Database, Db};

fn url(mode: &str) -> Option<String> {
    if std::env::var("KERVAN_SKIP_POSTGRES").is_ok_and(|v| v == "1") {
        return None;
    }
    let base = std::env::var("KERVAN_TEST_POSTGRES_URL").unwrap_or_else(|_| crate::common::DEFAULT_PG_URL.into());
    let joiner = if base.contains('?') { '&' } else { '?' };
    Some(format!("{base}{joiner}sslmode={mode}"))
}

/// `sslmode=require`: the server itself reports the connection as encrypted.
#[tokio::test]
async fn postgres_connections_can_require_tls() {
    let Some(url) = url("require") else { return };
    let db = Db::new(Database::connect(&url).await.expect("connect with TLS"));
    let rows = db
        .raw("SELECT ssl, version FROM pg_stat_ssl WHERE pid = pg_backend_pid()", [])
        .await
        .expect("pg_stat_ssl");
    assert_eq!(rows[0].get_named("ssl"), Some(&serde_json::json!(true)), "{:?}", rows[0]);
    let version = rows[0]
        .get_named("version")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    assert!(version.starts_with("TLSv1.2") || version.starts_with("TLSv1.3"), "{version}");
}

/// `sslmode=verify-full` checks the certificate: a self-signed one is refused, so nothing is
/// sent to a server that cannot prove who it is.
#[tokio::test]
async fn verify_full_refuses_a_certificate_it_cannot_trust() {
    let Some(url) = url("verify-full") else { return };
    let refused = Database::connect(&url).await;
    let error = refused.err().map(|e| e.to_string()).unwrap_or_default();
    assert!(error.contains("certificate") || error.contains("Certificate"), "refused for another reason: {error}");
}
