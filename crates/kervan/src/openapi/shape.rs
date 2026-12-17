//! `documentation::Shape` → JSON Schema, reusing the shapes Kervan generates.

use serde_json::{Value, json};

use super::registry::Components;
use super::responses::Errors;
use super::row::{self, RowShape};
use super::schema;
use crate::documentation::{Shape, ShapeKind};

/// The schema, or `None` for `Shape::empty()` (no body).
pub(crate) fn schema(components: &mut Components, errors: &Errors, shape: &Shape) -> Option<Value> {
    Some(match &shape.0 {
        ShapeKind::Json(value) => value.clone(),
        ShapeKind::View(view) => row::row(components, &RowShape::view(view)),
        ShapeKind::List(item) => json!({ "type": "array", "items": self::schema(components, errors, item)? }),
        ShapeKind::Page(item) => {
            let item = self::schema(components, errors, item)?;
            let pagination = components.add("Pagination", schema::pagination(true));
            json!({
                "type": "object",
                "properties": { "data": { "type": "array", "items": item }, "pagination": pagination },
                "required": ["data", "pagination"],
            })
        }
        ShapeKind::Error => errors.error_ref(),
        ShapeKind::ValidationErrors => errors.validation_ref(),
        ShapeKind::Empty => return None,
    })
}
