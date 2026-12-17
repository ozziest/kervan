use std::sync::Arc;

use kervan::search::{MemoryEngine, OpenSearch, SearchEngine};
use kervan::{AppConfig, Database};
use golden::app::AppState;
use golden::services::Mailer;

// docs:start main
// No `#[tokio::main]`: the runtime is created explicitly.
fn main() -> Result<(), kervan::Error> {
    dotenvy::dotenv().ok();
    kervan::logging::init("info");
    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(run())
}

async fn run() -> Result<(), kervan::Error> {
    let config = AppConfig {
        host: kervan::env::or("APP_HOST", "localhost"),
        port: kervan::env::or("APP_PORT", "3000").parse()?,
        ..AppConfig::default()
    };
    let db = Database::connect(&kervan::env::required("DATABASE_URL")?).await?;
    // docs:end main

    // `cargo run -- migrate` applies migrations/<backend>/*.sql and exits.
    if std::env::args().nth(1).as_deref() == Some("migrate") {
        return golden::migrate::run(&db).await;
    }

    let state = AppState::new(Arc::new(Mailer::new()), kervan::env::required("ADMIN_TOKEN")?);

    // OpenSearch when SEARCH_URL is set. Otherwise an index in this process: empty at every start,
    // so it is rebuilt from the database below. Fine for trying the API, not for production.
    let search_url = kervan::env::or("SEARCH_URL", "");
    let search: Arc<dyn SearchEngine> = if search_url.is_empty() {
        Arc::new(MemoryEngine::new())
    } else {
        Arc::new(
            OpenSearch::connect(&search_url)
                .map_err(|e| kervan::Error::Config(e.to_string()))?
                .index_prefix("golden"),
        )
    };

    let app = golden::build(config, db, state, search)?;
    if search_url.is_empty() && std::env::args().nth(1).is_none() {
        app.ensure_search_indexes().await?;
        app.reindex_search("posts").await?;
    }
    // `cargo run -- kervan routes` prints the routes instead of serving;
    // `cargo run -- kervan search create` creates the OpenSearch indexes.
    app.run().await
}
