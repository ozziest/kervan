//! Environment variables, read explicitly (call `dotenvy::dotenv()` yourself to load `.env`).

use crate::error::Error;

/// The variable, or `default` when it is not set.
pub fn or(key: &str, default: &str) -> String {
    std::env::var(key).unwrap_or_else(|_| default.to_string())
}

/// The variable, or a startup error naming it.
pub fn required(key: &str) -> Result<String, Error> {
    std::env::var(key).map_err(|_| Error::Config(format!("environment variable `{key}` is required")))
}
