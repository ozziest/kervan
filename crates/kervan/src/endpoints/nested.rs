use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde_json::Value;

use super::Key;
use crate::context::{EndpointInfo, NestedInput, NestedPayload, NestedRow, NestedRows};
use crate::db::Db;
use crate::error::{ApiError, Halt};
use crate::hooks::BoxFuture;
use crate::hooks::{Hook, Slot};
use crate::http::Request;
use crate::i18n::Message;
use crate::record::Record;
use crate::rules::Rules;
use crate::schema::{Column, Relation, RelationKind, Table};
use crate::view::{Presenter, View};

/// A relation an `insert` may write in the same request: the parent row and its related rows in
/// one transaction. Only the relations named on the endpoint are written, only in the modes
/// named here, and only the columns listed in `.create([..])`.
///
/// ```ignore
/// posts.insert()
///     .fillable([posts::TITLE])
///     .nested(
///         Nested::has_one(POST_AUTHOR, views::public_user())
///             .create([users::NAME, users::EMAIL])   // {"author": {"name": .., "email": ..}}
///             .or_link(),                            // or {"author": {"id": 5}}
///     )
///     .nested(Nested::has_many(POST_COMMENTS, View::raw(&comments::TABLE)).create([comments::BODY]).max_items(20))
///     .nested(Nested::through(POST_TAGS, View::raw(&tags::TABLE)).link().max_items(10)); // {"tags": [1, 2]}
/// ```
///
/// The body key is the relation's name. The view shapes the written rows in the response (like
/// `Include::new`, it is required so hidden columns stay visible in review).
///
/// | Constructor | Modes | Body |
/// |---|---|---|
/// | `has_one` | `.create([..])`, `.or_link()` / `.link()` | an object; `{"id": 5}` links |
/// | `has_many` | `.create([..])` + `.max_items(n)` | a list of objects |
/// | `through` | `.link()` + `.max_items(n)` (+ `.pivot_timestamps([..])`) | a list of keys |
///
/// Server values and hooks, per written row (for `through`: per pivot row, which needs
/// `.pivot(&TABLE)`): `.key(Key::uuid_v7())`, `.position(col)`, `.before_each(hook)`,
/// `.before_write(hook)`, `.after_write(hook)`.
pub struct Nested<S> {
    pub(crate) kind: RelationKind,
    pub(crate) relation: Relation,
    pub(crate) view: View,
    /// `.create([..])`: the columns a new related row may take from the body.
    pub(crate) create: Option<Vec<Column>>,
    /// `.or_link()` / `.link()`: an existing row may be named by its key.
    pub(crate) link: bool,
    pub(crate) rules: Option<Rules>,
    pub(crate) max_items: Option<usize>,
    pub(crate) timestamps: Option<(Column, Column)>,
    /// `through`: pivot columns set to the current time on each new link row.
    pub(crate) pivot_timestamps: Vec<Column>,
    /// Set by `Api::build()`: the view plus the app maps.
    pub(crate) presenter: Presenter,
    /// Set by `Api::build()`: the related table's soft delete column, when a resource has one.
    pub(crate) soft_delete: Option<Column>,
    /// `through` + `.pivot(&TABLE)`: pivot rows are written one by one, as records, so `.key`,
    /// `.position` and the hooks apply to them.
    pub(crate) pivot_table: Option<&'static Table>,
    /// `.key(..)`: the written row's primary key is generated.
    pub(crate) key: Option<Key>,
    /// `.position(col)`: the row's place in the body list (0, 1, 2 …).
    pub(crate) position: Option<Column>,
    pub(crate) before_each: Slot<NestedRow<S>>,
    pub(crate) before_write: Slot<NestedRows<S>>,
    pub(crate) after_write: Slot<NestedRows<S>>,
    /// `.replace()` / `.append()` / `.sync()`: what an update or patch does with the rows that
    /// are already there. Ignored on insert.
    pub(crate) change: Option<Change>,
    pub(crate) before_remove: Slot<NestedRows<S>>,
    /// `.input(hook)`: the app's own body shape.
    pub(crate) input: Option<InputHook<S>>,
    /// `.body_key(..)`: the body key, when it is not the relation's name.
    pub(crate) body_key: Option<&'static str>,
}

/// What an update or patch does with the related rows already there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    /// The sent list takes the place of the stored one: old rows are removed, new ones written.
    Replace,
    /// The sent rows are added; stored ones stay.
    Append,
    /// `has_many`: a row with its key updates that row, one without is added, a stored row the
    /// list leaves out is removed.
    Sync,
}

impl Change {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Change::Replace => "replace",
            Change::Append => "append",
            Change::Sync => "sync",
        }
    }
}

/// What `.input(hook)` needs at request time, with `T` erased.
pub(crate) struct InputCall<S> {
    pub req: Request,
    pub db: Db,
    pub state: Arc<S>,
    pub endpoint: EndpointInfo,
    pub action: crate::policy::Action,
    pub name: &'static str,
    pub value: Value,
    pub parent: Record,
}

type InputRun<S> = dyn Fn(InputCall<S>) -> BoxFuture<Result<(Record, Option<NestedPayload>), Halt>> + Send + Sync;

pub(crate) struct InputHook<S> {
    pub run: Arc<InputRun<S>>,
    /// The JSON Schema of `T`, for the OpenAPI document.
    pub schema: fn() -> Value,
    /// The hook's full path, for `--explain`.
    pub hook: &'static str,
}

impl<S> Clone for InputHook<S> {
    fn clone(&self) -> Self {
        Self { run: Arc::clone(&self.run), schema: self.schema, hook: self.hook }
    }
}

/// `T`'s JSON Schema, inlined (no `$ref`), without the `$schema` key.
fn schema_of<T: schemars::JsonSchema>() -> Value {
    let generator = schemars::generate::SchemaSettings::draft2020_12()
        .with(|s| s.inline_subschemas = true)
        .into_generator();
    let mut schema = generator.into_root_schema_for::<T>().to_value();
    if let Some(object) = schema.as_object_mut() {
        object.remove("$schema");
        // The Rust type's name (`Array_of_string`, `AudienceIn`) means nothing to a client.
        object.remove("title");
    }
    schema
}

impl<S> Clone for Nested<S> {
    fn clone(&self) -> Self {
        Self {
            kind: self.kind,
            relation: self.relation,
            view: self.view.clone(),
            create: self.create.clone(),
            link: self.link,
            rules: self.rules.clone(),
            max_items: self.max_items,
            timestamps: self.timestamps,
            pivot_timestamps: self.pivot_timestamps.clone(),
            presenter: self.presenter.clone(),
            soft_delete: self.soft_delete,
            pivot_table: self.pivot_table,
            key: self.key,
            position: self.position,
            before_each: self.before_each.clone(),
            before_write: self.before_write.clone(),
            after_write: self.after_write.clone(),
            change: self.change,
            before_remove: self.before_remove.clone(),
            input: self.input.clone(),
            body_key: self.body_key,
        }
    }
}

impl<S> std::fmt::Debug for Nested<S> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Nested")
            .field("relation", &self.relation.name)
            .field("modes", &self.modes())
            .finish_non_exhaustive()
    }
}

impl<S: Send + Sync + 'static> Nested<S> {
    fn new(kind: RelationKind, relation: Relation, view: View) -> Self {
        Self {
            kind,
            relation,
            view,
            create: None,
            link: false,
            rules: None,
            max_items: None,
            timestamps: None,
            pivot_timestamps: Vec::new(),
            presenter: Presenter::default(),
            soft_delete: None,
            pivot_table: None,
            key: None,
            position: None,
            before_each: Slot::new("before_each"),
            before_write: Slot::new("before_write"),
            after_write: Slot::new("after_write"),
            change: None,
            before_remove: Slot::new("before_remove"),
            input: None,
            body_key: None,
        }
    }

    /// A row this row points at (`posts.user_id → users.id`). It is written first, then its
    /// key goes into the parent's foreign key.
    pub fn has_one(relation: Relation, view: View) -> Self {
        Self::new(RelationKind::HasOne, relation, view)
    }

    /// Rows that point at this row (`posts.id ← comments.post_id`). They are written after the
    /// parent; Kervan sets their foreign key, the client cannot send it. Needs `.max_items(n)`.
    pub fn has_many(relation: Relation, view: View) -> Self {
        Self::new(RelationKind::HasMany, relation, view)
    }

    /// Existing rows linked over a pivot table. `.link()` is the only mode: one pivot row per
    /// key sent. Needs `.max_items(n)`.
    pub fn through(relation: Relation, view: View) -> Self {
        Self::new(RelationKind::Through, relation, view)
    }

    /// A new related row may be created from these columns (appends). Other keys are a 400.
    pub fn create(mut self, columns: impl IntoIterator<Item = Column>) -> Self {
        let list = self.create.get_or_insert_with(Vec::new);
        for column in columns {
            if !list.contains(&column) {
                list.push(column);
            }
        }
        self
    }

    /// `has_one` after `.create(..)`: `{"author": {"id": 5}}` links an existing row instead.
    pub fn or_link(self) -> Self {
        self.link()
    }

    /// Existing rows may be named by their key. The row must be one the client may see (its
    /// table's scope, not soft-deleted), or the request is a 400.
    pub fn link(mut self) -> Self {
        self.link = true;
        self
    }

    /// Rules for a created row (replaces). Without them only the column types are checked. Every
    /// rule column must be in `.create([..])`.
    pub fn validation(mut self, rules: Rules) -> Self {
        self.rules = Some(rules);
        self
    }

    /// `has_many` / `through`: at most `n` items in one request (1 to 1000).
    pub fn max_items(mut self, n: usize) -> Self {
        self.max_items = Some(n);
        self
    }

    /// Sets both columns of a created row to the current time.
    pub fn timestamps(mut self, created: Column, updated: Column) -> Self {
        self.timestamps = Some((created, updated));
        self
    }

    /// `through`: these pivot columns are set to the current time on each link row written
    /// (appends), e.g. a `NOT NULL` `post_tags.created_at`. Other pivot columns get their
    /// database default.
    pub fn pivot_timestamps(mut self, columns: impl IntoIterator<Item = Column>) -> Self {
        for column in columns {
            if !self.pivot_timestamps.contains(&column) {
                self.pivot_timestamps.push(column);
            }
        }
        self
    }

    /// `through`: the pivot table, so pivot rows can take `.key(..)`, `.position(..)` and the
    /// hooks (a pivot with its own `id`, `institution_id`, `sort_order`). Must be the relation's
    /// pivot table (`KERVAN-E117`).
    pub fn pivot(mut self, table: &'static Table) -> Self {
        self.pivot_table = Some(table);
        self
    }

    /// Generates the primary key of each written row (for `through`: of each pivot row). For keys
    /// the database does not generate. The key column may not be in `.create([..])`.
    pub fn key(mut self, key: Key) -> Self {
        self.key = Some(key);
        self
    }

    /// Sets this integer column of each written row to its place in the body list: 0, 1, 2 …
    /// (`sort_order`). Not on `has_one`, and not in `.create([..])`.
    pub fn position(mut self, column: Column) -> Self {
        self.position = Some(column);
        self
    }

    /// Awaited for each row just before it is written: `ctx.row` has every value Kervan sets
    /// (client columns, parent link, fixed columns, timestamps, key, position). Set server values
    /// here (`ctx.row.set(items::INSTITUTION_ID, ..)`), check, or stop with
    /// `ctx.field_error(..)`. An `Err` rolls back the whole request. Appends.
    pub fn before_each(mut self, hook: impl Hook<NestedRow<S>>) -> Self {
        self.before_each.push_hook(hook);
        self
    }

    /// Awaited once, after every `before_each`, with all the relation's rows: change, reorder,
    /// add or remove them (keys are generated already, so one row can point at another). Appends.
    pub fn before_write(mut self, hook: impl Hook<NestedRows<S>>) -> Self {
        self.before_write.push_hook(hook);
        self
    }

    /// The body value in the app's own shape (replaces). Kervan turns it into `T` first (a
    /// `serde` struct that also derives `schemars::JsonSchema`, which documents it in OpenAPI);
    /// a value that does not fit is a `400 validation` on the body key. The hook then gives the
    /// rows to create (`ctx.create(..)`) or the keys to link (`ctx.link(..)`), and may set parent
    /// columns (`ctx.parent.set(..)`). Every usual step still runs on what it gives.
    ///
    /// ```ignore
    /// #[derive(Deserialize, JsonSchema)]
    /// struct AudienceIn { department_ids: Vec<Uuid>, #[serde(default)] employees_only: bool }
    ///
    /// async fn audience_input(mut ctx: NestedInput<AppState, AudienceIn>) -> HookResult<NestedInput<AppState, AudienceIn>> {
    ///     ctx.parent.set(EMPLOYEES_ONLY, ctx.body.employees_only);
    ///     let keys: Vec<String> = ctx.body.department_ids.iter().map(Uuid::to_string).collect();
    ///     ctx.link(keys);
    ///     Ok(ctx)
    /// }
    /// ```
    pub fn input<T>(mut self, hook: impl Hook<NestedInput<S, T>>) -> Self
    where
        T: DeserializeOwned + schemars::JsonSchema + Send + 'static,
    {
        let name = hook.name();
        let hook = Arc::new(hook);
        let run = move |call: InputCall<S>| -> BoxFuture<Result<(Record, Option<NestedPayload>), Halt>> {
            let hook = Arc::clone(&hook);
            Box::pin(async move {
                let body: T = serde_json::from_value(call.value).map_err(|e| {
                    Halt::from(ApiError::validation(vec![(
                        call.name.to_string(),
                        vec![Message::custom("input", format!("Not the expected shape: {e}."))],
                    )]))
                })?;
                let ctx = NestedInput {
                    req: call.req,
                    db: call.db,
                    state: call.state,
                    endpoint: call.endpoint,
                    action: call.action,
                    name: call.name,
                    body,
                    parent: call.parent,
                    output: None,
                };
                let ctx = hook.call(ctx).await?;
                Ok((ctx.parent, ctx.output))
            })
        };
        self.input = Some(InputHook { run: Arc::new(run), schema: schema_of::<T>, hook: name });
        self
    }

    /// On update / patch: the sent list replaces the stored rows (has_many: the old rows are
    /// removed, through: the old links). `before_remove` sees what goes. Ignored on insert.
    pub fn replace(mut self) -> Self {
        self.change = Some(Change::Replace);
        self
    }

    /// On update / patch: the sent rows (or links) are added; the stored ones stay.
    pub fn append(mut self) -> Self {
        self.change = Some(Change::Append);
        self
    }

    /// On update / patch, `has_many` only: a sent row with its key (`{"id": .., "label": ..}`)
    /// updates that row (it must belong to this parent), a row without one is created, and a
    /// stored row the list leaves out is removed. Rows keep their keys, so other tables that
    /// point at them stay valid.
    pub fn sync(mut self) -> Self {
        self.change = Some(Change::Sync);
        self
    }

    /// Awaited on update / patch before stored rows are removed (`.replace()`, `.sync()`), with
    /// the rows that will go (for `through` with `.pivot(..)`: the pivot rows). Clean up what
    /// points at them, refuse with an `Err`, or take a row out of `ctx.rows` to keep it.
    /// Appends.
    pub fn before_remove(mut self, hook: impl Hook<NestedRows<S>>) -> Self {
        self.before_remove.push_hook(hook);
        self
    }

    /// The body key, when it is not the relation's name (`"assignee_ids"` for `assignees`).
    /// The response key stays the relation's name.
    pub fn body_key(mut self, key: &'static str) -> Self {
        self.body_key = Some(key);
        self
    }

    /// Awaited once the relation's rows are written, with the rows as stored. Appends.
    pub fn after_write(mut self, hook: impl Hook<NestedRows<S>>) -> Self {
        self.after_write.push_hook(hook);
        self
    }
}

impl<S> Nested<S> {
    /// The response key (and the name `ctx.nested(..)` takes): the relation's name.
    pub fn name(&self) -> &'static str {
        self.relation.name
    }

    /// Whether the relation may create rows (from `.create([..])` or an `.input(hook)`).
    pub(crate) fn creates(&self) -> bool {
        self.create.is_some() || (self.input.is_some() && self.kind != RelationKind::Through)
    }

    /// The body key: `.body_key(..)`, or the relation's name.
    pub fn key_in_body(&self) -> &'static str {
        self.body_key.unwrap_or(self.relation.name)
    }

    /// Whether written rows go through records (and so through `.key`, `.position` and hooks).
    pub(crate) fn has_row_steps(&self) -> bool {
        self.key.is_some()
            || self.position.is_some()
            || !self.before_each.is_empty()
            || !self.before_write.is_empty()
            || !self.after_write.is_empty()
    }

    /// The modes, for `--explain` and the OpenAPI document: `create`, `link`, `create or link`.
    pub(crate) fn modes(&self) -> &'static str {
        match (self.create.is_some(), self.link) {
            (true, true) => "create or link",
            (true, false) => "create",
            (false, true) => "link",
            (false, false) => "nothing",
        }
    }
}
