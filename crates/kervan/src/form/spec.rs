use crate::rules::Rules;
use crate::schema::Column;

/// `fillable` + `validation` as one value, for presets that take the whole write shape as an
/// argument (the usual way is `.fillable(..)` and `.validation(..)` on the endpoint):
///
/// ```ignore
/// pub fn crud(api: &mut Api, path: &'static str, table: &'static Table, form: Form) {
///     let resource = api.resource(path, table);
///     resource.insert().form(form.clone());
///     resource.update().form(form);
/// }
/// ```
#[derive(Clone, Debug, Default)]
pub struct Form {
    pub(crate) fillable: Vec<Column>,
    pub(crate) rules: Option<Rules>,
    pub(crate) reject_unknown: bool,
}

impl Form {
    pub fn new() -> Self {
        Self::default()
    }

    /// The body keys the client may set. Other keys are dropped. Calls append.
    pub fn fillable(mut self, columns: impl IntoIterator<Item = Column>) -> Self {
        for column in columns {
            if !self.fillable.contains(&column) {
                self.fillable.push(column);
            }
        }
        self
    }

    /// Validation rules (replaces earlier rules). Every rule column must be fillable
    /// (`KERVAN-E011` otherwise).
    pub fn validation(mut self, rules: Rules) -> Self {
        self.rules = Some(rules);
        self
    }

    /// A body key that is not fillable becomes a 400 (`The is_admin field is not allowed.`)
    /// instead of being dropped silently.
    pub fn reject_unknown(mut self) -> Self {
        self.reject_unknown = true;
        self
    }

    pub fn rejects_unknown(&self) -> bool {
        self.reject_unknown
    }

    pub fn fillable_columns(&self) -> &[Column] {
        &self.fillable
    }

    pub fn rules(&self) -> Option<&Rules> {
        self.rules.as_ref()
    }
}
