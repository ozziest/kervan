use serde_json::{Map, Value};

use super::Form;
use crate::error::{ApiError, Halt};
use crate::http::{BodyKind, Request};
use crate::i18n::Message;
use crate::record::Record;
use crate::schema::{Column, ColumnType};

/// Builds the form from the request body: only `fillable` keys. Other keys are dropped, or with
/// `Form::reject_unknown()` they are a 400. A body that is not an object is a 400.
///
/// A form body (`application/x-www-form-urlencoded`) only has strings, so each value is first
/// converted to its column type (`"36"` → `36`, `"true"` → `true`). A string that does not fit
/// stays a string and the type check of `form.validate` reports it.
pub fn pick(req: &Request, form: &Form) -> Result<Record, Halt> {
    pick_with(req, form, &[])
}

/// `pick`, with body keys that are not columns but are read elsewhere (`insert().nested(..)`
/// relation names): they are not refused by `reject_unknown`.
pub(crate) fn pick_with(req: &Request, form: &Form, other_keys: &[&str]) -> Result<Record, Halt> {
    let object = match req.body() {
        Value::Null => return Ok(Record::new()),
        Value::Object(map) => map,
        _ => return Err(ApiError::bad_request("body.not_object", "The request body must be a JSON object.").into()),
    };
    let fillable = form.fillable_columns();
    if form.rejects_unknown() {
        let mut allowed: Vec<String> = confirmation_keys(form);
        allowed.extend(other_keys.iter().map(|k| k.to_string()));
        reject_unknown(object, fillable, &allowed)?;
    }
    let mut picked = Record::new();
    for column in fillable {
        if let Some(value) = object.get(column.name) {
            let value = match (req.body_kind(), value) {
                (BodyKind::Form | BodyKind::Multipart, Value::String(text)) => from_form_text(*column, text),
                _ => value.clone(),
            };
            picked.set(*column, value);
        }
    }
    Ok(picked)
}

/// `<column>_confirmation` for each column with a `confirmed()` rule.
pub(crate) fn confirmation_keys(form: &Form) -> Vec<String> {
    form.rules()
        .map(|rules| {
            rules
                .confirmed_columns()
                .iter()
                .map(|c| format!("{}_confirmation", c.name))
                .collect()
        })
        .unwrap_or_default()
}

fn reject_unknown(object: &Map<String, Value>, fillable: &[Column], confirmations: &[String]) -> Result<(), Halt> {
    let mut errors = Vec::new();
    for key in object.keys() {
        if !fillable.iter().any(|c| c.name == key) && !confirmations.contains(key) {
            // The key is the client's; the message does not repeat it.
            errors.push((key.clone(), vec![Message::new("not_allowed")]));
        }
    }
    if errors.is_empty() { Ok(()) } else { Err(ApiError::validation(errors).into()) }
}

/// The JSON value a form string stands for, by column type.
fn from_form_text(column: Column, text: &str) -> Value {
    let parsed = match column.ty {
        ColumnType::Integer | ColumnType::BigInt => text.parse::<i64>().ok().map(Value::from),
        ColumnType::Real => text
            .parse::<f64>()
            .ok()
            .filter(|f| f.is_finite())
            .map(Value::from),
        ColumnType::Boolean => match text {
            "true" | "1" | "on" => Some(Value::Bool(true)),
            "false" | "0" | "off" => Some(Value::Bool(false)),
            _ => None,
        },
        _ => None,
    };
    parsed.unwrap_or_else(|| Value::from(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NAME: Column = Column::new("users", "name", ColumnType::Text);
    const AGE: Column = Column::new("users", "age", ColumnType::Integer);
    const ACTIVE: Column = Column::new("users", "active", ColumnType::Boolean);

    fn json_req(body: Value) -> Request {
        Request::test().with_body(body)
    }

    #[test]
    fn drops_unknown_keys() {
        let form = Form::new().fillable([NAME]);
        let picked = pick(&json_req(json!({ "name": "Ada", "is_admin": true })), &form)
            .ok()
            .unwrap_or_default();
        assert_eq!(picked.into_json(), json!({ "name": "Ada" }));
        assert!(pick(&json_req(json!([1])), &form).is_err());
        assert!(pick(&json_req(Value::Null), &form).is_ok_and(|f| f.is_empty()));
    }

    #[test]
    fn rejects_unknown_keys_when_asked() {
        let form = Form::new().fillable([NAME]).reject_unknown();
        assert!(pick(&json_req(json!({ "name": "Ada" })), &form).is_ok());
        assert!(pick(&json_req(json!({ "name": "Ada", "is_admin": true })), &form).is_err());
    }

    #[test]
    fn converts_form_text_by_column_type() {
        let mut body = Map::new();
        for (k, v) in [("name", "36"), ("age", "36"), ("active", "on")] {
            body.insert(k.to_string(), Value::from(v));
        }
        let req = Request::test().with_form_body(body);
        let picked = pick(&req, &Form::new().fillable([NAME, AGE, ACTIVE]))
            .ok()
            .unwrap_or_default();
        assert_eq!(picked.into_json(), json!({ "name": "36", "age": 36, "active": true }));

        assert_eq!(from_form_text(AGE, "x"), json!("x"), "left for the type check");
        assert_eq!(from_form_text(ACTIVE, "yes"), json!("yes"));
    }
}
