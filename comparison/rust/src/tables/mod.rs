//! One file per table. A table file reads top to bottom: shared parts (fields, relations,
//! rules), the function that adds its routes, then the handlers.

mod posts;
mod tags;
mod users;

pub use posts::{posts, user_posts};
pub use tags::tags;
pub use users::users;
