//! `test(..)` constructors for unit tests of hooks, events and middlewares: no HTTP, and `db`
//! connects only if a query runs (needs a Tokio runtime, e.g. `#[tokio::test]`). The request is
//! `Request::test()`; replace `ctx.req` to test headers or params:
//!
//! ```ignore
//! let mut ctx = RequestCtx::test(state, EndpointInfo::test(&users::TABLE, EndpointKind::Delete));
//! ctx.req = Request::test().with_header("authorization", "Bearer secret");
//! ```

use std::sync::Arc;

use super::{
    AfterDelete, AfterUpdate, AllResult, CursorResult, EndpointInfo, FoundItem, ItemQuery, ListQuery, PageResult,
    RequestCtx, ShowQuery, ShowResult,
};
use crate::db::Db;
use crate::http::Request;
use crate::query::{Conditions, Page, SelectQuery};
use crate::record::Record;

impl<S> RequestCtx<S> {
    /// `endpoint`: `Some(EndpointInfo::test(..))` for a resource route, `None` for a custom route
    /// outside a resource.
    pub fn test(state: S, endpoint: Option<EndpointInfo>) -> Self {
        Self { req: Request::test(), db: Db::lazy_for_tests(), state: Arc::new(state), endpoint }
    }
}

impl<S> ListQuery<S> {
    /// `page` is `None` (as on list_all); set `ctx.page = Some(..)` to test a paginate hook.
    pub fn test(state: S, endpoint: EndpointInfo, query: SelectQuery) -> Self {
        Self {
            req: Request::test(),
            db: Db::lazy_for_tests(),
            state: Arc::new(state),
            endpoint,
            query,
            page: None,
            conditions: Conditions::default(),
        }
    }
}

impl<S> PageResult<S> {
    pub fn test(state: S, endpoint: EndpointInfo, result: Page) -> Self {
        Self {
            req: Request::test(),
            db: Db::lazy_for_tests(),
            state: Arc::new(state),
            endpoint,
            conditions: Conditions::default(),
            result,
        }
    }
}

impl<S> CursorResult<S> {
    pub fn test(state: S, endpoint: EndpointInfo, result: crate::query::CursorPage) -> Self {
        Self {
            req: Request::test(),
            db: Db::lazy_for_tests(),
            state: Arc::new(state),
            endpoint,
            conditions: Conditions::default(),
            result,
        }
    }
}

impl<S> AllResult<S> {
    pub fn test(state: S, endpoint: EndpointInfo, result: Vec<Record>) -> Self {
        Self {
            req: Request::test(),
            db: Db::lazy_for_tests(),
            state: Arc::new(state),
            endpoint,
            conditions: Conditions::default(),
            result,
        }
    }
}

impl<S> ShowQuery<S> {
    pub fn test(state: S, endpoint: EndpointInfo, query: SelectQuery) -> Self {
        Self {
            req: Request::test(),
            db: Db::lazy_for_tests(),
            state: Arc::new(state),
            endpoint,
            query,
            conditions: Conditions::default(),
        }
    }
}

impl<S> ShowResult<S> {
    pub fn test(state: S, endpoint: EndpointInfo, item: Record) -> Self {
        Self {
            req: Request::test(),
            db: Db::lazy_for_tests(),
            state: Arc::new(state),
            endpoint,
            conditions: Conditions::default(),
            item,
        }
    }
}

impl<S> ItemQuery<S> {
    pub fn test(state: S, endpoint: EndpointInfo, query: SelectQuery) -> Self {
        Self { req: Request::test(), db: Db::lazy_for_tests(), state: Arc::new(state), endpoint, query }
    }
}

impl<S> FoundItem<S> {
    pub fn test(state: S, endpoint: EndpointInfo, query: SelectQuery, item: Record) -> Self {
        Self { req: Request::test(), db: Db::lazy_for_tests(), state: Arc::new(state), endpoint, query, item }
    }
}

impl<S> AfterUpdate<S> {
    pub fn test(state: S, endpoint: EndpointInfo, item: Record, form: Record) -> Self {
        Self {
            req: Request::test(),
            db: Db::lazy_for_tests(),
            state: Arc::new(state),
            endpoint,
            item,
            form,
            nested: Vec::new(),
            removed: Vec::new(),
        }
    }
}

impl<S> AfterDelete<S> {
    pub fn test(state: S, endpoint: EndpointInfo, item: Record) -> Self {
        Self { req: Request::test(), db: Db::lazy_for_tests(), state: Arc::new(state), endpoint, item }
    }
}
