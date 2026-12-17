use super::{Endpoint, EndpointCommon, WriteEndpoint, WriteParts};
use crate::context::{AfterInsert, BeforeInsert};
use crate::form::Form;
use crate::hooks::{Event, Hook, Slot};
use crate::schema::{Column, Relation};
use crate::view::View;

/// `PUT /{path}` → `201` + the created row, or `200` + the updated row. Flow:
/// `kervan::handlers::upsert`. One atomic `INSERT .. ON CONFLICT (..) DO UPDATE`.
pub struct Upsert<S> {
    pub(crate) common: EndpointCommon<S, AfterInsert<S>>,
    pub(crate) form: Form,
    pub(crate) references: Vec<Relation>,
    pub(crate) timestamps: Option<(Column, Column)>,
    pub(crate) conflict: Vec<Column>,
    pub(crate) before_upsert: Slot<BeforeInsert<S>>,
    pub(crate) after_upsert: Slot<AfterInsert<S>>,
    /// `.unscoped(why)`: the table has a row scope, and the hooks guard what an upsert overwrites.
    pub(crate) unscoped: Option<&'static str>,
}

/// Starts an upsert endpoint (`Resource::upsert`).
pub(crate) fn upsert<S: Send + Sync + 'static>() -> Upsert<S> {
    Upsert {
        common: EndpointCommon::default(),
        form: Form::new(),
        references: Vec::new(),
        timestamps: None,
        conflict: Vec::new(),
        before_upsert: Slot::new("before_upsert"),
        after_upsert: Slot::new("after_upsert"),
        unscoped: None,
    }
}

impl<S: Send + Sync + 'static> Upsert<S> {
    /// The columns that find the existing row (appends). Required (`KERVAN-E036`). They must be
    /// fillable, every request must send them (400 otherwise), and the database must have a
    /// unique index or constraint on exactly these columns, or the statement fails (500).
    pub fn conflict_on(&mut self, columns: impl IntoIterator<Item = Column>) -> &mut Self {
        for column in columns {
            if !self.conflict.contains(&column) {
                self.conflict.push(column);
            }
        }
        self
    }

    /// Required on a table with `Api::scope(..)` (`KERVAN-E084`). A scope narrows queries; an
    /// upsert finds the row it overwrites by its unique key, so the scope cannot guard it. Say
    /// why that is safe here, e.g. the `before_upsert` hook sets the owner column from the
    /// session and the conflict key includes it: `.unscoped("conflict key includes user_id, set by set_owner")`.
    pub fn unscoped(&mut self, why: &'static str) -> &mut Self {
        self.unscoped = Some(why);
        self
    }

    /// The output shape of the returned row (replaces; overrides `Resource::view`).
    pub fn view(&mut self, view: View) -> &mut Self {
        self.common.view = Some(view);
        self
    }

    /// A new row gets both columns set to the current time; an existing row only `updated`.
    pub fn timestamps(&mut self, created: Column, updated: Column) -> &mut Self {
        self.timestamps = Some((created, updated));
        self
    }

    /// Awaited before the statement. `ctx.endpoint.kind` is `EndpointKind::Upsert`. `Err` stops
    /// the request.
    pub fn before_upsert(&mut self, hook: impl Hook<BeforeInsert<S>>) -> &mut Self {
        self.before_upsert.push_hook(hook);
        self
    }

    /// Started before the statement, not awaited.
    pub fn before_upsert_event(&mut self, event: impl Event<BeforeInsert<S>>) -> &mut Self {
        self.before_upsert.push_event(event);
        self
    }

    /// Awaited after the statement, with the stored row in `ctx.item`. `Err` stops the request.
    pub fn after_upsert(&mut self, hook: impl Hook<AfterInsert<S>>) -> &mut Self {
        self.after_upsert.push_hook(hook);
        self
    }

    /// Started after the statement, not awaited.
    pub fn after_upsert_event(&mut self, event: impl Event<AfterInsert<S>>) -> &mut Self {
        self.after_upsert.push_event(event);
        self
    }
}

impl<S: Send + Sync + 'static> Endpoint for Upsert<S> {
    type State = S;
    type Final = AfterInsert<S>;

    fn common_mut(&mut self) -> &mut EndpointCommon<S, AfterInsert<S>> {
        &mut self.common
    }
}

impl<S: Send + Sync + 'static> WriteEndpoint for Upsert<S> {
    fn write_parts(&mut self) -> WriteParts<'_> {
        WriteParts { form: &mut self.form, references: &mut self.references }
    }
}

impl<S: Send + Sync + 'static> super::ChangingEndpoint for Upsert<S> {}
