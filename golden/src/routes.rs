//! Custom routes that belong to no table.
//!
//! `GET /api/health`: a custom route. The handler is plain code behind Kervan's wrapper (middlewares,
//! panic catching); nothing of a built-in endpoint runs unless it is called here.

use kervan::prelude::*;

use crate::app::{Api, RequestCtx};
use crate::middlewares;
use crate::schema::users;

// docs:start health
/// The route and its documentation (Kervan cannot see what a handler sends).
pub fn health(api: &mut Api) {
    api.route(route::get("/health")).handler(check).doc(
        RouteDocument::new("Health check")
            .description("Answers when the server and its database work.")
            .response(
                200,
                "Up.",
                Shape::json(json!({
                    "type": "object",
                    "properties": { "status": { "const": "ok" } },
                    "required": ["status"],
                })),
            ),
    );
}

/// `200 {"status":"ok"}` when the database answers.
pub async fn check(ctx: RequestCtx) -> Result<Response, Halt> {
    ctx.db.count(&SelectQuery::new(&users::TABLE)).await?;
    Ok(Response::ok(json!({ "status": "ok" })))
}
// docs:end health

// docs:start upload
/// `POST /api/uploads` (admin, multipart): stores one image from the `file` field and answers
/// `201 {"file": "<name>"}`. Serve the folder with your web server or a CDN, not through the API.
pub fn upload(api: &mut Api) {
    api.route(route::post("/uploads"))
        .middleware(middlewares::admin())
        .handler(store_image)
        .doc(
            RouteDocument::new("Upload an image")
                .description("multipart/form-data with a PNG, JPEG or WebP image in the `file` field.")
                .response(
                    201,
                    "Stored.",
                    Shape::json(json!({
                        "type": "object",
                        "properties": { "file": { "type": "string" } },
                        "required": ["file"],
                    })),
                )
                .response(400, "No `file` field, or it is not an image.", Shape::error()),
        );
}

/// The image type, by the file's first bytes. The client's file name and content type are not
/// trusted: anyone can send `photo.png` that is not a PNG.
fn image_extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("jpg")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP".as_slice()) {
        Some("webp") // RIFF alone is also WAV and AVI
    } else {
        None
    }
}

pub async fn store_image(ctx: RequestCtx) -> Result<Response, Halt> {
    let Some(file) = ctx.req.file("file") else {
        return Err(ApiError::bad_request("upload.missing", "Send the image in the `file` field").into());
    };
    let Some(extension) = image_extension(&file.bytes) else {
        return Err(ApiError::bad_request("upload.not_an_image", "Only PNG, JPEG and WebP images are accepted").into());
    };
    // A name we make, never the client's: no `../`, no overwriting another file.
    let name = format!("{}.{extension}", uuid::Uuid::new_v4().simple());
    tokio::fs::create_dir_all(&ctx.state.upload_dir)
        .await
        .map_err(|e| Halt::internal(e.to_string()))?;
    tokio::fs::write(ctx.state.upload_dir.join(&name), &file.bytes)
        .await
        .map_err(|e| Halt::internal(e.to_string()))?;
    Ok(Response::created(json!({ "file": name })))
}
// docs:end upload
