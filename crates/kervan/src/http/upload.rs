//! `multipart/form-data` bodies: text parts become the body object (like a form body), file
//! parts become `UploadedFile`s (`ctx.req.file("avatar")`).

use axum::body::Bytes;
use axum::http::StatusCode;
use serde_json::{Map, Value};

use crate::error::{ApiError, Halt};

/// One uploaded file. `file_name` and `content_type` are what the client said: never use the
/// name as a path, and check the content yourself when it matters.
#[derive(Debug, Clone)]
pub struct UploadedFile {
    /// The form field name (`avatar`).
    pub field: String,
    pub file_name: Option<String>,
    pub content_type: Option<String>,
    pub bytes: Bytes,
}

pub(crate) struct Limits {
    pub max_files: usize,
    pub max_file_size: usize,
}

/// Parses a buffered multipart body. Errors: malformed → 400, a text field twice → 400, too
/// many files → 400, a file over the limit → 413.
pub(crate) async fn parse(
    body: Bytes,
    content_type: &str,
    limits: &Limits,
) -> Result<(Map<String, Value>, Vec<UploadedFile>), Halt> {
    let malformed = || ApiError::bad_request("multipart.invalid", "The request body is not valid multipart/form-data.");
    let boundary = multer::parse_boundary(content_type).map_err(|_| malformed())?;
    let stream = futures::stream::once(async move { Ok::<Bytes, std::convert::Infallible>(body) });
    let constraints = multer::Constraints::new()
        .size_limit(multer::SizeLimit::new().per_field(u64::try_from(limits.max_file_size).unwrap_or(u64::MAX)));
    let mut multipart = multer::Multipart::with_constraints(stream, boundary, constraints);
    let mut fields = Map::new();
    let mut files = Vec::new();
    loop {
        let field = match multipart.next_field().await {
            Ok(Some(field)) => field,
            Ok(None) => break,
            Err(multer::Error::FieldSizeExceeded { .. }) => return Err(too_large(limits.max_file_size).into()),
            Err(_) => return Err(malformed().into()),
        };
        let name = field.name().map(str::to_string).ok_or_else(malformed)?;
        let file_name = field.file_name().map(str::to_string);
        let content_type = field.content_type().map(|m| m.to_string());
        let bytes = match field.bytes().await {
            Ok(bytes) => bytes,
            Err(multer::Error::FieldSizeExceeded { .. }) => return Err(too_large(limits.max_file_size).into()),
            Err(_) => return Err(malformed().into()),
        };
        if file_name.is_some() {
            if files.len() >= limits.max_files {
                return Err(ApiError::bad_request(
                    "multipart.too_many_files",
                    format!("Too many files (more than {}).", limits.max_files),
                )
                .param("max", limits.max_files)
                .into());
            }
            files.push(UploadedFile { field: name, file_name, content_type, bytes });
        } else {
            let text = String::from_utf8(bytes.to_vec())
                .map_err(|_| ApiError::bad_request("body.not_utf8", "The request body is not valid UTF-8."))?;
            if fields.contains_key(&name) {
                return Err(ApiError::bad_request("body.duplicate_field", "A field is sent more than once.").into());
            }
            fields.insert(name, Value::String(text));
        }
    }
    Ok((fields, files))
}

fn too_large(max_bytes: usize) -> ApiError {
    ApiError::new(
        StatusCode::PAYLOAD_TOO_LARGE,
        "multipart.part_too_large",
        format!("A part is larger than {max_bytes} bytes."),
    )
    .param("max_bytes", max_bytes)
}
