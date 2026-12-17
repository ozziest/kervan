//! The project's typed state and its type aliases. Written once; every hook signature then reads
//! `async fn f(ctx: BeforeInsert) -> HookResult<BeforeInsert>` with no generics.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use kervan::rate_limit::RateLimit;

use crate::services::Mailer;

// docs:start app_state
/// Services shared by every request: `ctx.state.mailer`. A missing field is a compile error.
pub struct AppState {
    pub mailer: Arc<Mailer>,
    /// The bearer token `middlewares::require_admin` accepts (env `ADMIN_TOKEN`).
    pub admin_token: String,
    /// Sign-ups per client IP (`middlewares::limit_signups`). One value: its counters are shared.
    pub signup_limit: RateLimit,
    /// Where `routes::upload` writes files (env `UPLOAD_DIR`).
    pub upload_dir: PathBuf,
}

impl AppState {
    pub fn new(mailer: Arc<Mailer>, admin_token: String, upload_dir: PathBuf) -> Self {
        let signup_limit = RateLimit::new("signup", 20, Duration::from_secs(60));
        Self { mailer, admin_token, signup_limit, upload_dir }
    }
}

pub type Api = kervan::Api<AppState>;

// Middleware context, then hook contexts (one per slot).
pub type RequestCtx = kervan::RequestCtx<AppState>;
// docs:end app_state
pub type BeforeInsert = kervan::BeforeInsert<AppState>;
pub type AfterInsert = kervan::AfterInsert<AppState>;
pub type ListQuery = kervan::ListQuery<AppState>;
pub type PageResult = kervan::PageResult<AppState>;
pub type AllResult = kervan::AllResult<AppState>;
pub type ShowQuery = kervan::ShowQuery<AppState>;
pub type ShowResult = kervan::ShowResult<AppState>;
pub type ItemQuery = kervan::ItemQuery<AppState>;
pub type FoundItem = kervan::FoundItem<AppState>;
pub type BeforeUpdate = kervan::BeforeUpdate<AppState>;
pub type AfterUpdate = kervan::AfterUpdate<AppState>;
pub type BeforeDelete = kervan::BeforeDelete<AppState>;
pub type AfterDelete = kervan::AfterDelete<AppState>;
pub type BeforeLink = kervan::BeforeLink<AppState>;
pub type AfterLink = kervan::AfterLink<AppState>;
// docs:start nested_aliases
/// `.nested(..)`: the relation, and the contexts of its hooks (`.input`, `.before_each`,
/// `.before_write`, `.after_write`, `.before_remove`).
pub type Nested = kervan::Nested<AppState>;
pub type NestedInput<T> = kervan::NestedInput<AppState, T>;
pub type NestedRow = kervan::NestedRow<AppState>;
pub type NestedRows = kervan::NestedRows<AppState>;
// docs:end nested_aliases
pub type AuthCtx = kervan::auth::AuthCtx<AppState>;
pub type TokenMail = kervan::auth::TokenMail<AppState>;
pub type ScopeCtx = kervan::scope::ScopeCtx<AppState>;
// docs:start policy_aliases
/// The actor loader's context, a table's policy and a policy rule's context, with the actor type.
pub type ActorCtx = kervan::policy::ActorCtx<AppState>;
pub type Policy = kervan::policy::Policy<AppState, crate::auth::Caller>;
pub type PolicyCtx = kervan::policy::PolicyCtx<AppState, crate::auth::Caller>;
// docs:end policy_aliases
