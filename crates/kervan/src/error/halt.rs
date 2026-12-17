use super::ApiError;
use crate::http::Response;
use crate::i18n::Render;

/// Why a handler, hook or middleware stopped. Returned with `?` or `Err(..)`.
///
/// | Variant | Response | Transaction |
/// |---|---|---|
/// | `Api` | the error's status and body | rollback |
/// | `Respond` | the given response | commit if status < 400, else rollback |
/// | `Internal` | `500 { "code": "internal", .. }`, detail is logged | rollback |
#[derive(Debug)]
pub enum Halt {
    /// Boxed: an `ApiError` is large and a `Halt` travels through every `Result`.
    Api(Box<ApiError>),
    Respond(Response),
    Internal(String),
}

/// What a hook returns: the (possibly changed) context, or why the request stops.
pub type HookResult<C> = Result<C, Halt>;

/// What an event returns. Errors are logged; they never change the response.
pub type TaskResult = Result<(), Halt>;

impl Halt {
    /// Stop the handler and send `response` as is.
    pub fn respond(response: Response) -> Self {
        Halt::Respond(response)
    }

    /// A programmer or infrastructure error. The client sees a generic 500.
    pub fn internal(message: impl Into<String>) -> Self {
        Halt::Internal(message.into())
    }

    /// The response, with messages rendered for `render` (language and translation hook).
    pub fn into_response(self, render: Render<'_>) -> Response {
        let error = match self {
            Halt::Api(error) => *error,
            Halt::Respond(response) => return response,
            Halt::Internal(detail) => ApiError::internal(detail),
        };
        if let Some(detail) = &error.detail {
            tracing::error!(target: "kervan", %detail, "internal error");
            crate::inspector::note_detail(detail);
        }
        let mut response = Response::json(error.status, error.to_json(render));
        for (name, value) in error.headers {
            response = response.header(name, value);
        }
        response
    }
}

impl From<ApiError> for Halt {
    fn from(error: ApiError) -> Self {
        Halt::Api(Box::new(error))
    }
}

impl From<sqlx::Error> for Halt {
    fn from(error: sqlx::Error) -> Self {
        Halt::Internal(format!("database error: {error}"))
    }
}

impl std::fmt::Display for Halt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Halt::Api(e) => write!(f, "{e}"),
            Halt::Respond(r) => write!(f, "respond {}", r.status),
            Halt::Internal(detail) => write!(f, "internal error: {detail}"),
        }
    }
}

impl std::error::Error for Halt {}
