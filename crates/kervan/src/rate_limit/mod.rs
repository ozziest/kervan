//! Rate limits: fixed windows, counted in memory.
//!
//! A `RateLimit` owns its counters, so create each one once and keep it in your `AppState`:
//!
//! ```ignore
//! pub struct AppState { pub login_limit: RateLimit }
//! let state = AppState { login_limit: RateLimit::new("login", 5, Duration::from_secs(60)) };
//!
//! pub async fn limit_login(ctx: RequestCtx) -> HookResult<RequestCtx> {
//!     ctx.state.login_limit.check(&ctx.req).await?;   // 429 when exceeded
//!     Ok(ctx)
//! }
//! ```
//!
//! By default counters live in this process: several instances count separately, and a restart
//! resets them. With the `redis` feature, `.store(redis_store)` shares them.

mod key;
mod limit;
mod store;

pub use key::KeyBy;
pub use limit::RateLimit;
