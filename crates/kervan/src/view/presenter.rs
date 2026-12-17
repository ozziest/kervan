use super::{RecordMap, View};
use crate::error::Halt;
use crate::http::Request;
use crate::record::Record;
use crate::schema::{Column, Table};

/// The resolved output step of one route: the endpoint's view (or the resource's) plus the
/// app's maps for this endpoint kind. Built by `Api::build()`.
#[derive(Clone, Debug, Default)]
pub(crate) struct Presenter {
    pub view: Option<View>,
    pub app_maps: Vec<RecordMap>,
    /// Set when the endpoint opened `?fields=`: the response keeps only the picked columns.
    pub fields_of: Option<&'static Table>,
}

impl Presenter {
    pub fn is_empty(&self) -> bool {
        self.view
            .as_ref()
            .is_none_or(|v| v.hidden.is_empty() && v.secrets.is_empty() && v.maps.is_empty())
            && self.app_maps.is_empty()
            && self.fields_of.is_none()
    }

    /// view maps → app maps → hide → picked fields.
    pub fn apply(&self, mut record: Record, req: &Request, fields: Option<&[Column]>) -> Result<Record, Halt> {
        if let Some(view) = &self.view {
            for map in &view.maps {
                record = map.apply(record, req)?;
            }
        }
        for map in &self.app_maps {
            record = map.apply(record, req)?;
        }
        if let Some(view) = &self.view {
            for column in view.hidden.iter().chain(&view.secrets) {
                record.remove(*column);
            }
        }
        // Columns the client did not pick go; values that are not columns (map extras) stay.
        if let (Some(table), Some(fields)) = (self.fields_of, fields) {
            for column in table.columns {
                if !fields.contains(column) {
                    record.remove(*column);
                }
            }
        }
        Ok(record)
    }

    pub fn apply_all(&self, records: &[Record], req: &Request, fields: Option<&[Column]>) -> Result<Vec<Record>, Halt> {
        records
            .iter()
            .map(|r| self.apply(r.clone(), req, fields))
            .collect()
    }

    /// `--explain` detail.
    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        if let Some(view) = &self.view {
            let detail = view.describe();
            if !detail.is_empty() {
                parts.push(detail);
            }
        }
        if !self.app_maps.is_empty() {
            let names = self
                .app_maps
                .iter()
                .map(RecordMap::name)
                .collect::<Vec<_>>()
                .join(", ");
            parts.push(format!("app map: {names}"));
        }
        if self.fields_of.is_some() {
            parts.push("picked fields".to_string());
        }
        parts.join(" · ")
    }
}
