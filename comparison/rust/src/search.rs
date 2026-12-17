//! Search indexes: which columns go to the search engine.

use crate::app::AppState;
use crate::kit::search::SearchIndex;
use crate::kit::validation::Form;

/// Posts by title and body; a title word ranks higher. Keys are kept for filters and sorting.
pub const POSTS_INDEX: SearchIndex = SearchIndex {
    name: "posts",
    fields: &["title", "body"],
    weights: &[("title", 3)],
    keys: &["user_id", "published", "created_at"],
};

/// After a commit: a live post goes to the index, a deleted one leaves it. Failures are logged.
pub async fn sync_post(state: &AppState, post: &Form) {
    let result = if post["deleted_at"].is_null() {
        state
            .search
            .upsert(&POSTS_INDEX, std::slice::from_ref(post))
            .await
    } else {
        state
            .search
            .remove(&POSTS_INDEX, &[post["id"].as_i64().unwrap_or_default()])
            .await
    };
    if let Err(error) = result {
        tracing::warn!(%error, id = %post["id"], "search sync failed");
    }
}

/// After a commit: the post leaves the index.
pub async fn unindex_post(state: &AppState, id: i64) {
    if let Err(error) = state.search.remove(&POSTS_INDEX, &[id]).await {
        tracing::warn!(%error, id, "search sync failed");
    }
}
