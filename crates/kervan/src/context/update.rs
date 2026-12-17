use std::sync::Arc;

use super::{EndpointInfo, FoundItem};
use crate::db::Db;
use crate::hooks::Detach;
use crate::http::Request;
use crate::record::Record;

/// `before_update`: `item` is the current row, `form` the values that will be written.
pub struct BeforeUpdate<S> {
    pub req: Request,
    pub db: Db,
    pub state: Arc<S>,
    pub endpoint: EndpointInfo,
    pub item: Record,
    pub form: Record,
}

/// `after_update`: `item` is the row as stored after the update.
pub struct AfterUpdate<S> {
    pub req: Request,
    pub db: Db,
    pub state: Arc<S>,
    pub endpoint: EndpointInfo,
    pub item: Record,
    pub form: Record,
}

impl<S: Send + Sync + 'static> Detach for BeforeUpdate<S> {
    fn detach(&self) -> Self {
        Self {
            req: self.req.clone(),
            db: self.db.detached(),
            state: Arc::clone(&self.state),
            endpoint: self.endpoint,
            item: self.item.clone(),
            form: self.form.clone(),
        }
    }
}

impl<S: Send + Sync + 'static> Detach for AfterUpdate<S> {
    fn detach(&self) -> Self {
        Self {
            req: self.req.clone(),
            db: self.db.detached(),
            state: Arc::clone(&self.state),
            endpoint: self.endpoint,
            item: self.item.clone(),
            form: self.form.clone(),
        }
    }
}

impl<S> FoundItem<S> {
    pub(crate) fn into_before_update(self, form: Record) -> BeforeUpdate<S> {
        BeforeUpdate { req: self.req, db: self.db, state: self.state, endpoint: self.endpoint, item: self.item, form }
    }
}

impl<S> BeforeUpdate<S> {
    /// For unit tests of hooks.
    pub fn test(state: S, endpoint: EndpointInfo, item: Record, form: Record) -> Self {
        Self { req: Request::test(), db: Db::lazy_for_tests(), state: Arc::new(state), endpoint, item, form }
    }

    pub(crate) fn into_after(self, item: Record) -> AfterUpdate<S> {
        AfterUpdate { req: self.req, db: self.db, state: self.state, endpoint: self.endpoint, item, form: self.form }
    }
}
