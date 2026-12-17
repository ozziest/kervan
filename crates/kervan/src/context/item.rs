use std::sync::Arc;

use super::EndpointInfo;
use crate::db::Db;
use crate::hooks::Detach;
use crate::http::Request;
use crate::query::SelectQuery;
use crate::record::Record;

/// update/delete `before_query`: the query that finds the item (`WHERE pk = {id}`). Hooks can
/// narrow it, e.g. to the current user's rows; a narrowed-away item is a 404.
pub struct ItemQuery<S> {
    pub req: Request,
    pub db: Db,
    pub state: Arc<S>,
    pub endpoint: EndpointInfo,
    pub query: SelectQuery,
}

/// update/delete `after_query`: the item exists.
pub struct FoundItem<S> {
    pub req: Request,
    pub db: Db,
    pub state: Arc<S>,
    pub endpoint: EndpointInfo,
    pub query: SelectQuery,
    pub item: Record,
}

impl<S: Send + Sync + 'static> Detach for ItemQuery<S> {
    fn detach(&self) -> Self {
        Self {
            req: self.req.clone(),
            db: self.db.detached(),
            state: Arc::clone(&self.state),
            endpoint: self.endpoint,
            query: self.query.clone(),
        }
    }
}

impl<S: Send + Sync + 'static> Detach for FoundItem<S> {
    fn detach(&self) -> Self {
        Self {
            req: self.req.clone(),
            db: self.db.detached(),
            state: Arc::clone(&self.state),
            endpoint: self.endpoint,
            query: self.query.clone(),
            item: self.item.clone(),
        }
    }
}

impl<S> ItemQuery<S> {
    pub(crate) fn into_found(self, item: Record) -> FoundItem<S> {
        FoundItem { req: self.req, db: self.db, state: self.state, endpoint: self.endpoint, query: self.query, item }
    }
}
