//! Errors. Three kinds, by who made the mistake and when it is caught:
//!
//! - [`ApiError`]: the client sent something wrong. Becomes a 4xx response.
//! - [`Halt`]: why a handler or hook stopped (client error, chosen response or internal error).
//! - [`BuildErrors`]: the app configuration is inconsistent. Caught by `Api::build()`, before
//!   the server starts.
//! - [`Error`]: what `main` returns (startup problems).

mod api_error;
mod build_error;
mod halt;
mod startup;

pub use api_error::{ApiError, FieldErrors};
pub use build_error::{BuildError, BuildErrors};
pub use halt::{Halt, HookResult, TaskResult};
pub use startup::Error;
