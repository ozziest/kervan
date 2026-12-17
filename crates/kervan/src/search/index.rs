use serde_json::{Map, Value};

use super::SearchError;
use crate::record::Record;
use crate::schema::{Column, Table};

/// What one search index holds: the text columns searched, the key columns kept for filters
/// (parent link, `where_eq`), and nothing else. A `const`, written once:
///
/// ```
/// use kervan::schema::{Column, ColumnType, Table};
/// use kervan::search::SearchIndex;
/// const ID: Column = Column::new("posts", "id", ColumnType::BigInt);
/// const USER_ID: Column = Column::new("posts", "user_id", ColumnType::BigInt);
/// const TITLE: Column = Column::new("posts", "title", ColumnType::Text);
/// const TABLE: Table = Table::new("posts", ID, &[ID, USER_ID, TITLE]);
///
/// pub const POSTS_INDEX: SearchIndex = SearchIndex::new("posts", &TABLE)
///     .fields(&[TITLE])      // searched text
///     .keys(&[USER_ID]);     // kept for filters, not searched
/// ```
///
/// A document is the primary key plus these columns. No other column reaches the engine: a
/// column hidden by a view must be listed on purpose with `allow_hidden` (`KERVAN-E049`).
#[derive(Debug, Clone, Copy)]
pub struct SearchIndex {
    /// The index name, written as is (`[a-z0-9_-]+`, `KERVAN-E047`). An engine may add a prefix.
    pub name: &'static str,
    pub table: &'static Table,
    /// Text columns the search text is matched against (text, varchar or enum).
    pub fields: &'static [Column],
    /// Columns kept for exact filters: a nested resource's link column, `where_eq` columns.
    pub keys: &'static [Column],
    /// The resource's soft delete column: a row with a value here is removed from the index.
    pub soft_delete: Option<Column>,
    /// `true`: no typo tolerance (default: `false`, typos within the engine's limit match).
    pub exact: bool,
    /// Columns hidden by a view that may still go to the engine, each with the reason.
    pub allow_hidden: &'static [(Column, &'static str)],
    /// How much a match in a field counts, 1 to 10 (`KERVAN-E047`). A field not listed counts 1.
    pub weights: &'static [(Column, u8)],
}

impl SearchIndex {
    pub const fn new(name: &'static str, table: &'static Table) -> Self {
        Self { name, table, fields: &[], keys: &[], soft_delete: None, exact: false, allow_hidden: &[], weights: &[] }
    }

    /// The searched text columns (replaces).
    pub const fn fields(mut self, columns: &'static [Column]) -> Self {
        self.fields = columns;
        self
    }

    /// Columns kept for exact filters, never searched (replaces).
    pub const fn keys(mut self, columns: &'static [Column]) -> Self {
        self.keys = columns;
        self
    }

    /// The soft delete column of the table's resources (required when they have one,
    /// `KERVAN-E050`).
    pub const fn soft_delete(mut self, column: Column) -> Self {
        self.soft_delete = Some(column);
        self
    }

    /// Turns typo tolerance off: words must match as written (case aside).
    pub const fn exact(mut self) -> Self {
        self.exact = true;
        self
    }

    /// Lets columns a view hides go to the engine anyway, each with the reason (replaces).
    pub const fn allow_hidden(mut self, columns: &'static [(Column, &'static str)]) -> Self {
        self.allow_hidden = columns;
        self
    }

    /// How much a match in some fields counts, 1 to 10 (replaces). `&[(TITLE, 3)]`: a word in the
    /// title counts three times a word in another field. Only the order of results changes;
    /// which rows match does not, and the index needs no rebuild.
    pub const fn weights(mut self, weights: &'static [(Column, u8)]) -> Self {
        self.weights = weights;
        self
    }

    /// The weight of a field: its entry in `weights`, else 1.
    pub fn weight(&self, column: Column) -> u8 {
        self.weights
            .iter()
            .find(|(c, _)| *c == column)
            .map_or(1, |(_, w)| *w)
    }

    /// True when `column` is stored in the index (as a field or a key).
    pub fn stores(&self, column: Column) -> bool {
        self.fields.contains(&column) || self.keys.contains(&column)
    }

    /// The primary key of a row, as the document id.
    pub(crate) fn id_of(&self, record: &Record) -> Result<Value, SearchError> {
        match record.get_named(self.table.primary_key.name) {
            Some(value) if !value.is_null() => Ok(value.clone()),
            _ => Err(SearchError::Rejected(format!(
                "a `{}` row without its primary key cannot be indexed",
                self.table.name
            ))),
        }
    }

    /// True when the row is soft-deleted (and so must not be in the index).
    pub(crate) fn is_deleted(&self, record: &Record) -> bool {
        self.soft_delete
            .and_then(|column| record.get_named(column.name))
            .is_some_and(|value| !value.is_null())
    }

    /// The document of a row: its primary key, `fields` and `keys`. Nothing else is copied.
    pub fn document(&self, record: &Record) -> Result<SearchDoc, SearchError> {
        let id = self.id_of(record)?;
        let mut values = Map::new();
        for column in self.fields.iter().chain(self.keys) {
            let value = record
                .get_named(column.name)
                .cloned()
                .unwrap_or(Value::Null);
            values.insert(column.name.to_string(), value);
        }
        Ok(SearchDoc { id, values })
    }
}

/// One document: the row's primary key and the index's columns.
#[derive(Debug, Clone, PartialEq)]
pub struct SearchDoc {
    pub id: Value,
    /// Column name → value, only the index's `fields` and `keys`.
    pub values: Map<String, Value>,
}
