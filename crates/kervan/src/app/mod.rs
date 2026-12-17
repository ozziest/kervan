//! App assembly: `Api` → `Resource` → endpoints, then `build()` checks everything
//! at once and produces a `BuiltApp` that can serve, print its routes or be tested.

mod assemble;
mod axum_glue;
mod builder;
mod built;
mod checks;
mod cli;
mod config;
mod conflicts;
mod doc_checks;
mod explain;
mod layers;
mod nested_checks;
mod policy_checks;
mod resource;
mod route;
mod scope_checks;
mod search_checks;
mod shutdown;
mod version_checks;
mod wrapper;

pub use builder::Api;
pub use built::BuiltApp;
pub(crate) use built::Runtime;
pub use config::AppConfig;
pub use explain::RouteInfo;
pub use resource::Resource;
pub(crate) use route::Route;
