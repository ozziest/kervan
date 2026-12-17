use crate::context::RequestCtx;
use crate::hooks::{CommitEvents, Detach, Event, Hook, Slot};
use crate::parents::Parent;
use crate::view::{Presenter, View};

/// Settings every endpoint type has. `S` is the app state, `F` the endpoint's last context.
pub struct EndpointCommon<S, F> {
    pub(crate) transaction: bool,
    /// Copied from `Resource::under(..)` by `Api::build()`; not set on the endpoint.
    pub(crate) parents: Vec<Parent>,
    /// `.view(..)` on endpoints that return rows.
    pub(crate) view: Option<View>,
    /// The resolved output step (endpoint or resource view + app maps), set by `Api::build()`.
    pub(crate) presenter: Presenter,
    pub(crate) middleware: Slot<RequestCtx<S>>,
    pub(crate) commit_events: CommitEvents<F>,
    /// `.where_eq(..)`: conditions added to the base query of every request.
    pub(crate) scope: Vec<(crate::schema::Column, serde_json::Value)>,
    /// `Api::scope(..)` of every table, set by `Api::build()`.
    pub(crate) row_scopes: crate::scope::Scopes,
    /// `.cache(..)` on the read endpoints.
    pub(crate) cache: Option<crate::cache::Cache>,
    /// `.invalidate_cache()` / `.skip_cache_invalidation(..)` on the writing endpoints.
    pub(crate) invalidation: super::Invalidation,
    /// `.sync_search(..)` on the writing endpoints: the indexes this endpoint keeps in step.
    pub(crate) search_sync: Vec<crate::search::SearchIndex>,
    /// `.skip_search_sync(why)`.
    pub(crate) search_skip: Option<&'static str>,
    /// `.mcp(..)` / `.no_mcp()`.
    pub(crate) mcp: crate::mcp::McpSetting,
    /// `Api::policy(..)` of every table, set by `Api::build()` (empty with `.skip_policy(..)`).
    pub(crate) policies: crate::policy::Policies,
    /// `.skip_policy(why)`.
    pub(crate) policy_skip: Option<&'static str>,
    /// `.can([..])` on the read endpoints: the actions whose answer each row carries in `_can`.
    pub(crate) can: Vec<crate::policy::Action>,
}

impl<S: Send + Sync + 'static, F> Default for EndpointCommon<S, F> {
    fn default() -> Self {
        Self {
            transaction: false,
            parents: Vec::new(),
            view: None,
            presenter: Presenter::default(),
            middleware: Slot::new("middleware"),
            commit_events: CommitEvents::default(),
            scope: Vec::new(),
            row_scopes: crate::scope::Scopes::default(),
            cache: None,
            invalidation: super::Invalidation::Unset,
            search_sync: Vec::new(),
            search_skip: None,
            mcp: crate::mcp::McpSetting::Unset,
            policies: crate::policy::Policies::default(),
            policy_skip: None,
            can: Vec::new(),
        }
    }
}

impl<S, F> EndpointCommon<S, F> {
    pub fn transaction(&self) -> bool {
        self.transaction
    }
}

/// Methods available on every endpoint type. This is what lets one preset work for all types:
///
/// ```ignore
/// pub fn admin_only(endpoint: &mut impl Endpoint<State = AppState>) {
///     endpoint.middleware(require_admin);
/// }
/// posts.delete().with(admin_only);
/// ```
pub trait Endpoint: Sized {
    /// The app state (`AppState`).
    type State: Send + Sync + 'static;
    /// The context `after_commit_event` receives (the endpoint's last context type).
    type Final: Detach;

    #[doc(hidden)]
    fn common_mut(&mut self) -> &mut EndpointCommon<Self::State, Self::Final>;

    /// Runs the endpoint in one transaction: committed when the response status is < 400,
    /// rolled back otherwise (errors and panics included). Opened after the middlewares, so a
    /// rejected request never opens one.
    fn transaction(&mut self) -> &mut Self {
        self.common_mut().transaction = true;
        self
    }

    /// Runs `middleware` before this endpoint's handler, after the resource's middlewares.
    /// Same shape as a hook: `async fn(ctx: RequestCtx) -> HookResult<RequestCtx>`. `Err` stops
    /// the request (e.g. `401`). Appends; middlewares run in the order they were added.
    fn middleware(&mut self, middleware: impl Hook<RequestCtx<Self::State>>) -> &mut Self {
        self.common_mut().middleware.push_hook(middleware);
        self
    }

    /// Starts `event` after the response succeeded (< 400) and the transaction (if any) was
    /// committed. Never runs for a failed request. The place for mail, SMS, webhooks: anything
    /// that cannot be undone.
    fn after_commit_event(&mut self, event: impl Event<Self::Final>) -> &mut Self {
        self.common_mut().commit_events.push(event);
        self
    }

    /// Offers this endpoint as an MCP tool, with the description the model reads to choose it
    /// (replaces): `.mcp("Lists users, newest first.")`, or an `McpTool` for its profiles, name
    /// and scopes. Needs `Api::mcp_profiles` (`KERVAN-E064`).
    fn mcp(&mut self, tool: impl Into<crate::mcp::McpTool>) -> &mut Self {
        self.common_mut().mcp = crate::mcp::McpSetting::Tool(tool.into());
        self
    }

    /// Never an MCP tool, not even in an `.all_routes()` profile (replaces `.mcp(..)`).
    fn no_mcp(&mut self) -> &mut Self {
        self.common_mut().mcp = crate::mcp::McpSetting::Off;
        self
    }

    /// Runs this endpoint without the table's policy (`Api::policy`), and says why. For a write
    /// the policy does not cover on purpose (an admin tool behind its own middleware, a link
    /// endpoint whose pivot table has a policy). On a table without a policy, or on an endpoint
    /// that does not write, it is `KERVAN-E113`.
    fn skip_policy(&mut self, why: &'static str) -> &mut Self {
        self.common_mut().policy_skip = Some(why);
        self
    }

    /// Runs `f` on this endpoint, for settings shared by several endpoints (a preset):
    /// `posts.insert().with(write)` where `fn write(endpoint: &mut impl WriteEndpoint)`.
    fn with(&mut self, f: impl FnOnce(&mut Self)) -> &mut Self {
        f(self);
        self
    }
}

/// `.where_eq(..)` for every endpoint that finds rows (all but `insert`).
pub trait ScopedEndpoint: Endpoint {
    /// Adds `column = value` to the base query of every request, like the soft delete and parent
    /// filters: the client cannot remove it and a row outside it is a 404. Appends. `value` is
    /// checked against the column type at startup (`KERVAN-E024`).
    ///
    /// ```ignore
    /// posts.show().where_eq(PUBLISHED, true);
    /// ```
    fn where_eq(&mut self, column: crate::schema::Column, value: impl Into<serde_json::Value>) -> &mut Self {
        self.common_mut().scope.push((column, value.into()));
        self
    }
}
