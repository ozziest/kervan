use super::table::str_eq;
use super::{Column, ColumnType};

/// `has_one`, `has_many` or `through` (many-to-many over a pivot table).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelationKind {
    /// This row points at one row of the other table (`posts.user_id → users.id`).
    HasOne,
    /// Many rows of the other table point at this row (`users.id ← posts.user_id`).
    HasMany,
    /// Many rows of the other table, linked by the rows of a pivot table
    /// (`students.id ← enrollments.student_id · enrollments.course_id → courses.id`).
    Through,
}

impl RelationKind {
    /// True for `has_many` and `through`: a row has a list of related rows.
    pub fn is_many(self) -> bool {
        !matches!(self, RelationKind::HasOne)
    }
}

/// The pivot table of a `through` relation: its column that holds this table's key, and its
/// column that holds the other table's key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pivot {
    /// `enrollments.student_id`: points at this table.
    pub local: Column,
    /// `enrollments.course_id`: points at the other table.
    pub remote: Column,
}

impl Pivot {
    /// The pivot table's name.
    pub fn table(&self) -> &'static str {
        self.local.table
    }
}

/// A link between two tables. A plain `const`; it creates no route. Argument order always starts
/// at this table and ends at the other one:
///
/// ```
/// use kervan::schema::{Column, ColumnType, Relation};
/// const POSTS_USER_ID: Column = Column::new("posts", "user_id", ColumnType::BigInt);
/// const USERS_ID: Column = Column::new("users", "id", ColumnType::BigInt);
///
/// pub const POST_AUTHOR: Relation = Relation::has_one("author", POSTS_USER_ID, USERS_ID);
/// pub const USER_POSTS: Relation = Relation::has_many("posts", USERS_ID, POSTS_USER_ID);
/// ```
///
/// Many-to-many, over a pivot table that holds one row per link:
///
/// ```
/// use kervan::schema::{Column, ColumnType, Relation};
/// const STUDENTS_ID: Column = Column::new("students", "id", ColumnType::BigInt);
/// const ENROLLMENTS_STUDENT_ID: Column = Column::new("enrollments", "student_id", ColumnType::BigInt);
/// const ENROLLMENTS_COURSE_ID: Column = Column::new("enrollments", "course_id", ColumnType::BigInt);
/// const COURSES_ID: Column = Column::new("courses", "id", ColumnType::BigInt);
///
/// pub const STUDENT_COURSES: Relation = Relation::through(
///     "courses",
///     STUDENTS_ID,            // this table's key
///     ENROLLMENTS_STUDENT_ID, // pivot → this table
///     ENROLLMENTS_COURSE_ID,  // pivot → the other table
///     COURSES_ID,             // the other table's key
/// );
/// ```
///
/// A `through` relation whose pivot columns are of two tables, or whose keys do not fit each
/// other, does not compile:
///
/// ```compile_fail
/// use kervan::schema::{Column, ColumnType, Relation};
/// const STUDENTS_ID: Column = Column::new("students", "id", ColumnType::BigInt);
/// const ENROLLMENTS_STUDENT_ID: Column = Column::new("enrollments", "student_id", ColumnType::BigInt);
/// const GRADES_COURSE_ID: Column = Column::new("grades", "course_id", ColumnType::BigInt);
/// const COURSES_ID: Column = Column::new("courses", "id", ColumnType::BigInt);
/// const BAD: Relation = Relation::through("courses", STUDENTS_ID, ENROLLMENTS_STUDENT_ID, GRADES_COURSE_ID, COURSES_ID);
/// ```
///
/// `name` is used as written (no case changes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Relation {
    pub name: &'static str,
    pub kind: RelationKind,
    /// The column of this table: the foreign key for `has_one`, the key for `has_many` and
    /// `through`.
    pub local: Column,
    /// The column of the other table: its key for `has_one` and `through`, its foreign key for
    /// `has_many`.
    pub remote: Column,
    /// `through` only: the pivot table's two columns.
    pub pivot: Option<Pivot>,
}

impl Relation {
    /// `posts.user_id → users.id`: `has_one("author", posts::USER_ID, users::ID)`.
    pub const fn has_one(name: &'static str, local_fk: Column, remote_key: Column) -> Self {
        Self::new(name, RelationKind::HasOne, local_fk, remote_key, None)
    }

    /// `users.id ← posts.user_id`: `has_many("posts", users::ID, posts::USER_ID)`.
    pub const fn has_many(name: &'static str, local_key: Column, remote_fk: Column) -> Self {
        Self::new(name, RelationKind::HasMany, local_key, remote_fk, None)
    }

    /// `students.id ← enrollments.student_id · enrollments.course_id → courses.id`:
    /// `through("courses", students::ID, enrollments::STUDENT_ID, enrollments::COURSE_ID, courses::ID)`.
    ///
    /// Checked while compiling: both pivot columns are of one table, and each key fits the pivot
    /// column that holds it (both integers, both text, or the same type).
    pub const fn through(
        name: &'static str,
        local_key: Column,
        pivot_local: Column,
        pivot_remote: Column,
        remote_key: Column,
    ) -> Self {
        assert!(
            str_eq(pivot_local.table, pivot_remote.table),
            "Relation::through: both pivot columns must be of the same table"
        );
        assert!(
            !str_eq(pivot_local.name, pivot_remote.name),
            "Relation::through: the two pivot columns must be different columns"
        );
        assert!(
            !str_eq(pivot_local.table, local_key.table) && !str_eq(pivot_local.table, remote_key.table),
            "Relation::through: the pivot table must be a third table"
        );
        assert!(
            fits(local_key.ty, pivot_local.ty),
            "Relation::through: this table's key and the pivot column that holds it have different types"
        );
        assert!(
            fits(remote_key.ty, pivot_remote.ty),
            "Relation::through: the other table's key and the pivot column that holds it have different types"
        );
        Self::new(
            name,
            RelationKind::Through,
            local_key,
            remote_key,
            Some(Pivot { local: pivot_local, remote: pivot_remote }),
        )
    }

    const fn new(name: &'static str, kind: RelationKind, local: Column, remote: Column, pivot: Option<Pivot>) -> Self {
        // `const` evaluation: a bad relation stops compilation.
        assert!(!name.is_empty(), "a relation needs a name");
        Self { name, kind, local, remote, pivot }
    }

    /// `posts.user_id → users.id`, or
    /// `students.id ← enrollments.student_id · enrollments.course_id → courses.id`.
    pub fn describe(&self) -> String {
        match (self.kind, self.pivot) {
            (RelationKind::HasOne, _) => format!("{} → {}", self.local.qualified(), self.remote.qualified()),
            (RelationKind::Through, Some(pivot)) => format!(
                "{} ← {} · {} → {}",
                self.local.qualified(),
                pivot.local.qualified(),
                pivot.remote.qualified(),
                self.remote.qualified()
            ),
            _ => format!("{} ← {}", self.local.qualified(), self.remote.qualified()),
        }
    }
}

/// A key and the column that holds it: both integers, both text, or the same type.
const fn fits(key: ColumnType, holder: ColumnType) -> bool {
    match (key, holder) {
        (ColumnType::Integer | ColumnType::BigInt, ColumnType::Integer | ColumnType::BigInt) => true,
        (ColumnType::Text | ColumnType::Varchar(_), ColumnType::Text | ColumnType::Varchar(_)) => true,
        (ColumnType::Enum(a), ColumnType::Enum(b)) => {
            str_eq(a.type_name, b.type_name) && a.values.len() == b.values.len()
        }
        (ColumnType::Real, ColumnType::Real)
        | (ColumnType::Boolean, ColumnType::Boolean)
        | (ColumnType::Timestamp, ColumnType::Timestamp)
        | (ColumnType::Date, ColumnType::Date)
        | (ColumnType::Time, ColumnType::Time)
        | (ColumnType::Uuid, ColumnType::Uuid)
        | (ColumnType::Numeric, ColumnType::Numeric)
        | (ColumnType::Json, ColumnType::Json)
        | (ColumnType::Blob, ColumnType::Blob) => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S_ID: Column = Column::new("students", "id", ColumnType::BigInt);
    const E_SID: Column = Column::new("enrollments", "student_id", ColumnType::Integer);
    const E_CID: Column = Column::new("enrollments", "course_id", ColumnType::BigInt);
    const C_ID: Column = Column::new("courses", "id", ColumnType::BigInt);
    const COURSES: Relation = Relation::through("courses", S_ID, E_SID, E_CID, C_ID);

    #[test]
    fn through_keeps_the_pivot_and_describes_the_path() {
        assert_eq!(COURSES.kind, RelationKind::Through);
        assert!(COURSES.kind.is_many());
        assert_eq!(COURSES.pivot.unwrap().table(), "enrollments");
        assert_eq!(COURSES.describe(), "students.id ← enrollments.student_id · enrollments.course_id → courses.id");
    }

    #[test]
    fn keys_fit_their_holders() {
        assert!(fits(ColumnType::BigInt, ColumnType::Integer));
        assert!(fits(ColumnType::Varchar(10), ColumnType::Text));
        assert!(!fits(ColumnType::Uuid, ColumnType::Text));
        assert!(!fits(ColumnType::BigInt, ColumnType::Text));
    }
}
