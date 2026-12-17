//! Hooks and events.
//!
//! - **Hook** `async fn(ctx: C) -> HookResult<C>`: awaited at its slot. `Err` stops the request.
//! - **Event** `async fn(ctx: C) -> TaskResult`: started at its slot, not awaited. Gets a copy
//!   of the context whose `db` is the pool (never the transaction). Runs even if the request is
//!   rolled back later.
//! - **Commit event** (`after_commit_event`): started only after a successful (< 400) response
//!   whose transaction (if any) was committed.

mod commit;
mod detach;
pub(crate) mod event;
mod hook;
mod slot;

pub use commit::{CommitEvents, Deferred};
pub use detach::Detach;
pub use event::Event;
pub use hook::Hook;
pub use slot::{Slot, SlotEntry};

use std::future::Future;
use std::pin::Pin;

/// A boxed, sendable future. User code never writes this type.
pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;
