mod app;
mod cache;
mod kit;
mod middlewares;
mod migrate;
mod routes;
mod schema;
mod search;
mod services;
mod shared;
mod tables;

use std::net::SocketAddr;
use std::sync::Arc;

use kit::db::{Db, select_all};
use kit::search::{MemoryEngine, OpenSearch, SearchEngine};
use schema::POSTS;

fn env(name: &str) -> Result<String, Box<dyn std::error::Error>> {
    std::env::var(name).map_err(|_| format!("{name} is not set").into())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    dotenvy::dotenv().ok();
    tracing_subscriber::fmt()
        .with_env_filter(std::env::var("RUST_LOG").unwrap_or_else(|_| "info".into()))
        .init();
    let db = Db::connect(&env("DATABASE_URL")?).await?;

    // `cargo run -- migrate` applies migrations/<backend>/*.sql and exits.
    if std::env::args().nth(1).as_deref() == Some("migrate") {
        return Ok(migrate::run(&db).await?);
    }

    // OpenSearch when SEARCH_URL is set. Otherwise an index in this process: empty at every start,
    // so it is rebuilt from the database below.
    let search_url = std::env::var("SEARCH_URL").unwrap_or_default();
    let search: Arc<dyn SearchEngine> = if search_url.is_empty() {
        Arc::new(MemoryEngine::default())
    } else {
        Arc::new(OpenSearch::new(&search_url, "golden"))
    };
    search.ensure_index(&search::POSTS_INDEX).await?;
    if search_url.is_empty() {
        let mut stmt = select_all(&POSTS);
        stmt.and_where(kit::db::col("posts", "deleted_at").is_null());
        let rows = db
            .conn()
            .select(&POSTS, &stmt)
            .await
            .map_err(|e| format!("{e:?}"))?;
        search.upsert(&search::POSTS_INDEX, &rows).await?;
    }

    let app = app::build(app::AppState::new(db, search, env("ADMIN_TOKEN")?));
    let host = std::env::var("APP_HOST").unwrap_or_else(|_| "localhost".into());
    let port = std::env::var("APP_PORT").unwrap_or_else(|_| "3000".into());
    let listener = tokio::net::TcpListener::bind(format!("{host}:{port}")).await?;
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await?;
    Ok(())
}
