//! Forms: what a write endpoint accepts from the request body.
//!
//! Order in every write handler: `fillable` → `validate` (rules + column types) → `references`
//! → timestamps.

mod fillable;
mod references;
mod spec;
mod timestamps;
mod validate;

pub use fillable::pick;
pub use references::check_references;
pub use spec::Form;
pub use timestamps::stamp;
pub use validate::{validate, validate_on};
