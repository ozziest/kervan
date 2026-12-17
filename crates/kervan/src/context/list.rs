use std::sync::Arc;

use super::EndpointInfo;
use crate::db::Db;
use crate::hooks::Detach;
use crate::http::Request;
use crate::query::{Conditions, CursorPage, Page, PageRequest, SelectQuery};
use crate::record::Record;

/// paginate and list_all `before_query`: the query can still be narrowed
/// (`ctx.query.where_eq(..)`). One type for both, so one hook (e.g. an ownership filter) fits
/// both endpoints.
pub struct ListQuery<S> {
    pub req: Request,
    pub db: Db,
    pub state: Arc<S>,
    pub endpoint: EndpointInfo,
    pub query: SelectQuery,
    /// paginate: `Some(page the client asked for)`, already checked against `.per_page(..)`.
    /// A hook may change it. list_all: `None` (no pages).
    pub page: Option<PageRequest>,
    /// What the client asked for (`fields`, `sort`, `q`); applied after this slot.
    pub conditions: Conditions,
}

/// paginate `after_query`: the page was loaded.
pub struct PageResult<S> {
    pub req: Request,
    pub db: Db,
    pub state: Arc<S>,
    pub endpoint: EndpointInfo,
    pub conditions: Conditions,
    pub result: Page,
}

/// cursor_paginate `after_query`: the page was loaded and its cursors made.
pub struct CursorResult<S> {
    pub req: Request,
    pub db: Db,
    pub state: Arc<S>,
    pub endpoint: EndpointInfo,
    pub conditions: Conditions,
    pub result: CursorPage,
}

impl<S: Send + Sync + 'static> Detach for CursorResult<S> {
    fn detach(&self) -> Self {
        Self {
            req: self.req.clone(),
            db: self.db.detached(),
            state: Arc::clone(&self.state),
            endpoint: self.endpoint,
            conditions: self.conditions.clone(),
            result: self.result.clone(),
        }
    }
}

/// list_all `after_query`: every matching row was loaded.
pub struct AllResult<S> {
    pub req: Request,
    pub db: Db,
    pub state: Arc<S>,
    pub endpoint: EndpointInfo,
    pub conditions: Conditions,
    pub result: Vec<Record>,
}

impl<S: Send + Sync + 'static> Detach for ListQuery<S> {
    fn detach(&self) -> Self {
        Self {
            req: self.req.clone(),
            db: self.db.detached(),
            state: Arc::clone(&self.state),
            endpoint: self.endpoint,
            query: self.query.clone(),
            page: self.page,
            conditions: self.conditions.clone(),
        }
    }
}

impl<S: Send + Sync + 'static> Detach for PageResult<S> {
    fn detach(&self) -> Self {
        Self {
            req: self.req.clone(),
            db: self.db.detached(),
            state: Arc::clone(&self.state),
            endpoint: self.endpoint,
            conditions: self.conditions.clone(),
            result: self.result.clone(),
        }
    }
}

impl<S: Send + Sync + 'static> Detach for AllResult<S> {
    fn detach(&self) -> Self {
        Self {
            req: self.req.clone(),
            db: self.db.detached(),
            state: Arc::clone(&self.state),
            endpoint: self.endpoint,
            conditions: self.conditions.clone(),
            result: self.result.clone(),
        }
    }
}

impl<S> ListQuery<S> {
    pub(crate) fn into_result(self, result: Page) -> PageResult<S> {
        let conditions = self.conditions;
        PageResult { req: self.req, db: self.db, state: self.state, endpoint: self.endpoint, conditions, result }
    }

    pub(crate) fn into_cursor(self, result: CursorPage) -> CursorResult<S> {
        let conditions = self.conditions;
        CursorResult { req: self.req, db: self.db, state: self.state, endpoint: self.endpoint, conditions, result }
    }

    pub(crate) fn into_all(self, result: Vec<Record>) -> AllResult<S> {
        let conditions = self.conditions;
        AllResult { req: self.req, db: self.db, state: self.state, endpoint: self.endpoint, conditions, result }
    }
}
