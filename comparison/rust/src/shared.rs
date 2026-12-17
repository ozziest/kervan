//! What several tables use: the page size rules and the public view of a user.

use serde_json::{Value, json};

use crate::kit::query::PerPage;
use crate::kit::validation::Form;
use crate::kit::views::View;

/// 10 per page by default; a client may ask for 1 to 100.
pub const PAGINATE_DEFAULTS: PerPage = PerPage { default: 10, min: 1, max: 100 };

/// What anyone may see of a user: no email, and a display name.
pub const PUBLIC_USER: View = View { hide: &["email"], map: Some(add_display_name) };

/// `"Ada (36)"`, or just `"Ada"` without an age.
fn add_display_name(mut row: Form) -> Form {
    let name = row["name"].as_str().unwrap_or_default().to_string();
    let display = match row["age"].as_i64() {
        Some(age) => format!("{name} ({age})"),
        None => name,
    };
    row.insert("display_name".into(), Value::from(display));
    row
}

pub fn public_user_fields() -> Value {
    json!({ "display_name": { "type": "string" } })
}
