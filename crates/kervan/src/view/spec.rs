use super::RecordMap;
use crate::error::Halt;
use crate::http::Request;
use crate::record::Record;
use crate::schema::{Column, ColumnType, Table};

/// What a row of `table` looks like in a response.
///
/// ```ignore
/// pub fn public_user() -> View {
///     View::new(&users::TABLE).hide([users::PASSWORD]).map(add_fullname)
/// }
///
/// fn add_fullname(mut record: Record, _req: &Request) -> Result<Record, Halt> {
///     let name = record.require_str(users::NAME)?.to_string();
///     record.set_extra("fullname", name);
///     Ok(record)
/// }
/// ```
///
/// Views are plain values: `public_user().map(sign)` or `.extend(other)` build new ones.
#[derive(Clone, Debug)]
pub struct View {
    pub(crate) table: &'static Table,
    pub(crate) hidden: Vec<Column>,
    /// Auth password columns (`AuthUsers.password`), added by `Api::build`: never sent, and
    /// unlike `hidden` not part of the OpenAPI schema's name.
    pub(crate) secrets: Vec<Column>,
    pub(crate) maps: Vec<RecordMap>,
    /// `.document_field(..)`: fields maps add, for the OpenAPI document.
    pub(crate) documented: Vec<DocumentedField>,
}

/// A field a view map adds, as the document shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentedField {
    pub name: &'static str,
    pub ty: ColumnType,
    pub nullable: bool,
}

impl View {
    /// A view of `table` that changes nothing until `hide` or `map` is called.
    pub fn new(table: &'static Table) -> Self {
        Self { table, hidden: Vec::new(), secrets: Vec::new(), maps: Vec::new(), documented: Vec::new() }
    }

    /// The row as stored, said explicitly.
    pub fn raw(table: &'static Table) -> Self {
        Self::new(table)
    }

    /// Removes these columns from the output (appends). Applied after every map.
    pub fn hide(mut self, columns: impl IntoIterator<Item = Column>) -> Self {
        self.hidden.extend(columns);
        self
    }

    /// Adds a map function (appends; they run in order).
    pub fn map<F>(mut self, f: F) -> Self
    where
        F: Fn(Record, &Request) -> Result<Record, Halt> + Send + Sync + 'static,
    {
        self.maps.push(RecordMap::new(f));
        self
    }

    /// Writes a field a map adds into the OpenAPI document (Kervan cannot see inside the map):
    /// `.map(add_display_name).document_field("display_name", ColumnType::Text)`. Appends.
    /// The name may not be a column of the table (`KERVAN-E034`).
    pub fn document_field(mut self, name: &'static str, ty: ColumnType) -> Self {
        self.documented
            .push(DocumentedField { name, ty, nullable: false });
        self
    }

    /// Like `document_field`, for a field that may be `null`.
    pub fn document_nullable_field(mut self, name: &'static str, ty: ColumnType) -> Self {
        self.documented
            .push(DocumentedField { name, ty, nullable: true });
        self
    }

    /// Adds `other`'s hidden columns, maps and documented fields after this view's.
    pub fn extend(mut self, other: View) -> Self {
        self.hidden.extend(other.hidden);
        self.secrets.extend(other.secrets);
        self.maps.extend(other.maps);
        self.documented.extend(other.documented);
        self
    }

    /// `hide: password · map: my_api::views::add_fullname`
    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if !self.hidden.is_empty() {
            parts.push(format!(
                "hide: {}",
                self.hidden
                    .iter()
                    .map(|c| c.name)
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if !self.maps.is_empty() {
            parts.push(format!(
                "map: {}",
                self.maps
                    .iter()
                    .map(RecordMap::name)
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        parts.join(" · ")
    }
}
