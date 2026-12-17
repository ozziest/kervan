use super::Shape;

/// The documentation of a custom route. Without it the route is listed as
/// `Custom endpoint (<handler>)`.
///
/// ```ignore
/// route::post("/login").handler(login).doc(
///     RouteDocument::new("Log in")
///         .body(Shape::json(json!({ "type": "object", "properties": { "email": { "type": "string" } } })))
///         .response(200, "The user.", Shape::view(views::public_user()))
///         .response(401, "Wrong email or password.", Shape::error()),
/// )
/// ```
#[derive(Clone, Debug)]
pub struct RouteDocument {
    pub(crate) summary: String,
    pub(crate) description: Option<String>,
    pub(crate) body: Option<Shape>,
    pub(crate) query: Vec<(&'static str, String, Shape)>,
    pub(crate) path: Vec<(&'static str, Shape)>,
    pub(crate) responses: Vec<(u16, String, Shape)>,
}

impl RouteDocument {
    /// One line: what the route does.
    pub fn new(summary: impl Into<String>) -> Self {
        Self {
            summary: summary.into(),
            description: None,
            body: None,
            query: Vec::new(),
            path: Vec::new(),
            responses: Vec::new(),
        }
    }

    /// More text (Markdown).
    pub fn description(mut self, text: impl Into<String>) -> Self {
        self.description = Some(text.into());
        self
    }

    /// The JSON request body (required).
    pub fn body(mut self, shape: Shape) -> Self {
        self.body = Some(shape);
        self
    }

    /// An optional query parameter (appends).
    pub fn query(mut self, name: &'static str, description: impl Into<String>, shape: Shape) -> Self {
        self.query.push((name, description.into(), shape));
        self
    }

    /// The type of a `{name}` path parameter (strings otherwise). The name must be in the path
    /// (`KERVAN-E033`).
    pub fn path_param(mut self, name: &'static str, shape: Shape) -> Self {
        self.path.push((name, shape));
        self
    }

    /// A response the handler sends (appends). Each status once (`KERVAN-E033`).
    pub fn response(mut self, status: u16, description: impl Into<String>, shape: Shape) -> Self {
        self.responses.push((status, description.into(), shape));
        self
    }
}
