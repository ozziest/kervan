use super::Endpoint;

/// What a writing endpoint does with the cache after a successful request.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Invalidation {
    /// Nothing written. Build error `KERVAN-E043` when the table has a tagged cache.
    #[default]
    Unset,
    /// `.invalidate_cache()`.
    Clear,
    /// `.skip_cache_invalidation(why)`.
    Skip(&'static str),
}

/// Methods every endpoint that changes rows has (`insert`, `upsert`, `update`, `patch`,
/// `delete`, `force_delete`).
///
/// ```ignore
/// users.update().fillable([NAME]).invalidate_cache();
/// users.patch().skip_cache_invalidation("login counter; stale data is acceptable");
/// ```
pub trait ChangingEndpoint: Endpoint {
    /// After a successful request (and its commit), every tagged cache entry that read this
    /// endpoint's table is removed.
    fn invalidate_cache(&mut self) -> &mut Self {
        self.common_mut().invalidation = Invalidation::Clear;
        self
    }

    /// Says on purpose that this endpoint leaves the cache as it is, and why. Silences
    /// `KERVAN-E043`; the reason stays in the code for review.
    fn skip_cache_invalidation(&mut self, why: &'static str) -> &mut Self {
        self.common_mut().invalidation = Invalidation::Skip(why);
        self
    }

    /// After a successful request (and its commit), the written row is sent to `index`: its
    /// document, or a removal when it was deleted or soft-deleted. Appends (one call per index).
    /// Needs `Api::search_engine` (`KERVAN-E045`).
    fn sync_search(&mut self, index: &crate::search::SearchIndex) -> &mut Self {
        self.common_mut().search_sync.push(*index);
        self
    }

    /// Says on purpose that this endpoint leaves the search indexes of its table as they are,
    /// and why. Silences `KERVAN-E046`; the reason stays in the code for review.
    fn skip_search_sync(&mut self, why: &'static str) -> &mut Self {
        self.common_mut().search_skip = Some(why);
        self
    }
}
