use std::sync::Arc;

use serde_json::Value;

use super::doc::RuleDoc;
use crate::i18n::Message;
use crate::record::Record;
use crate::schema::Column;

type Check = dyn Fn(&str, &Value, &Record) -> Result<(), Message> + Send + Sync;

/// One validation rule. Build it with the functions in `kervan::rules` (`required()`, `min(3)`...).
#[derive(Clone)]
pub struct Rule {
    name: String,
    /// The name `Rules::message(column, key, ..)` refers to: `min` for `min(3)`.
    key: &'static str,
    runs_on_missing: bool,
    /// `confirmed()`: reads `<field>_confirmation` from the body.
    confirms: bool,
    check: Arc<Check>,
    /// Why the rule cannot work (e.g. a regex that does not compile): `KERVAN-E004` at build.
    problem: Option<String>,
    /// Other columns the rule reads (`same(PASSWORD)`): they must belong to the table.
    columns: Vec<Column>,
    /// What the rule means in the OpenAPI document; empty for rules it cannot express.
    docs: Vec<RuleDoc>,
}

impl Rule {
    /// `check(field, value, whole_record)` returns the English message on failure. The response
    /// carries `key` as the message's `code`; translate it with `Api::translate` or
    /// `Rules::message`. Never put the client's value in the message.
    pub fn new(
        key: &'static str,
        check: impl Fn(&str, &Value, &Record) -> Result<(), String> + Send + Sync + 'static,
    ) -> Self {
        Self::with_message(key.to_string(), key, move |field, value, record| {
            check(field, value, record).map_err(|text| Message::custom(key, text))
        })
    }

    /// A rule whose failure is a catalog message (translated).
    pub(crate) fn with_message(
        name: String,
        key: &'static str,
        check: impl Fn(&str, &Value, &Record) -> Result<(), Message> + Send + Sync + 'static,
    ) -> Self {
        Self {
            name,
            key,
            runs_on_missing: false,
            confirms: false,
            check: Arc::new(check),
            problem: None,
            columns: Vec::new(),
            docs: Vec::new(),
        }
    }

    pub(crate) fn with_problem(mut self, problem: String) -> Self {
        self.problem = Some(problem);
        self
    }

    pub(crate) fn reads(mut self, column: Column) -> Self {
        self.columns.push(column);
        self
    }

    /// Adds what the rule means in the OpenAPI document (appends).
    pub(crate) fn documented(mut self, docs: impl IntoIterator<Item = RuleDoc>) -> Self {
        self.docs.extend(docs);
        self
    }

    pub(crate) fn docs(&self) -> &[RuleDoc] {
        &self.docs
    }

    pub(crate) fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    pub(crate) fn columns(&self) -> &[Column] {
        &self.columns
    }

    pub fn key(&self) -> &'static str {
        self.key
    }

    /// Like `new`, but also runs when the value is missing or `null` (only `required` needs it).
    pub(crate) fn on_missing(mut self) -> Self {
        self.runs_on_missing = true;
        self
    }

    pub(crate) fn confirms(mut self) -> Self {
        self.confirms = true;
        self
    }

    pub(crate) fn needs_confirmation(&self) -> bool {
        self.confirms
    }

    /// Rule name with arguments, e.g. `max(50)`, for `--explain`.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn run(&self, field: &str, value: Option<&Value>, record: &Record) -> Result<(), Message> {
        match value {
            None | Some(Value::Null) if !self.runs_on_missing => Ok(()),
            None => (self.check)(field, &Value::Null, record),
            Some(v) => (self.check)(field, v, record),
        }
    }
}

impl std::fmt::Debug for Rule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.name)
    }
}
