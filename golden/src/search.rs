//! Search indexes: which columns go to the search engine. Each is one `const`, used by the
//! endpoint lines that keep it in step (`.sync_search(&POSTS_INDEX)`) and the one that searches
//! it (`.search(&POSTS_INDEX, ..)`).

use kervan::prelude::*;

use crate::schema::posts::{BODY, CREATED_AT, DELETED_AT, PUBLISHED, TABLE, TITLE, USER_ID};

// docs:start index
/// Posts are searched by title and body. `user_id` and `published` are kept for filters (the
/// nested search and `where_eq(PUBLISHED, true)` need them), `created_at` for `?sort=`; nothing
/// else is sent.
pub const POSTS_INDEX: SearchIndex = SearchIndex::new("posts", &TABLE)
    .fields(&[TITLE, BODY])
    .weights(&[(TITLE, 3)]) // a word in the title ranks a post higher than one in the body
    .keys(&[USER_ID, PUBLISHED, CREATED_AT])
    .soft_delete(DELETED_AT); // a deleted post leaves the index
// docs:end index
