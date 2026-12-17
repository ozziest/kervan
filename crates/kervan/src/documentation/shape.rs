use serde_json::Value;

use crate::schema::Table;
use crate::view::View;

/// A JSON shape in a `RouteDocument`: written by hand, or one Kervan already generates.
///
/// ```ignore
/// Shape::json(json!({ "type": "object", "properties": { "token": { "type": "string" } } }))
/// Shape::view(views::public_user())          // a row, as the view shows it
/// Shape::list(Shape::table(&tags::TABLE))    // an array of raw rows
/// Shape::error()                             // { "code", "message", "params" }
/// ```
#[derive(Clone, Debug)]
pub struct Shape(pub(crate) ShapeKind);

#[derive(Clone, Debug)]
pub(crate) enum ShapeKind {
    Json(Value),
    View(View),
    List(Box<Shape>),
    Page(Box<Shape>),
    Error,
    ValidationErrors,
    Empty,
}

impl Shape {
    /// A JSON Schema written by hand (OpenAPI 3.1: JSON Schema 2020-12).
    pub fn json(schema: Value) -> Self {
        Shape(ShapeKind::Json(schema))
    }

    /// A row of the view's table as the view shows it (hidden columns left out, documented
    /// fields added).
    pub fn view(view: View) -> Self {
        Shape(ShapeKind::View(view))
    }

    /// A row as stored: `Shape::view(View::raw(table))`.
    pub fn table(table: &'static Table) -> Self {
        Shape::view(View::raw(table))
    }

    /// An array of `item`.
    pub fn list(item: Shape) -> Self {
        Shape(ShapeKind::List(Box::new(item)))
    }

    /// `{ data: [item], pagination: {..} }`, like a paginate endpoint.
    pub fn page(item: Shape) -> Self {
        Shape(ShapeKind::Page(Box::new(item)))
    }

    /// `{ "code": "..", "message": "..", "params": {..} }`.
    pub fn error() -> Self {
        Shape(ShapeKind::Error)
    }

    /// The error body plus `"errors": { "field": [{ "code", "params", "message" }] }`.
    pub fn validation_errors() -> Self {
        Shape(ShapeKind::ValidationErrors)
    }

    /// No body (204, or a response without content).
    pub fn empty() -> Self {
        Shape(ShapeKind::Empty)
    }
}
