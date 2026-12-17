use super::Column;

/// A table: its name, primary key and columns.
///
/// `Table::new` is a `const fn` that checks itself. A broken generated schema does not compile:
///
/// ```compile_fail
/// use kervan::schema::{Column, ColumnType, Table};
/// const ID: Column = Column::new("users", "id", ColumnType::BigInt);
/// const OTHER: Column = Column::new("posts", "title", ColumnType::Text);
/// const TABLE: Table = Table::new("users", ID, &[ID, OTHER]); // error: column of another table
/// ```
#[derive(Debug)]
pub struct Table {
    pub name: &'static str,
    pub primary_key: Column,
    pub columns: &'static [Column],
}

impl Table {
    pub const fn new(name: &'static str, primary_key: Column, columns: &'static [Column]) -> Self {
        if !str_eq(primary_key.table, name) {
            panic!("Table::new: the primary key belongs to another table");
        }
        let mut i = 0;
        let mut pk_found = false;
        while i < columns.len() {
            if !str_eq(columns[i].table, name) {
                panic!("Table::new: a column belongs to another table");
            }
            if str_eq(columns[i].name, primary_key.name) {
                pk_found = true;
            }
            let mut j = i + 1;
            while j < columns.len() {
                if str_eq(columns[i].name, columns[j].name) {
                    panic!("Table::new: duplicate column name");
                }
                j += 1;
            }
            i += 1;
        }
        if !pk_found {
            panic!("Table::new: primary key is not in the column list");
        }
        Self { name, primary_key, columns }
    }

    /// Finds a column by name. Used to decode rows; client input never selects columns this way
    /// without an explicit allow-list.
    pub fn find(&self, name: &str) -> Option<Column> {
        self.columns.iter().copied().find(|c| c.name == name)
    }

    /// True when `column` is one of this table's columns.
    pub fn contains(&self, column: &Column) -> bool {
        column.table == self.name && self.columns.iter().any(|c| c.name == column.name)
    }
}

pub(crate) const fn str_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::ColumnType;

    const ID: Column = Column::new("users", "id", ColumnType::BigInt);
    const NAME: Column = Column::new("users", "name", ColumnType::Varchar(50));
    const TABLE: Table = Table::new("users", ID, &[ID, NAME]);

    #[test]
    fn finds_columns() {
        assert_eq!(TABLE.find("name"), Some(NAME));
        assert_eq!(TABLE.find("nope"), None);
        assert!(TABLE.contains(&ID));
        assert!(!TABLE.contains(&Column::new("posts", "id", ColumnType::BigInt)));
    }
}
