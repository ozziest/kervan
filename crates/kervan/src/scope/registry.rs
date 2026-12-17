//! Where scopes live: `Api::scope(..)` keeps the function with its state type; `Api::build()`
//! binds the state and hands every endpoint and include the same `Scopes`.

use std::future::Future;
use std::sync::Arc;

use super::{Scope, ScopeCtx, ScopeResult};
use crate::db::Db;
use crate::error::Halt;
use crate::hooks::BoxFuture;
use crate::http::Request;
use crate::schema::Table;
use crate::trace;

type Erased = Arc<dyn Fn(Request, Db) -> BoxFuture<ScopeResult> + Send + Sync>;

/// `Api::scope(&TABLE, f)` before `build()`: the function still needs the app state.
pub(crate) struct PendingScope<S> {
    pub table: &'static Table,
    pub name: &'static str,
    run: Arc<dyn Fn(ScopeCtx<S>) -> BoxFuture<ScopeResult> + Send + Sync>,
}

impl<S: Send + Sync + 'static> PendingScope<S> {
    pub fn new<F, Fut>(table: &'static Table, f: F) -> Self
    where
        F: Fn(ScopeCtx<S>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ScopeResult> + Send + 'static,
    {
        Self { table, name: std::any::type_name::<F>(), run: Arc::new(move |ctx| Box::pin(f(ctx))) }
    }

    fn bind(self, state: Arc<S>) -> RowScope {
        let table = self.table;
        let run = self.run;
        RowScope {
            table,
            name: self.name,
            run: Arc::new(move |req, db| run(ScopeCtx { req, db, state: Arc::clone(&state), table })),
        }
    }
}

/// One table's scope, with the state bound.
#[derive(Clone)]
pub(crate) struct RowScope {
    pub table: &'static Table,
    pub name: &'static str,
    run: Erased,
}

impl RowScope {
    /// Step `> scope <fn>`: runs the function for this request.
    pub async fn run(&self, req: &Request, db: &Db) -> Result<Scope, Halt> {
        trace::step(self.label());
        (self.run)(req.clone(), db.clone()).await
    }

    /// `> scope my_api::tables::posts::own_posts`, in logs and `--explain`.
    pub fn label(&self) -> String {
        trace::hook_label("scope", self.name)
    }
}

/// Every table's scope. Cheap to clone; empty when the app has none.
#[derive(Clone, Default)]
pub(crate) struct Scopes(Arc<Vec<RowScope>>);

impl Scopes {
    pub fn bind<S: Send + Sync + 'static>(pending: Vec<PendingScope<S>>, state: &Arc<S>) -> Self {
        Self(Arc::new(
            pending
                .into_iter()
                .map(|p| p.bind(Arc::clone(state)))
                .collect(),
        ))
    }

    pub fn get(&self, table: &str) -> Option<&RowScope> {
        self.0.iter().find(|s| s.table.name == table)
    }

    /// `--explain` lines for a query on `table`.
    pub fn steps(&self, table: &str) -> Vec<crate::handlers::Step> {
        self.get(table)
            .map(|s| vec![crate::handlers::Step::new(s.label(), format!("narrows every query on {table}"))])
            .unwrap_or_default()
    }
}
