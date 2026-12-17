use std::sync::Arc;

use super::EndpointInfo;
use crate::db::Db;
use crate::hooks::Detach;
use crate::http::Request;
use crate::query::{Conditions, SelectQuery};
use crate::record::Record;

/// show `before_query`: the query already has `WHERE pk = {id}`; hooks can narrow it further.
pub struct ShowQuery<S> {
    pub req: Request,
    pub db: Db,
    pub state: Arc<S>,
    pub endpoint: EndpointInfo,
    pub query: SelectQuery,
    /// What the client asked for (`fields`, `q`); applied after this slot.
    pub conditions: Conditions,
}

/// show `after_query`: the item was found.
pub struct ShowResult<S> {
    pub req: Request,
    pub db: Db,
    pub state: Arc<S>,
    pub endpoint: EndpointInfo,
    pub conditions: Conditions,
    pub item: Record,
}

impl<S: Send + Sync + 'static> Detach for ShowQuery<S> {
    fn detach(&self) -> Self {
        Self {
            req: self.req.clone(),
            db: self.db.detached(),
            state: Arc::clone(&self.state),
            endpoint: self.endpoint,
            query: self.query.clone(),
            conditions: self.conditions.clone(),
        }
    }
}

impl<S: Send + Sync + 'static> Detach for ShowResult<S> {
    fn detach(&self) -> Self {
        Self {
            req: self.req.clone(),
            db: self.db.detached(),
            state: Arc::clone(&self.state),
            endpoint: self.endpoint,
            conditions: self.conditions.clone(),
            item: self.item.clone(),
        }
    }
}

impl<S> ShowQuery<S> {
    pub(crate) fn into_result(self, item: Record) -> ShowResult<S> {
        let conditions = self.conditions;
        ShowResult { req: self.req, db: self.db, state: self.state, endpoint: self.endpoint, conditions, item }
    }
}
