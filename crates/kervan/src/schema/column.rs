use super::ColumnType;

/// One column of a table. A small `Copy` value; generated code declares one `const` per column:
///
/// ```
/// use kervan::schema::{Column, ColumnType};
/// pub const EMAIL: Column = Column::new("users", "email", ColumnType::Varchar(255));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Column {
    /// Table name. Always a `&'static str` from generated code, never client input.
    pub table: &'static str,
    /// Column name. Always a `&'static str` from generated code, never client input.
    pub name: &'static str,
    pub ty: ColumnType,
    pub nullable: bool,
}

impl Column {
    pub const fn new(table: &'static str, name: &'static str, ty: ColumnType) -> Self {
        Self { table, name, ty, nullable: false }
    }

    /// Marks the column as accepting `NULL`.
    pub const fn nullable(mut self) -> Self {
        self.nullable = true;
        self
    }

    /// `users.email`
    pub fn qualified(&self) -> String {
        format!("{}.{}", self.table, self.name)
    }
}
