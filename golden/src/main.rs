use std::sync::Arc;

use golden::app::AppState;
use golden::services::Mailer;
use kervan::search::{MemoryEngine, OpenSearch, SearchEngine};
use kervan::{AppConfig, Database};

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

    // docs:start migrate
    // `cargo run -- migrate [status | revert]` works on migrations/<backend>/ and exits.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("migrate") {
        return golden::migrate::migrations(&db)
            .command(&db, &args[1..])
            .await;
    }
    // docs:end migrate

    // docs:start serve
    let state = AppState::new(
        Arc::new(Mailer::new()),
        kervan::env::required("ADMIN_TOKEN")?,
        kervan::env::or("UPLOAD_DIR", "uploads").into(),
    );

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
    // docs:end serve
}
