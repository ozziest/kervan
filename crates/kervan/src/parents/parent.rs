use crate::schema::{Column, Fixed, FixedEq, Relation, RelationKind};

/// One parent level of a nested resource:
///
/// ```
/// # use kervan::schema::{Column, ColumnType};
/// # const USERS_ID: Column = Column::new("users", "id", ColumnType::BigInt);
/// # const POSTS_USER_ID: Column = Column::new("posts", "user_id", ColumnType::BigInt);
/// use kervan::parents::Parent;
/// // /users/{user_id}/posts: users.id = {user_id}, posts.user_id = {user_id}
/// let parent = Parent::new("users", USERS_ID).param("user_id").link(POSTS_USER_ID);
/// ```
///
/// `param` and `link` are required (`KERVAN-E018`); nothing is derived from names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Parent {
    pub(crate) segment: &'static str,
    pub(crate) key: Column,
    pub(crate) param: Option<&'static str>,
    pub(crate) link: Option<Column>,
    pub(crate) soft_delete: Option<Column>,
    /// The fixed conditions of the relation it was made from (`from_relation`).
    pub(crate) fixed: Fixed,
}

impl Parent {
    /// `segment` is the URL segment (written as is); `key` the parent column the URL value is
    /// matched against (usually its primary key).
    pub fn new(segment: &'static str, key: Column) -> Self {
        Self { segment, key, param: None, link: None, soft_delete: None, fixed: Fixed::EMPTY }
    }

    /// The path parameter name: `param("user_id")` → `/users/{user_id}/..`.
    pub fn param(mut self, name: &'static str) -> Self {
        self.param = Some(name);
        self
    }

    /// The column of the next level (the resource's table, or the next parent's table) that
    /// holds this parent's key: `link(posts::USER_ID)`.
    pub fn link(mut self, column: Column) -> Self {
        self.link = Some(column);
        self
    }

    /// The parent table's soft delete column: a soft-deleted parent is a 404.
    pub fn soft_delete(mut self, column: Column) -> Self {
        self.soft_delete = Some(column);
        self
    }

    /// Key and link from a relation between the parent and the next level, in either direction:
    /// `has_many("posts", users::ID, posts::USER_ID)` or `has_one("author", posts::USER_ID, users::ID)`;
    /// for a `through` relation the link is the pivot column that holds the parent's key.
    /// The param still has to be named: `.param("user_id")`.
    ///
    /// The relation's fixed conditions ([`Relation::where_eq`]) come along: with
    /// `has_many("audiences", activities::ID, audiences::TARGET_ID).where_eq(audiences::TARGET_TYPE,
    /// "activities")`, `/activities/{activity_id}/audiences` reads only rows with
    /// `target_type = 'activities'`, and insert sets it. For `has_one` they are checked on the
    /// parent row instead (a parent of another type is a 404). A `through` resource gets them from
    /// `Resource::through(..)`.
    pub fn from_relation(relation: Relation, segment: &'static str) -> Self {
        let (key, link) = match relation.kind {
            RelationKind::HasMany => (relation.local, relation.remote),
            RelationKind::HasOne => (relation.remote, relation.local),
            // The pivot column that holds the parent's key (a resource opened with `.through(..)`).
            RelationKind::Through => (relation.local, relation.pivot.map_or(relation.remote, |p| p.local)),
        };
        let mut parent = Self::new(segment, key).link(link);
        if relation.kind != RelationKind::Through {
            parent.fixed = relation.fixed;
        }
        parent
    }

    /// The fixed conditions on the parent's own table (checked with the parent row).
    pub(crate) fn own_fixed(&self) -> impl Iterator<Item = FixedEq> + '_ {
        self.fixed.on(self.key.table)
    }

    /// The fixed conditions on the next level's table (filtered on reads, set on insert).
    pub(crate) fn link_fixed(&self) -> impl Iterator<Item = FixedEq> + '_ {
        let table = self.link.map(|l| l.table);
        self.fixed
            .iter()
            .filter(move |eq| Some(eq.column.table) == table)
    }
}
