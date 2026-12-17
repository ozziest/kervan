//! The actor: who is asking, as your app sees them (a member, an employee, a customer).
//!
//! Auth (`kervan::auth`) says which signed-in user sent the request. The actor is your own struct
//! built from that: the person row, their roles, their departments. `api.actor(load)` names the
//! function that builds it. Kervan runs it once per request, after the middlewares, and keeps the
//! result in the request. Policies read it as `ctx.actor()`; hooks and handlers as
//! `ctx.req.actor::<Member>()`.
//!
//! ```ignore
//! #[derive(Clone)]
//! pub struct Member { pub person_id: i64, pub is_admin: bool }
//!
//! async fn load_member(ctx: ActorCtx<AppState>) -> ActorResult<Member> {
//!     let Some(user) = ctx.req.extension::<Authenticated>() else { return Ok(None) }; // a visitor
//!     let row = people_of(&ctx.db, user.id).await?;                                     // 403 if inactive
//!     Ok(Some(Member { person_id: row.require_i64(people::ID)?, is_admin: .. }))
//! }
//!
//! api.actor(load_member);
//! ```

use std::any::{Any, TypeId};
use std::future::Future;
use std::sync::Arc;

use crate::db::Db;
use crate::error::Halt;
use crate::hooks::BoxFuture;
use crate::http::Request;

/// What an actor loader returns: `Ok(None)` for a request without an actor (a visitor), `Err`
/// to stop the request (`403` for a suspended account, for example).
pub type ActorResult<A> = Result<Option<A>, Halt>;

/// The context of an actor loader.
pub struct ActorCtx<S> {
    /// The request, after its middlewares ran (what `auth::required` stored is there).
    pub req: Request,
    pub db: Db,
    pub state: Arc<S>,
}

/// The actor of a request, as stored in its extensions.
#[derive(Clone)]
pub(crate) struct StoredActor(pub Arc<dyn Any + Send + Sync>);

type Loaded = BoxFuture<Result<Option<StoredActor>, Halt>>;
type Erased = Arc<dyn Fn(Request, Db) -> Loaded + Send + Sync>;
type Typed<S> = Arc<dyn Fn(ActorCtx<S>) -> Loaded + Send + Sync>;

/// `Api::actor(f)` before `build()`: the function still needs the app state.
pub(crate) struct PendingActor<S> {
    pub name: &'static str,
    pub type_id: TypeId,
    pub type_name: &'static str,
    run: Typed<S>,
}

impl<S: Send + Sync + 'static> PendingActor<S> {
    pub fn new<A, F, Fut>(f: F) -> Self
    where
        A: Send + Sync + 'static,
        F: Fn(ActorCtx<S>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ActorResult<A>> + Send + 'static,
    {
        let f = Arc::new(f);
        Self {
            name: std::any::type_name::<F>(),
            type_id: TypeId::of::<A>(),
            type_name: std::any::type_name::<A>(),
            run: Arc::new(move |ctx| {
                let f = Arc::clone(&f);
                Box::pin(async move {
                    let actor = f(ctx).await?;
                    Ok(actor.map(|a| StoredActor(Arc::new(a) as Arc<dyn Any + Send + Sync>)))
                })
            }),
        }
    }

    pub fn bind(self, state: Arc<S>) -> ActorLoader {
        let run = self.run;
        ActorLoader {
            name: self.name,
            run: Arc::new(move |req, db| run(ActorCtx { req, db, state: Arc::clone(&state) })),
        }
    }
}

/// The app's actor loader, with the state bound.
#[derive(Clone)]
pub(crate) struct ActorLoader {
    pub name: &'static str,
    run: Erased,
}

impl ActorLoader {
    /// Step `> actor <fn>`: loads the actor and stores it in the request.
    pub async fn load(&self, req: &mut Request, db: &Db) -> Result<(), Halt> {
        crate::trace::step(self.label());
        if let Some(actor) = (self.run)(req.clone(), db.clone()).await? {
            req.insert_extension(actor);
        }
        Ok(())
    }

    pub fn label(&self) -> String {
        crate::trace::hook_label("actor", self.name)
    }
}

impl Request {
    /// The actor `api.actor(..)` loaded for this request. `None` for a visitor, or when `A` is
    /// not the type the loader returns (`Api::build()` refuses a policy whose actor type differs,
    /// `KERVAN-E112`).
    pub fn actor<A: Send + Sync + 'static>(&self) -> Option<&A> {
        self.extension::<StoredActor>()
            .and_then(|stored| stored.0.downcast_ref::<A>())
    }

    /// The actor, or `401 auth.required` when the request has none (a visitor).
    pub fn require_actor<A: Send + Sync + 'static>(&self) -> Result<&A, Halt> {
        self.actor::<A>()
            .ok_or_else(|| crate::error::ApiError::unauthorized("auth.required", "Sign in first.").into())
    }

    /// Stores `actor` as this request's actor: for unit tests of hooks and policies.
    pub fn with_actor<A: Send + Sync + 'static>(mut self, actor: A) -> Self {
        self.insert_extension(StoredActor(Arc::new(actor)));
        self
    }
}
