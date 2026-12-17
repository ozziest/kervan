use std::sync::Arc;

use super::EndpointInfo;
use crate::db::Db;
use crate::error::Halt;
use crate::hooks::Detach;
use crate::http::Request;

/// What middlewares and custom route handlers get: only the common fields.
pub struct RequestCtx<S> {
    pub req: Request,
    pub db: Db,
    pub state: Arc<S>,
    /// `Some` on routes of a resource (its endpoints and its custom routes); `None` on custom
    /// routes added with `Api::route`, which have no table.
    pub endpoint: Option<EndpointInfo>,
}

/// What a built-in handler starts with: a `RequestCtx` of a resource route.
pub struct ResourceCtx<S> {
    pub req: Request,
    pub db: Db,
    pub state: Arc<S>,
    pub endpoint: EndpointInfo,
}

impl<S> RequestCtx<S> {
    /// For built-in handlers, which always run on a resource route.
    pub fn into_resource(self) -> Result<ResourceCtx<S>, Halt> {
        let endpoint = self
            .endpoint
            .ok_or_else(|| Halt::internal("a built-in handler ran on a route without a resource"))?;
        Ok(ResourceCtx { req: self.req, db: self.db, state: self.state, endpoint })
    }
}

impl<S: Send + Sync + 'static> Detach for RequestCtx<S> {
    fn detach(&self) -> Self {
        Self { req: self.req.clone(), db: self.db.detached(), state: Arc::clone(&self.state), endpoint: self.endpoint }
    }
}
