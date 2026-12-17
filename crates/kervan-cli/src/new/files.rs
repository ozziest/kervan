use std::path::Path;

/// `(relative path, content)` of every file of a new project.
pub(super) fn all(name: &str, crate_name: &str, kervan_path: Option<&Path>) -> Vec<(&'static str, String)> {
    let empty_schema = crate::codegen::generate(&[])
        .ok()
        .and_then(|files| files.into_iter().next())
        .map(|(_, c)| c);
    vec![
        ("Cargo.toml", cargo_toml(name, kervan_path)),
        ("kervan.toml", KERVAN_TOML.to_string()),
        (".env.example", ENV_EXAMPLE.to_string()),
        (".gitignore", GITIGNORE.to_string()),
        ("Dockerfile", DOCKERFILE.replace("{name}", name)),
        (".dockerignore", DOCKERIGNORE.to_string()),
        ("LLM.md", kervan::guide::POINTER.to_string()),
        ("src/main.rs", MAIN_RS.replace("{crate}", crate_name)),
        ("src/lib.rs", LIB_RS.to_string()),
        ("src/app.rs", APP_RS.to_string()),
        ("src/schema/mod.rs", empty_schema.unwrap_or_default()),
        ("src/shared.rs", SHARED_RS.to_string()),
        ("src/tables/mod.rs", TABLES_RS.to_string()),
        ("migrations/0001_init.sql", MIGRATION.to_string()),
    ]
}

fn cargo_toml(name: &str, kervan_path: Option<&Path>) -> String {
    let kervan = match kervan_path {
        Some(path) => format!(
            "# A local checkout of Kervan.\nkervan = {{ path = \"{}\" }}",
            path.display().to_string().replace('\\', "/")
        ),
        None => format!("kervan = \"{}\"", env!("CARGO_PKG_VERSION")),
    };
    format!(
        r#"[package]
name = "{name}"
version = "0.1.0"
edition = "2024"
publish = false

[dependencies]
{kervan}
dotenvy = "0.15"
tokio = {{ version = "1", features = ["rt-multi-thread"] }}
"#
    )
}

const KERVAN_TOML: &str = r#"# Settings for the `kervan` CLI (`kervan schema pull`, `kervan schema check`, `kervan migrate new`).
[database]
url_env = "DATABASE_URL"

[schema]
out = "src/schema"
exclude = ["_sqlx_migrations"]

# Where `kervan migrate new <name>` writes. For an app that runs on several databases, one folder
# per database with the same file names (the Kervan guide, llm/schema.md):
# dirs = ["migrations/postgres", "migrations/mysql", "migrations/sqlite"]
[migrations]
dirs = ["migrations"]

# Optional: a typed struct per table (`User`, `UserForm`) next to its consts. Name every table:
# plural → singular is never guessed.
# [structs]
# users = "User"
"#;

const ENV_EXAMPLE: &str = "# Copy to .env.
DATABASE_URL=sqlite://app.db
APP_PORT=3000
";

// cargo-chef's multi-stage layout (https://github.com/LukeMathWalker/cargo-chef) and a distroless
// runtime without a shell (https://github.com/GoogleContainerTools/distroless).
const DOCKERFILE: &str = r#"# Build: docker build -t {name} .
# Migrate (a release step, before the new version starts): docker run --rm -e DATABASE_URL {name} migrate
# Serve: docker run -p 3000:3000 -e DATABASE_URL {name}
#
# With `kervan = { path = ".." }` in Cargo.toml the build cannot see Kervan: use the crates.io version.

# Every stage uses the same Rust version (cargo-chef requires it).
FROM lukemathwalker/cargo-chef:latest-rust-1 AS chef
WORKDIR /app

FROM chef AS planner
COPY . .
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS builder
COPY --from=planner /app/recipe.json recipe.json
# The dependencies, in their own layer: rebuilt only when Cargo.toml or Cargo.lock change.
RUN cargo chef cook --release --recipe-path recipe.json
COPY . .
RUN cargo build --release --locked --bin {name}

# glibc and nothing else: no shell, no package manager; runs as the `nonroot` user.
FROM gcr.io/distroless/cc-debian13:nonroot AS runtime
WORKDIR /app
COPY --from=builder /app/target/release/{name} /app/{name}
# `migrate` reads the SQL files from here.
COPY migrations /app/migrations
# Listen on every interface: `localhost` is reachable only from inside the container.
ENV APP_HOST=0.0.0.0 APP_PORT=3000
EXPOSE 3000
# Exec form: there is no shell. SIGTERM reaches the app, which shuts down gracefully.
ENTRYPOINT ["/app/{name}"]
"#;

const DOCKERIGNORE: &str = "/target\n.git\n.env\n*.db*\n";

const GITIGNORE: &str = "/target\n*.db*\n.env\n";

const MIGRATION: &str = "-- Plain SQL. `cargo run -- migrate` applies the files here in order, then run
-- `kervan schema pull`. Never edit a file once it is applied: write the next one with
-- `kervan migrate new <name>`.
";

const MAIN_RS: &str = r#"use {crate}::app::AppState;
use kervan::{AppConfig, Database};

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
    // No arguments: serve. `migrate [status | revert]`: migrations/, without building the app.
    // `kervan routes`, `kervan openapi`, ..: facts about the app. `help`: the list.
    kervan::cli::run(db, "migrations", |db| {crate}::build(config, db, AppState {})).await
}
"#;

const LIB_RS: &str = r#"//! `main.rs` and the tests both call [`build`], so tests exercise exactly the served app.

pub mod app;
pub mod schema;
pub mod shared;
pub mod tables;

use kervan::{AppConfig, BuildErrors, BuiltApp, Database};

use app::{Api, AppState};

/// The whole application: every URL it serves starts at a line here (the Kervan guide: LLM.md, "Project layout").
pub fn build(config: AppConfig, db: Database, state: AppState) -> Result<BuiltApp<AppState>, BuildErrors> {
    let mut api = Api::new(config, db, state);
    api.prefix("/api"); // starts every path; remove it to serve at `/`
    // tables::users(&mut api); // /api/users
    api.build()
}
"#;

const APP_RS: &str = r#"//! The project's typed state and its type aliases. Written once; hook signatures then have no
//! generics. Add services (mailer, storage, rate limits) as fields: `ctx.state.mailer`.

pub struct AppState {}

pub type Api = kervan::Api<AppState>;


pub type RequestCtx = kervan::RequestCtx<AppState>;
pub type BeforeInsert = kervan::BeforeInsert<AppState>;
pub type AfterInsert = kervan::AfterInsert<AppState>;
pub type ListQuery = kervan::ListQuery<AppState>;
pub type PageResult = kervan::PageResult<AppState>;
pub type AllResult = kervan::AllResult<AppState>;
pub type ShowQuery = kervan::ShowQuery<AppState>;
pub type ShowResult = kervan::ShowResult<AppState>;
pub type ItemQuery = kervan::ItemQuery<AppState>;
pub type FoundItem = kervan::FoundItem<AppState>;
pub type BeforeUpdate = kervan::BeforeUpdate<AppState>;
pub type AfterUpdate = kervan::AfterUpdate<AppState>;
pub type BeforeDelete = kervan::BeforeDelete<AppState>;
pub type AfterDelete = kervan::AfterDelete<AppState>;
"#;

const SHARED_RS: &str = r#"//! What several tables use: the page size rules, views, middlewares and presets. Something
//! only one table uses stays in that table's file. See the Kervan guide: LLM.md, "Project layout".

use kervan::prelude::*;

/// The page size rules of every list: `users.paginate(PAGINATE_DEFAULTS)`. An endpoint changes
/// one of them with `.per_page(n)` or `.max_per_page(n)`.
pub const PAGINATE_DEFAULTS: PerPage = PerPage { default: 10, min: 1, max: 100 };
"#;

const TABLES_RS: &str = r#"//! One file per table, named after the table and never after a URL: the URLs are in the
//! `api.resource(..)` lines. A table file reads top to bottom: field lists and rules, then one
//! function with one statement per endpoint, then the hooks. See the Kervan guide: LLM.md, "Project layout".
//!
//! ```ignore
//! // src/tables/users.rs
//! const FIELDS: [Column; 2] = [EMAIL, NAME];
//!
//! fn validation() -> Rules {
//!     Rules::new().field(EMAIL, [required(), email()])
//! }
//!
//! pub fn users(api: &mut Api) {
//!     let users = api.resource("users", &TABLE);
//!     users.insert().fillable(FIELDS).validation(validation());
//!     users.paginate(PAGINATE_DEFAULTS);
//!     users.show();
//! }
//!
//! // here
//! mod users;
//! pub use users::users;
//!
//! // src/lib.rs
//! tables::users(&mut api); // /api/users
//! ```
"#;
