use std::sync::Arc;

use super::{EndpointInfo, FoundItem};
use crate::db::Db;
use crate::hooks::Detach;
use crate::http::Request;
use crate::record::Record;

/// `before_delete`: the item that will be deleted.
pub struct BeforeDelete<S> {
    pub req: Request,
    pub db: Db,
    pub state: Arc<S>,
    pub endpoint: EndpointInfo,
    pub item: Record,
}

/// `after_delete`: the item that was deleted.
pub struct AfterDelete<S> {
    pub req: Request,
    pub db: Db,
    pub state: Arc<S>,
    pub endpoint: EndpointInfo,
    pub item: Record,
}

impl<S: Send + Sync + 'static> Detach for BeforeDelete<S> {
    fn detach(&self) -> Self {
        Self {
            req: self.req.clone(),
            db: self.db.detached(),
            state: Arc::clone(&self.state),
            endpoint: self.endpoint,
            item: self.item.clone(),
        }
    }
}

impl<S: Send + Sync + 'static> Detach for AfterDelete<S> {
    fn detach(&self) -> Self {
        Self {
            req: self.req.clone(),
            db: self.db.detached(),
            state: Arc::clone(&self.state),
            endpoint: self.endpoint,
            item: self.item.clone(),
        }
    }
}

impl<S> FoundItem<S> {
    pub(crate) fn into_before_delete(self) -> BeforeDelete<S> {
        BeforeDelete { req: self.req, db: self.db, state: self.state, endpoint: self.endpoint, item: self.item }
    }
}

impl<S> BeforeDelete<S> {
    /// For unit tests of hooks.
    pub fn test(state: S, endpoint: EndpointInfo, item: Record) -> Self {
        Self { req: Request::test(), db: Db::lazy_for_tests(), state: Arc::new(state), endpoint, item }
    }

    pub(crate) fn into_after(self) -> AfterDelete<S> {
        AfterDelete { req: self.req, db: self.db, state: self.state, endpoint: self.endpoint, item: self.item }
    }

    /// After a soft delete: `item` is the row as stored (with `deleted_at` set).
    pub(crate) fn into_after_with(self, item: Record) -> AfterDelete<S> {
        AfterDelete { req: self.req, db: self.db, state: self.state, endpoint: self.endpoint, item }
    }
}
