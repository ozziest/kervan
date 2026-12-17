//! `components/schemas`: every named shape once, referenced with `$ref`. Names describe the
//! shape (`users.without_email`), so they do not move when routes are added or reordered. Two
//! different shapes with one name get `_2`, `_3`, ...; names your `openapi_base` already uses
//! are never taken.

use serde_json::{Map, Value, json};

#[derive(Default)]
pub(crate) struct Components {
    schemas: Map<String, Value>,
    /// Names from `openapi_base`'s `components.schemas`.
    reserved: Vec<String>,
}

impl Components {
    pub(crate) fn new(reserved: impl IntoIterator<Item = String>) -> Self {
        Self { schemas: Map::new(), reserved: reserved.into_iter().collect() }
    }

    /// Adds `schema` under `name` (or reuses an equal one) and returns its `$ref`.
    pub(crate) fn add(&mut self, name: &str, schema: Value) -> Value {
        self.add_with(name, |_| schema.clone())
    }

    /// Like `add`, for a schema that refers to itself: `build` gets the schema's own `$ref`.
    pub(crate) fn add_with(&mut self, name: &str, build: impl Fn(&Value) -> Value) -> Value {
        let base = sanitize(name);
        let mut n = 1;
        loop {
            let candidate = if n == 1 { base.clone() } else { format!("{base}_{n}") };
            let reference = json!({ "$ref": format!("#/components/schemas/{candidate}") });
            let schema = build(&reference);
            if !self.reserved.contains(&candidate) {
                match self.schemas.get(&candidate) {
                    None => {
                        self.schemas.insert(candidate, schema);
                        return reference;
                    }
                    Some(existing) if *existing == schema => return reference,
                    Some(_) => {}
                }
            }
            n += 1;
        }
    }

    /// The schema behind a `$ref` this registry returned.
    pub(crate) fn get(&self, reference: &Value) -> Option<&Value> {
        let name = reference["$ref"]
            .as_str()?
            .strip_prefix("#/components/schemas/")?;
        self.schemas.get(name)
    }

    pub(crate) fn into_schemas(self) -> Map<String, Value> {
        self.schemas
    }
}

/// Component names may hold letters, digits, `.`, `-` and `_` only.
fn sanitize(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' })
        .collect();
    if clean.is_empty() { "schema".to_string() } else { clean }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reuses_equal_shapes_and_numbers_different_ones() {
        let mut c = Components::new(["Error".to_string()]);
        assert_eq!(c.add("users", json!({ "a": 1 })), json!({ "$ref": "#/components/schemas/users" }));
        assert_eq!(c.add("users", json!({ "a": 1 })), json!({ "$ref": "#/components/schemas/users" }));
        assert_eq!(c.add("users", json!({ "a": 2 })), json!({ "$ref": "#/components/schemas/users_2" }));
        assert_eq!(c.add("Error", json!({})), json!({ "$ref": "#/components/schemas/Error_2" }), "reserved");
        assert_eq!(c.add("a b/c", json!({})), json!({ "$ref": "#/components/schemas/a_b_c" }));
        let tree = c.add_with("tree", |me| json!({ "items": me }));
        assert_eq!(c.into_schemas()["tree"]["items"], tree);
    }
}
