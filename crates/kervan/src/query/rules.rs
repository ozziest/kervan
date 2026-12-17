use super::{Filters, Order};
use crate::include::Include;
use crate::schema::Column;

/// Which `fields` a client may pick.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum FieldsRule {
    /// `fields` is refused (400).
    #[default]
    Closed,
    /// Only these columns.
    List(Vec<Column>),
    /// Any column of the table.
    Any,
}

/// The query features an endpoint opened. Everything is closed by
/// default; a feature the client uses without it being opened is a 400 that names it.
#[derive(Clone, Debug, Default)]
pub struct QueryRules {
    pub(crate) fields: FieldsRule,
    pub(crate) sort_by: Vec<Column>,
    pub(crate) default_sort: Vec<(Column, Order)>,
    pub(crate) filters: Option<Filters>,
    pub(crate) with_trashed: bool,
    pub(crate) includes: Vec<Include>,
}

impl QueryRules {
    /// `?fields=id,name` may pick from these columns (appends).
    pub(crate) fn add_fields(&mut self, columns: impl IntoIterator<Item = Column>) {
        let mut list = match std::mem::take(&mut self.fields) {
            FieldsRule::List(list) => list,
            _ => Vec::new(),
        };
        for column in columns {
            if !list.contains(&column) {
                list.push(column);
            }
        }
        self.fields = FieldsRule::List(list);
    }

    pub(crate) fn add_sort_by(&mut self, columns: impl IntoIterator<Item = Column>) {
        for column in columns {
            if !self.sort_by.contains(&column) {
                self.sort_by.push(column);
            }
        }
    }

    /// `fields: id, name · sort: name, age · q: age: =, > · trashed`, for `--explain`.
    pub(crate) fn describe(&self) -> Vec<String> {
        let names = |cs: &[Column]| cs.iter().map(|c| c.name).collect::<Vec<_>>().join(", ");
        let mut parts = Vec::new();
        match &self.fields {
            FieldsRule::Closed => {}
            FieldsRule::List(list) => parts.push(format!("fields: {}", names(list))),
            FieldsRule::Any => parts.push("fields: any".to_string()),
        }
        if !self.sort_by.is_empty() {
            parts.push(format!("sort: {}", names(&self.sort_by)));
        }
        if let Some(filters) = &self.filters {
            parts.push(format!("q: {}", filters.describe()));
        }
        if self.with_trashed {
            parts.push("trashed".to_string());
        }
        if !self.includes.is_empty() {
            parts.push(format!(
                "with: {}",
                self.includes
                    .iter()
                    .map(Include::name)
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        parts
    }
}

/// `ASC` for `.default_sort([asc(users::NAME)])`.
pub fn asc(column: Column) -> (Column, Order) {
    (column, Order::Asc)
}

/// `DESC` for `.default_sort([desc(users::CREATED_AT)])`.
pub fn desc(column: Column) -> (Column, Order) {
    (column, Order::Desc)
}
