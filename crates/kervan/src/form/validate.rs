use crate::error::{ApiError, Halt};
use crate::http::Request;
use crate::i18n::Message;
use crate::record::Record;
use crate::rules::Rules;
use crate::schema::Table;
use crate::value::to_typed;

/// Runs the rules (if any) and the column type checks, and returns all problems at once as
/// `400`, code `validation`, with each field's messages.
///
/// Type checks always run, even without rules: they protect data integrity (`The age must be an
/// integer.`, `The name must be at most 50 characters.`), while rules are business rules.
pub fn validate(table: &Table, rules: Option<&Rules>, form: &Record, req: &Request) -> Result<(), Halt> {
    validate_on(table, rules, form, form, req)
}

/// Like `validate`, but the rules see `subject` (for `patch`: the current row merged with the
/// form), while the type checks still run on the sent `form` only.
pub fn validate_on(
    table: &Table,
    rules: Option<&Rules>,
    subject: &Record,
    form: &Record,
    req: &Request,
) -> Result<(), Halt> {
    let errors = field_errors(table, rules, subject, form, req);
    if errors.is_empty() { Ok(()) } else { Err(ApiError::validation(errors).into()) }
}

/// The problems `validate_on` reports, as a list (empty when the form is valid), so a caller can
/// report them together with others (nested writes).
pub(crate) fn field_errors(
    table: &Table,
    rules: Option<&Rules>,
    subject: &Record,
    form: &Record,
    req: &Request,
) -> Vec<(String, Vec<Message>)> {
    let mut errors: Vec<(String, Vec<Message>)> = rules
        .map(|r| r.check(&with_confirmations(r, subject, req)))
        .unwrap_or_default();
    for (key, value) in form.as_map() {
        let Some(column) = table.find(key) else { continue };
        if let Err(type_error) = to_typed(column, value) {
            let at = match errors.iter().position(|(f, _)| f == key) {
                Some(at) => at,
                None => {
                    errors.push((key.clone(), Vec::new()));
                    errors.len() - 1
                }
            };
            let messages = &mut errors[at].1;
            if !messages.iter().any(|m| m.code() == type_error.msg.code()) {
                messages.push(*type_error.msg);
            }
        }
    }
    errors
}

/// `subject` plus the `<column>_confirmation` keys `confirmed()` rules compare with. They come
/// straight from the body and live only here: the form that is written never has them.
fn with_confirmations(rules: &Rules, subject: &Record, req: &Request) -> Record {
    let columns = rules.confirmed_columns();
    if columns.is_empty() {
        return subject.clone();
    }
    let mut out = subject.clone();
    for column in columns {
        let key = format!("{}_confirmation", column.name);
        if let Some(value) = req.body().get(&key) {
            out.set_extra(key, value.clone());
        }
    }
    out
}
