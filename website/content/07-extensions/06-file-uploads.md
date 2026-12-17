+++
title = "File uploads"
description = "multipart/form-data is built in: read the file, check its bytes, store it under your own name."
+++

You need no extra crate for uploads. Kervan reads `multipart/form-data` itself: text parts
become the body (fillable, conversion and validation apply as for JSON), and file parts are
available as `ctx.req.file("name")` and `ctx.req.files()`.

```rust
pub struct UploadedFile {
    pub field: String,                // the form field: "avatar"
    pub file_name: Option<String>,    // from the client
    pub content_type: Option<String>, // from the client
    pub bytes: Bytes,
}
```

## A route that stores an image

```rust golden=src/routes.rs#upload
```

```sh
curl -H "Authorization: Bearer $ADMIN_TOKEN" -F file=@photo.png http://localhost:3000/api/uploads
# 201 {"file":"6f1c...e2.png"}
```

Three rules this route follows:

- **Check the bytes, not the name.** `file_name` and `content_type` are whatever the client
  wrote. A file called `photo.png` can be anything.
- **Make your own file name.** A client's name can be `../../etc/passwd` or the name of another
  user's file. A UUID is neither.
- **Serve files from somewhere else.** Let nginx, a CDN or object storage (S3 and similar) hand
  out the stored files. Then a file that slipped through is not served by the API's origin.

## A file with a record

To save a file together with a row, read it in a `before_insert` or `before_update` hook, store
it, and put its name in a column:

```rust
pub async fn store_avatar(mut ctx: BeforeInsert) -> HookResult<BeforeInsert> {
    if let Some(file) = ctx.req.file("avatar") {
        let name = save_image(&ctx.state.upload_dir, file).await?;
        ctx.form.set(users::AVATAR, name);
    }
    Ok(ctx)
}
```

## Limits

Set in `AppConfig`:

| Field | Default | Over the limit |
|---|---|---|
| `upload_max_files` | 10 | `400 multipart.too_many_files` |
| `upload_max_file_size` | 10 MiB a part | `413 multipart.part_too_large` |
| `request_body_limit` | 2 MiB for the whole body | `413 body.too_large` |

The whole body is capped by `request_body_limit`, so raise it for large files:

```rust
let config = AppConfig { request_body_limit: 20 * 1024 * 1024, upload_max_file_size: 20 * 1024 * 1024, ..AppConfig::default() };
```

Files are held in memory while the request runs. For very large files (videos, backups), let
clients upload straight to object storage with a pre-signed URL, and send the API only the
resulting key.
