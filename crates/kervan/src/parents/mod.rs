//! Nested resources: `Resource::under(Parent::new(..))`.
//!
//! `/api/users/{user_id}/posts` turns on three behaviors, all visible in `--explain`:
//!
//! 1. `parents.check`: the parent row must exist (404 otherwise). With several parents, each
//!    one must also belong to the one before it.
//! 2. `query.base`: every read, update and delete adds `posts.user_id = {user_id}`.
//! 3. `form.bind_parent`: insert sets `posts.user_id` from the URL.

mod check;
mod parent;

pub(crate) use check::{ParentLink, check, describe};
pub use parent::Parent;
