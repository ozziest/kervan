//! One file per table, named after the table, never after a URL: the URLs are in the
//! `api.resource(..)` lines. A table file reads top to bottom in the same order: shared parts
//! (field lists, relations, rules), then the function with one statement per endpoint, then
//! the hooks.

mod notes;
mod post_tags;
mod posts;
mod tags;
mod users;

pub use notes::{POST_NOTES, post_notes};
pub use post_tags::{POST_TAGS, post_tags, tags_of_post};
pub use posts::{posts, user_posts};
pub use tags::tags;
pub use users::users;
