use super::Rule;
use crate::i18n::Message;
use crate::i18n::Messages;
use crate::record::Record;
use crate::schema::Column;

/// Rules per column. `.field(..)` on a column that already has rules appends to them, so sets
/// can be extended: `user_update().field(EMAIL, [email()])`.
#[derive(Clone, Debug, Default)]
pub struct Rules {
    fields: Vec<(Column, Vec<Rule>)>,
    /// `.message(column, rule key, ..)` overrides.
    messages: Vec<(Column, &'static str, Messages)>,
}

impl Rules {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn field(mut self, column: Column, rules: impl IntoIterator<Item = Rule>) -> Self {
        let rules: Vec<Rule> = rules.into_iter().collect();
        match self.fields.iter_mut().find(|(c, _)| *c == column) {
            Some((_, existing)) => existing.extend(rules),
            None => self.fields.push((column, rules)),
        }
        self
    }

    /// Your own wording for one rule of one field, per language. `rule` is the rule's key:
    /// `required`, `email`, `min`, `max`, `between`, `in_list`, ... or a custom rule's name.
    /// `{field}`, `{n}`, `{low}`, `{high}` work as in the catalog.
    ///
    /// ```ignore
    /// Rules::new()
    ///     .field(EMAIL, [required(), email()])
    ///     .message(EMAIL, "email", Messages::new().en("Use a real address.").tr("Gerçek bir adres girin."))
    /// ```
    pub fn message(mut self, column: Column, rule: &'static str, messages: Messages) -> Self {
        self.messages
            .retain(|(c, r, _)| !(*c == column && *r == rule));
        self.messages.push((column, rule, messages));
        self
    }

    /// `(column, rule name, problem)` of rules that cannot work, and columns rules read.
    pub(crate) fn problems(&self) -> Vec<(Column, String, String)> {
        let mut out = Vec::new();
        for (column, rules) in &self.fields {
            for rule in rules {
                if let Some(problem) = rule.problem() {
                    out.push((*column, rule.name().to_string(), problem.to_string()));
                }
            }
        }
        out
    }

    /// Columns with a `required()` rule (for OpenAPI).
    pub(crate) fn required_columns(&self) -> Vec<Column> {
        self.fields
            .iter()
            .filter(|(_, rules)| rules.iter().any(|r| r.key() == "required"))
            .map(|(c, _)| *c)
            .collect()
    }

    /// The rules of one column, in order (for OpenAPI).
    pub(crate) fn of(&self, column: Column) -> &[Rule] {
        self.fields
            .iter()
            .find(|(c, _)| *c == column)
            .map(|(_, rules)| rules.as_slice())
            .unwrap_or(&[])
    }

    /// Other columns that rules read (`same(..)`, `different(..)`).
    pub(crate) fn read_columns(&self) -> Vec<Column> {
        self.fields
            .iter()
            .flat_map(|(_, rules)| rules.iter().flat_map(|r| r.columns().to_vec()))
            .collect()
    }

    /// Columns with a `confirmed()` rule: their `<column>_confirmation` key may be sent.
    pub(crate) fn confirmed_columns(&self) -> Vec<Column> {
        self.fields
            .iter()
            .filter(|(_, rules)| rules.iter().any(Rule::needs_confirmation))
            .map(|(c, _)| *c)
            .collect()
    }

    /// The columns that have rules, for build-time checks.
    pub fn columns(&self) -> impl Iterator<Item = Column> + '_ {
        self.fields.iter().map(|(c, _)| *c)
    }

    /// `email: required, email, max(255)` lines, for `--explain`.
    pub fn describe(&self) -> Vec<String> {
        self.fields
            .iter()
            .map(|(c, rules)| format!("{}: {}", c.name, rules.iter().map(Rule::name).collect::<Vec<_>>().join(", ")))
            .collect()
    }

    /// Runs every rule of every field. Returns each failing field with its messages, in rule
    /// order. A `Rules::message(..)` wording rides along and is used when the response is written.
    pub fn check(&self, record: &Record) -> Vec<(String, Vec<Message>)> {
        let mut errors = Vec::new();
        for (column, rules) in &self.fields {
            let messages: Vec<Message> = rules
                .iter()
                .filter_map(|rule| {
                    let failure = rule.run(column.name, record.get(*column), record).err()?;
                    let wording = self
                        .messages
                        .iter()
                        .find(|(c, key, _)| c == column && *key == rule.key())
                        .map(|(_, _, m)| m.clone());
                    Some(match wording {
                        Some(wording) => failure.worded(wording),
                        None => failure,
                    })
                })
                .collect();
            if !messages.is_empty() {
                errors.push((column.name.to_string(), messages));
            }
        }
        errors
    }
}
