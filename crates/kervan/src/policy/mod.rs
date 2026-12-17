//! Policies: who may write what.
//!
//! A row scope (`kervan::scope`) says which rows a client may **see**; a row outside it is a
//! `404`. A policy says what a client may **change** among the rows it sees; a refusal is a
//! `403`. A policy is written once per table and runs on every endpoint that writes the table:
//! insert, update, patch, delete, force delete and the bulk endpoints. Nothing is guessed: every
//! rule is a function you write.
//!
//! ```ignore
//! pub fn policy() -> Policy<AppState, Member> {
//!     Policy::new(&TABLE)
//!         .create(may_create)                      // no row yet; `ctx.form` holds the sent fields
//!         .update(may_manage)                      // `ctx.item` is the stored row
//!         .delete(may_manage)
//!         .write_column(IS_ACTIVE, admins_only)    // runs only when `is_active` is sent
//!         .write_column(OWNER_ID, Policy::never)   // no client may write it
//! }
//!
//! async fn may_manage(ctx: PolicyCtx<AppState, Member>) -> PolicyResult {
//!     let me = ctx.actor()?;                                   // 401 for a visitor
//!     if ctx.item()?.require_i64(OWNER_ID)? == me.person_id { return Ok(()); }
//!     Err(Deny::because("post.not_owner").into())               // 403 authorization.denied
//! }
//!
//! api.actor(load_member);
//! api.policy(policy());
//! ```
//!
//! The order in a write: the row is found (scope, `404`) → the policy runs (`403`) → the form is
//! validated (`400`). A client that may not write learns nothing about the fields.

mod actor;
mod deny;
mod registry;

pub use actor::{ActorCtx, ActorResult};
pub(crate) use actor::{ActorLoader, PendingActor};
pub use deny::Deny;
pub(crate) use registry::{PendingPolicy, Policies};

/// Adds `params.<name>` to a refusal (`403`) of a bulk endpoint: which item or row it was.
pub(crate) fn with_param(halt: Halt, name: &'static str, value: impl Into<serde_json::Value>) -> Halt {
    match halt {
        Halt::Api(mut error) if error.status == axum::http::StatusCode::FORBIDDEN => {
            error.params.insert(name.to_string(), value.into());
            Halt::Api(error)
        }
        other => other,
    }
}

use std::any::TypeId;
use std::future::Future;
use std::sync::Arc;

use crate::db::Db;
use crate::error::Halt;
use crate::hooks::BoxFuture;
use crate::http::Request;
use crate::record::Record;
use crate::schema::{Column, Table};

/// What a policy function returns: `Ok(())` lets the write through.
pub type PolicyResult = Result<(), Halt>;

/// The kind of write a policy rule is asked about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    /// insert, bulk insert.
    Create,
    /// update (PUT), patch, bulk patch.
    Update,
    /// delete, force delete, bulk delete, bulk force delete.
    Delete,
}

impl Action {
    /// `create`, `update`, `delete`: in error params and `_can`.
    pub fn as_str(self) -> &'static str {
        match self {
            Action::Create => "create",
            Action::Update => "update",
            Action::Delete => "delete",
        }
    }
}

/// The context of a policy function.
pub struct PolicyCtx<S, A> {
    pub req: Request,
    pub db: Db,
    pub state: Arc<S>,
    /// The write being checked.
    pub action: Action,
    /// The stored row: `Some` on update and delete, `None` on create.
    pub item: Option<Record>,
    /// The fields the client sent that will be written (fillable only). Empty on delete.
    pub form: Record,
    /// For a `write_column` rule: the column it guards. `None` for create, update and delete rules.
    pub column: Option<Column>,
    actor: std::marker::PhantomData<fn() -> A>,
}

impl<S, A: Send + Sync + 'static> PolicyCtx<S, A> {
    /// The actor `api.actor(..)` loaded for this request, or `401 auth.required` for a visitor.
    pub fn actor(&self) -> Result<&A, Halt> {
        self.req.require_actor::<A>()
    }

    /// The actor, or `None` for a visitor.
    pub fn actor_opt(&self) -> Option<&A> {
        self.req.actor::<A>()
    }

    /// The stored row. A `500` on a create rule, which has no row: use `ctx.form` there.
    pub fn item(&self) -> Result<&Record, Halt> {
        self.item
            .as_ref()
            .ok_or_else(|| Halt::internal("ctx.item() in a create rule: there is no row yet, read ctx.form"))
    }

    /// The row as it will be after the write: the stored row with the sent fields on top (on
    /// create, the form alone).
    pub fn after(&self) -> Record {
        match &self.item {
            Some(item) => item.merged(&self.form),
            None => self.form.clone(),
        }
    }
}

type Check<S, A> = Arc<dyn Fn(PolicyCtx<S, A>) -> BoxFuture<PolicyResult> + Send + Sync>;

/// One rule and its function's name (for `--explain` and logs).
pub(crate) struct Rule<S, A> {
    pub name: &'static str,
    pub check: Check<S, A>,
}

impl<S, A> Clone for Rule<S, A> {
    fn clone(&self) -> Self {
        Self { name: self.name, check: Arc::clone(&self.check) }
    }
}

fn rule<S, A, F, Fut>(f: F) -> Rule<S, A>
where
    F: Fn(PolicyCtx<S, A>) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = PolicyResult> + Send + 'static,
{
    Rule { name: std::any::type_name::<F>(), check: Arc::new(move |ctx| Box::pin(f(ctx))) }
}

/// The write rules of one table. `S` is the app state, `A` the actor type (`()` when the app
/// has no `api.actor(..)`). Cheap to clone: keep a `fn policy()` and call it where you need it.
pub struct Policy<S, A> {
    pub(crate) table: &'static Table,
    pub(crate) create: Vec<Rule<S, A>>,
    pub(crate) update: Vec<Rule<S, A>>,
    pub(crate) delete: Vec<Rule<S, A>>,
    pub(crate) columns: Vec<(Column, Rule<S, A>)>,
}

impl<S, A> Clone for Policy<S, A> {
    fn clone(&self) -> Self {
        Self {
            table: self.table,
            create: self.create.clone(),
            update: self.update.clone(),
            delete: self.delete.clone(),
            columns: self.columns.clone(),
        }
    }
}

impl<S: Send + Sync + 'static, A: Send + Sync + 'static> Policy<S, A> {
    /// The rules of `table`. A policy with no rule for an action leaves that action to no one:
    /// every endpoint that does it is `KERVAN-E109` until a rule (or `.skip_policy(why)`) says.
    pub fn new(table: &'static Table) -> Self {
        Self { table, create: Vec::new(), update: Vec::new(), delete: Vec::new(), columns: Vec::new() }
    }

    /// Who may insert (insert, bulk insert). `ctx.item` is `None`; `ctx.form` is what will be
    /// written. Several calls: every rule must pass, in order.
    pub fn create<F, Fut>(mut self, f: F) -> Self
    where
        F: Fn(PolicyCtx<S, A>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = PolicyResult> + Send + 'static,
    {
        self.create.push(rule(f));
        self
    }

    /// Who may change a row (update, patch, bulk patch). `ctx.item` is the stored row.
    pub fn update<F, Fut>(mut self, f: F) -> Self
    where
        F: Fn(PolicyCtx<S, A>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = PolicyResult> + Send + 'static,
    {
        self.update.push(rule(f));
        self
    }

    /// Who may delete a row (delete, force delete, bulk delete, bulk force delete).
    pub fn delete<F, Fut>(mut self, f: F) -> Self
    where
        F: Fn(PolicyCtx<S, A>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = PolicyResult> + Send + 'static,
    {
        self.delete.push(rule(f));
        self
    }

    /// Who may write `column`, on create and update alike. Runs only when the column is in the
    /// form, after the create or update rules. `ctx.column` is `Some(column)`.
    pub fn write_column<F, Fut>(mut self, column: Column, f: F) -> Self
    where
        F: Fn(PolicyCtx<S, A>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = PolicyResult> + Send + 'static,
    {
        self.columns.push((column, rule(f)));
        self
    }

    /// A rule that lets everyone through. Write it to say so: `.create(Policy::allow)`.
    pub async fn allow(_ctx: PolicyCtx<S, A>) -> PolicyResult {
        Ok(())
    }

    /// A rule that lets no one through: `.write_column(OWNER_ID, Policy::never)`.
    pub async fn never(_ctx: PolicyCtx<S, A>) -> PolicyResult {
        Err(Deny::because("never").into())
    }

    /// Runs the rules of `action` (and the column rules of the form's columns) outside a
    /// request: in a job, a command or a test. `req` is `Request::test()` unless you pass one;
    /// put the actor in it with `Request::with_actor(..)`.
    ///
    /// ```ignore
    /// let req = Request::test().with_actor(member);
    /// policy().check(req, db, state, Action::Update, Some(&row), &Record::new()).await?;
    /// ```
    pub async fn check(
        &self,
        req: Request,
        db: Db,
        state: Arc<S>,
        action: Action,
        item: Option<&Record>,
        form: &Record,
    ) -> PolicyResult {
        let input = registry::Input { req, db, action, item: item.cloned(), form: form.clone(), record: true };
        registry::run_typed(self, &state, input).await
    }

    pub(crate) fn rules(&self, action: Action) -> &[Rule<S, A>] {
        match action {
            Action::Create => &self.create,
            Action::Update => &self.update,
            Action::Delete => &self.delete,
        }
    }

    pub(crate) fn actor_type(&self) -> (TypeId, &'static str) {
        (TypeId::of::<A>(), std::any::type_name::<A>())
    }
}

#[cfg(test)]
mod tests;
