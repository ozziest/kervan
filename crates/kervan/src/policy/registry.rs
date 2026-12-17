//! Where policies live: `Api::policy(..)` keeps the policy with its state and actor types;
//! `Api::build()` binds the state and hands every endpoint the same `Policies`.

use std::any::TypeId;
use std::sync::Arc;

use super::deny::{DENIED, HIDDEN};
use super::{Action, Policy, PolicyCtx, PolicyResult};
use crate::db::Db;
use crate::error::Halt;
use crate::hooks::BoxFuture;
use crate::http::Request;
use crate::record::Record;
use crate::schema::{Column, Table};
use crate::trace;

/// What the erased runner needs from a request (also the arguments of `run_typed`).
pub(super) struct Input {
    pub req: Request,
    pub db: Db,
    pub action: Action,
    pub item: Option<Record>,
    pub form: Record,
    /// `false` for `.can(..)`: its answers are one step (`policy.can`), not one per rule.
    pub record: bool,
}

type Erased = Arc<dyn Fn(Input) -> BoxFuture<PolicyResult> + Send + Sync>;

/// `Api::policy(p)` before `build()`.
pub(crate) struct PendingPolicy<S> {
    pub table: &'static Table,
    pub actor: (TypeId, &'static str),
    /// Rule names per action, for checks and `--explain`.
    pub names: Names,
    run: Arc<dyn Fn(Arc<S>, Input) -> BoxFuture<PolicyResult> + Send + Sync>,
}

/// The function names of a policy's rules.
#[derive(Clone, Default)]
pub(crate) struct Names {
    pub create: Vec<&'static str>,
    pub update: Vec<&'static str>,
    pub delete: Vec<&'static str>,
    pub columns: Vec<(Column, &'static str)>,
}

impl Names {
    pub fn of(&self, action: Action) -> &[&'static str] {
        match action {
            Action::Create => &self.create,
            Action::Update => &self.update,
            Action::Delete => &self.delete,
        }
    }
}

impl<S: Send + Sync + 'static> PendingPolicy<S> {
    pub fn new<A: Send + Sync + 'static>(policy: Policy<S, A>) -> Self {
        let names = Names {
            create: policy.create.iter().map(|r| r.name).collect(),
            update: policy.update.iter().map(|r| r.name).collect(),
            delete: policy.delete.iter().map(|r| r.name).collect(),
            columns: policy.columns.iter().map(|(c, r)| (*c, r.name)).collect(),
        };
        let table = policy.table;
        let actor = policy.actor_type();
        let policy = Arc::new(policy);
        Self {
            table,
            actor,
            names,
            run: Arc::new(move |state, input| {
                let policy = Arc::clone(&policy);
                Box::pin(async move { run_typed(&policy, &state, input).await })
            }),
        }
    }

    fn bind(self, state: Arc<S>) -> TablePolicy {
        let run = self.run;
        TablePolicy { table: self.table, names: self.names, run: Arc::new(move |input| run(Arc::clone(&state), input)) }
    }
}

/// Runs the rules of `action`, then the column rules of the columns in `form`.
pub(super) async fn run_typed<S: Send + Sync + 'static, A: Send + Sync + 'static>(
    policy: &Policy<S, A>,
    state: &Arc<S>,
    input: Input,
) -> PolicyResult {
    let Input { req, db, action, item, form, record } = input;
    let (req, db, item, form) = (&req, &db, item.as_ref(), &form);
    let ctx = |column: Option<Column>| PolicyCtx {
        req: req.clone(),
        db: db.clone(),
        state: Arc::clone(state),
        action,
        item: item.cloned(),
        form: form.clone(),
        column,
        actor: std::marker::PhantomData,
    };
    for rule in policy.rules(action) {
        if record {
            trace::step(trace::hook_label("authorize", rule.name));
        }
        (rule.check)(ctx(None))
            .await
            .map_err(|halt| named(halt, policy.table, action, None))?;
    }
    if action == Action::Delete {
        return Ok(());
    }
    for (column, rule) in &policy.columns {
        if !form.contains(*column) {
            continue;
        }
        tracing::debug!(target: "kervan::policy", column = column.name, rule = rule.name, "column rule");
        (rule.check)(ctx(Some(*column)))
            .await
            .map_err(|halt| named(halt, policy.table, action, Some(*column)))?;
    }
    Ok(())
}

/// Adds what Kervan knows to a refusal: the action and column of `403 authorization.denied`, and
/// the table of a `Deny::hidden()` (the same `404` a row outside the scope gets).
fn named(halt: Halt, table: &Table, action: Action, column: Option<Column>) -> Halt {
    let Halt::Api(mut error) = halt else { return halt };
    if error.code == DENIED && error.status == axum::http::StatusCode::FORBIDDEN {
        error
            .params
            .entry("action")
            .or_insert(action.as_str().into());
        if let Some(column) = column {
            error.params.entry("column").or_insert(column.name.into());
        }
    } else if error.code == HIDDEN && error.status == axum::http::StatusCode::NOT_FOUND && error.params.is_empty() {
        return crate::handlers::not_found_on(table.name).into();
    }
    Halt::Api(error)
}

/// One table's policy, with the state bound.
#[derive(Clone)]
pub(crate) struct TablePolicy {
    pub table: &'static Table,
    pub names: Names,
    run: Erased,
}

impl TablePolicy {
    pub async fn run(
        &self,
        req: &Request,
        db: &Db,
        action: Action,
        item: Option<&Record>,
        form: &Record,
    ) -> PolicyResult {
        self.run_recording(req, db, action, item, form, true).await
    }

    /// `run`, recording the rule steps only when `record` (rules run for each related row record
    /// the first row only, so the recorded steps stay equal to `--explain`).
    pub(crate) async fn run_recording(
        &self,
        req: &Request,
        db: &Db,
        action: Action,
        item: Option<&Record>,
        form: &Record,
        record: bool,
    ) -> PolicyResult {
        let input = Input { req: req.clone(), db: db.clone(), action, item: item.cloned(), form: form.clone(), record };
        (self.run)(input).await
    }

    /// `true` when the rules of `action` let `item` through (column rules are not asked: no
    /// form). A refusal (`401`, `403`, `404`) is `false`; any other error stops the request.
    pub async fn allows(&self, req: &Request, db: &Db, action: Action, item: &Record) -> Result<bool, Halt> {
        let input = Input {
            req: req.clone(),
            db: db.clone(),
            action,
            item: Some(item.clone()),
            form: Record::new(),
            record: false,
        };
        match (self.run)(input).await {
            Ok(()) => Ok(true),
            Err(Halt::Api(error)) if matches!(error.status.as_u16(), 401 | 403 | 404) => Ok(false),
            Err(other) => Err(other),
        }
    }
}

/// Every table's policy. Cheap to clone; empty when the app has none.
#[derive(Clone, Default)]
pub(crate) struct Policies(Arc<Vec<TablePolicy>>);

impl Policies {
    pub fn bind<S: Send + Sync + 'static>(pending: Vec<PendingPolicy<S>>, state: &Arc<S>) -> Self {
        Self(Arc::new(
            pending
                .into_iter()
                .map(|p| p.bind(Arc::clone(state)))
                .collect(),
        ))
    }

    pub fn tables(&self) -> impl Iterator<Item = &TablePolicy> {
        self.0.iter()
    }

    pub fn get(&self, table: &str) -> Option<&TablePolicy> {
        self.0.iter().find(|p| p.table.name == table)
    }

    /// Step `authorize`: the rules of `table` for `action`, when the table has a policy. A
    /// table without one lets every write through, as before (`Api::build()` made sure the
    /// endpoint may run without it).
    pub async fn authorize(
        &self,
        table: &str,
        req: &Request,
        db: &Db,
        action: Action,
        item: Option<&Record>,
        form: &Record,
    ) -> PolicyResult {
        match self.get(table) {
            None => Ok(()),
            Some(policy) => policy.run(req, db, action, item, form).await,
        }
    }

    /// `authorize` for one of several related rows: records its steps only when `record`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn authorize_row(
        &self,
        table: &str,
        req: &Request,
        db: &Db,
        action: Action,
        item: Option<&Record>,
        form: &Record,
        record: bool,
    ) -> PolicyResult {
        match self.get(table) {
            None => Ok(()),
            Some(policy) => {
                policy
                    .run_recording(req, db, action, item, form, record)
                    .await
            }
        }
    }

    /// `--explain` lines: one per rule of `action`, then the column rules (they run only for
    /// the columns sent).
    pub fn steps(&self, table: &str, action: Action) -> Vec<crate::handlers::Step> {
        let Some(policy) = self.get(table) else { return Vec::new() };
        let mut steps: Vec<_> = policy
            .names
            .of(action)
            .iter()
            .map(|name| {
                crate::handlers::Step::new(
                    trace::hook_label("authorize", name),
                    format!("{} rule → 403", action.as_str()),
                )
            })
            .collect();
        if action != Action::Delete && !policy.names.columns.is_empty() {
            let columns: Vec<String> = policy
                .names
                .columns
                .iter()
                .map(|(c, name)| format!("{}: {}", c.name, short(name)))
                .collect();
            if let Some(last) = steps.last_mut() {
                last.detail = format!("{} · then, for the columns sent: {}", last.detail, columns.join(", "));
            }
        }
        steps
    }
}

fn short(name: &str) -> &str {
    name.rsplit("::").next().unwrap_or(name)
}
