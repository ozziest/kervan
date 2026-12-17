use std::sync::Arc;

use serde_json::Value;

use super::EndpointInfo;
use crate::db::Db;
use crate::hooks::Detach;
use crate::http::Request;
use crate::schema::Column;

/// `before_link` of `attach`, `detach` and `sync`: what is about to change, before anything is
/// written. Kervan checks `attach` again after the hooks (every id must be a row the client may
/// see), so a hook may change the lists but cannot link a row that does not exist.
///
/// ```ignore
/// /// A student takes at most 5 courses.
/// async fn at_most_five(ctx: BeforeLink) -> HookResult<BeforeLink> {
///     if ctx.linked.len() + ctx.attach.len() - ctx.detach.len() > 5 {
///         return Err(ApiError::bad_request("courses.too_many", "A student takes at most 5 courses.").into());
///     }
///     Ok(ctx)
/// }
/// ```
pub struct BeforeLink<S> {
    pub req: Request,
    pub db: Db,
    pub state: Arc<S>,
    pub endpoint: EndpointInfo,
    /// The parent's key from the URL (`students.id` of `/students/{student_id}/courses`).
    pub parent: Value,
    /// The keys linked to the parent now (`courses.id` values), before this request.
    pub linked: Vec<Value>,
    /// Keys that will be linked (none of them is linked yet).
    pub attach: Vec<Value>,
    /// Keys whose links will be removed (all of them are linked now).
    pub detach: Vec<Value>,
    /// Values of other pivot columns for the new links, the same for each; set them with
    /// `ctx.set(enrollments::ENROLLED_AT, ..)`. Only columns of the pivot table, never its two
    /// link columns (500 otherwise). Columns not set here get the database default.
    pub values: Vec<(Column, Value)>,
}

impl<S> BeforeLink<S> {
    /// Sets a pivot column of every new link (replaces an earlier value of the same column).
    pub fn set(&mut self, column: Column, value: impl Into<Value>) -> &mut Self {
        self.values.retain(|(c, _)| *c != column);
        self.values.push((column, value.into()));
        self
    }
}

/// `after_link`: what changed, inside the transaction.
pub struct AfterLink<S> {
    pub req: Request,
    pub db: Db,
    pub state: Arc<S>,
    pub endpoint: EndpointInfo,
    pub parent: Value,
    /// Keys that were linked by this request.
    pub attached: Vec<Value>,
    /// Keys whose links were removed by this request.
    pub detached: Vec<Value>,
}

impl<S: Send + Sync + 'static> Detach for BeforeLink<S> {
    fn detach(&self) -> Self {
        Self {
            req: self.req.clone(),
            db: self.db.detached(),
            state: Arc::clone(&self.state),
            endpoint: self.endpoint,
            parent: self.parent.clone(),
            linked: self.linked.clone(),
            attach: self.attach.clone(),
            detach: self.detach.clone(),
            values: self.values.clone(),
        }
    }
}

impl<S: Send + Sync + 'static> Detach for AfterLink<S> {
    fn detach(&self) -> Self {
        Self {
            req: self.req.clone(),
            db: self.db.detached(),
            state: Arc::clone(&self.state),
            endpoint: self.endpoint,
            parent: self.parent.clone(),
            attached: self.attached.clone(),
            detached: self.detached.clone(),
        }
    }
}

impl<S> BeforeLink<S> {
    /// For unit tests of hooks.
    pub fn test(state: S, endpoint: EndpointInfo, parent: Value, linked: Vec<Value>, attach: Vec<Value>) -> Self {
        Self {
            req: Request::test(),
            db: Db::lazy_for_tests(),
            state: Arc::new(state),
            endpoint,
            parent,
            linked,
            attach,
            detach: Vec::new(),
            values: Vec::new(),
        }
    }

    pub(crate) fn into_after(self, attached: Vec<Value>, detached: Vec<Value>) -> AfterLink<S> {
        AfterLink {
            req: self.req,
            db: self.db,
            state: self.state,
            endpoint: self.endpoint,
            parent: self.parent,
            attached,
            detached,
        }
    }
}
