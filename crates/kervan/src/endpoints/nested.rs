use crate::rules::Rules;
use crate::schema::{Column, Relation, RelationKind};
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
#[derive(Clone, Debug)]
pub struct Nested {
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
}

impl Nested {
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

    /// The body key and the response key: the relation's name.
    pub fn name(&self) -> &'static str {
        self.relation.name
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
