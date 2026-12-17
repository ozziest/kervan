use serde_json::Value;

use super::IncludeQuery;
use crate::hooks::{Hook, Slot};
use crate::query::Order;
use crate::schema::{Column, Relation};
use crate::view::{Presenter, View};

/// A relation the client may ask for with `?with=<relation name>`. The view is required, so the
/// shape of related rows (hidden columns!) is always visible in review; `View::raw(&TABLE)`
/// says "as stored" explicitly.
///
/// ```ignore
/// show().include(
///     Include::new(POST_AUTHOR, views::public_user())
///         .fields([users::ID, users::NAME])          // ?with=author{name}
///         .include(Include::new(USER_ROLE, views::role())),
/// )
/// paginate().include_spec(
///     Include::new(POST_COMMENTS, views::comment()).order_by([desc(comments::ID)]).limit(20),
/// )
/// ```
///
/// A has_many or through include says how many rows a parent may get: `.limit(n)` (1 to 1000, the first n
/// in `order_by` order) or `.unlimited("why")`. Without one, `Api::build()` stops (KERVAN-E054),
/// so a parent with a million comments never sends them all by accident.
#[derive(Clone)]
pub struct Include {
    pub(crate) relation: Relation,
    pub(crate) view: View,
    pub(crate) fields: Option<Vec<Column>>,
    pub(crate) children: Vec<Include>,
    pub(crate) soft_delete: Option<Column>,
    pub(crate) order: Vec<(Column, Order)>,
    /// `.where_eq(..)`: conditions on the related rows, checked by `Api::build()`.
    pub(crate) scope: Vec<(Column, Value)>,
    /// has_many: at most this many rows per parent (`.limit(n)`).
    pub(crate) limit: Option<u64>,
    /// has_many / through: every row, and the reason written down (`.unlimited("why")`).
    pub(crate) unlimited: Option<&'static str>,
    /// through: pivot columns sent with each row under `"pivot"` (`.pivot([..])`).
    pub(crate) pivot: Vec<Column>,
    /// `.before_query(..)` hooks, in order.
    pub(crate) before_query: Slot<IncludeQuery>,
    /// The include's view plus the app maps, set by `Api::build()`.
    pub(crate) presenter: Presenter,
    /// `Api::scope(..)` of every table, set by `Api::build()`.
    pub(crate) row_scopes: crate::scope::Scopes,
}

impl Include {
    pub fn new(relation: Relation, view: View) -> Self {
        Self {
            relation,
            view,
            fields: None,
            children: Vec::new(),
            soft_delete: None,
            order: Vec::new(),
            scope: Vec::new(),
            limit: None,
            unlimited: None,
            pivot: Vec::new(),
            before_query: Slot::new("before_query"),
            presenter: Presenter::default(),
            row_scopes: crate::scope::Scopes::default(),
        }
    }

    /// `?with=author{name}` may pick these columns of the related table (appends). Without it,
    /// related rows always come whole (minus the view's hidden columns).
    pub fn fields(mut self, columns: impl IntoIterator<Item = Column>) -> Self {
        let list = self.fields.get_or_insert_with(Vec::new);
        for column in columns {
            if !list.contains(&column) {
                list.push(column);
            }
        }
        self
    }

    /// A nested include: `?with=author{role}` (appends).
    pub fn include(mut self, child: Include) -> Self {
        self.children.push(child);
        self
    }

    /// The related table's soft delete column: deleted related rows never come.
    pub fn soft_delete(mut self, column: Column) -> Self {
        self.soft_delete = Some(column);
        self
    }

    /// The order of has_many rows (replaces). The related primary key is always added last.
    pub fn order_by(mut self, order: impl IntoIterator<Item = (Column, Order)>) -> Self {
        self.order = order.into_iter().collect();
        self
    }

    /// Only related rows where `column = value` come (appends): `.where_eq(comments::APPROVED,
    /// true)`. The column must be of the related table and the value of its type, or
    /// `Api::build()` stops (KERVAN-E053). For a has_one include, a row that does not match comes
    /// as `null`.
    pub fn where_eq(mut self, column: Column, value: impl Into<Value>) -> Self {
        self.scope.push((column, value.into()));
        self
    }

    /// A hook on the related rows' query (appends), e.g. to show only what the logged-in user may
    /// see. It runs once per request, only when the client asks for this relation, before Kervan
    /// adds its own conditions, so it can narrow the rows but never widen them. It may not set
    /// an order, limit or offset (`order_by` and `limit` here do that); doing so is a 500.
    /// See `IncludeQuery` for reading the session.
    pub fn before_query(mut self, hook: impl Hook<IncludeQuery>) -> Self {
        self.before_query.push_hook(hook);
        self
    }

    /// has_many: at most `n` rows per parent (1 to 1000), the first ones in `order_by` order
    /// (primary key ascending by default). One query per relation still loads every parent's rows.
    /// The response does not say that a list was cut; open a paginated endpoint for the rest.
    pub fn limit(mut self, n: u64) -> Self {
        self.limit = Some(n);
        self
    }

    /// has_many: every related row, with the reason in the code (`"a post has at most 5 tags"`),
    /// so review sees that the list was left open on purpose.
    pub fn unlimited(mut self, reason: &'static str) -> Self {
        self.unlimited = Some(reason);
        self
    }

    /// through: these pivot columns come with each related row, under `"pivot"` (appends):
    /// `.pivot([enrollments::ENROLLED_AT, enrollments::GRADE])` →
    /// `{"id": 10, "title": "Math", "pivot": {"enrolled_at": "..", "grade": 85}}`. They belong to
    /// the link, not to either row. Only on a through include, only columns of its pivot table
    /// (KERVAN-E090).
    pub fn pivot(mut self, columns: impl IntoIterator<Item = Column>) -> Self {
        for column in columns {
            if !self.pivot.contains(&column) {
                self.pivot.push(column);
            }
        }
        self
    }

    pub fn name(&self) -> &'static str {
        self.relation.name
    }

    /// `author (posts.user_id → users.id) {role (..)}`, for `--explain`.
    pub fn describe(&self) -> String {
        let mut text = format!("{} ({})", self.relation.name, self.relation.describe());
        if let Some(fields) = &self.fields {
            text.push_str(&format!(" fields: {}", fields.iter().map(|c| c.name).collect::<Vec<_>>().join(", ")));
        }
        for (column, value) in &self.scope {
            text.push_str(&format!(" where {} = {value}", column.qualified()));
        }
        if !self.pivot.is_empty() {
            text.push_str(&format!(
                " pivot: {}",
                self.pivot
                    .iter()
                    .map(|c| c.name)
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if let Some(n) = self.limit {
            text.push_str(&format!(" limit {n} per parent"));
        }
        if let Some(reason) = self.unlimited {
            text.push_str(&format!(" unlimited ({reason})"));
        }
        for step in self.before_query.step_names() {
            text.push_str(&format!(" {step}"));
        }
        let view = self.presenter.describe();
        if !view.is_empty() {
            text.push_str(&format!(" [{view}]"));
        }
        if !self.children.is_empty() {
            text.push_str(&format!(
                " {{{}}}",
                self.children
                    .iter()
                    .map(Include::describe)
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        text
    }
}

impl std::fmt::Debug for Include {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.describe())
    }
}
