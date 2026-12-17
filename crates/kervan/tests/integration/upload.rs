//! `multipart/form-data`: text parts go through fillable/validation, files reach hooks. On both
//! backends.

use crate::common::schema::{ddl, users};
use crate::common::{TestDb, each_backend};
use kervan::BeforeInsert;
use kervan::http::Method;
use kervan::prelude::*;
use kervan::testing::TestClient;

async fn name_from_avatar(mut ctx: BeforeInsert<()>) -> HookResult<BeforeInsert<()>> {
    let file = ctx
        .req
        .file("avatar")
        .ok_or_else(|| ApiError::bad_request("avatar.required", "The avatar is required."))?;
    let name = format!("{} ({} bytes)", file.file_name.clone().unwrap_or_default(), file.bytes.len());
    ctx.form.set(users::NAME, name);
    Ok(ctx)
}

fn app(t: &TestDb) -> TestClient {
    let config = AppConfig { upload_max_files: 2, upload_max_file_size: 16, ..AppConfig::default() };
    {
        let mut api = Api::new(config, t.db.clone(), ());
        api.prefix("/api");
        let resource = api.resource("users", &users::TABLE);
        resource
            .insert()
            .fillable([users::EMAIL, users::AGE])
            .before_insert(name_from_avatar);
        api.build().expect("build").test_client()
    }
}

const BOUNDARY: &str = "XyZ";

fn body(parts: &[(&str, Option<&str>, &str)]) -> String {
    let mut out = String::new();
    for (name, file, content) in parts {
        out.push_str(&format!("--{BOUNDARY}\r\n"));
        match file {
            Some(file) => out.push_str(&format!(
                "Content-Disposition: form-data; name=\"{name}\"; filename=\"{file}\"\r\nContent-Type: text/plain\r\n\r\n"
            )),
            None => out.push_str(&format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n")),
        }
        out.push_str(content);
        out.push_str("\r\n");
    }
    out.push_str(&format!("--{BOUNDARY}--\r\n"));
    out
}

async fn send(client: &TestClient, body: String) -> kervan::testing::TestResponse {
    let content_type = format!("multipart/form-data; boundary={BOUNDARY}");
    client
        .send_typed(Method::POST, "/api/users", &content_type, body)
        .await
}

#[tokio::test]
async fn text_parts_are_the_form_and_files_reach_hooks() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        let r = send(
            &client,
            body(&[("email", None, "ada@x.io"), ("age", None, "36"), ("avatar", Some("a.txt"), "hello")]),
        )
        .await;
        assert_eq!(r.status, 201, "[{}] {}", t.name, r.text);
        assert_eq!(
            (r.body["name"].as_str(), r.body["age"].as_i64()),
            (Some("a.txt (5 bytes)"), Some(36)),
            "[{}]",
            t.name
        );

        let r = send(&client, body(&[("email", None, "b@x.io"), ("age", None, "old"), ("avatar", Some("a.txt"), "x")]))
            .await;
        assert_eq!(r.body["errors"]["age"][0]["code"], "type.integer", "[{}] validated like any body", t.name);
        t
    })
    .await;
}

#[tokio::test]
async fn upload_limits_and_broken_bodies() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        let big = "x".repeat(17);
        let r = send(&client, body(&[("email", None, "a@x.io"), ("avatar", Some("big.txt"), &big)])).await;
        assert_eq!(
            (r.status, &r.body["code"], &r.body["params"]),
            (413, &json!("multipart.part_too_large"), &json!({ "max_bytes": 16 })),
            "[{}]",
            t.name
        );

        let files = [("a", Some("1"), "1"), ("b", Some("2"), "2"), ("c", Some("3"), "3")];
        let r = send(&client, body(&files)).await;
        assert_eq!(
            (r.status, &r.body["code"], &r.body["params"]),
            (400, &json!("multipart.too_many_files"), &json!({ "max": 2 })),
            "[{}]",
            t.name
        );

        let r = send(&client, "not multipart at all".to_string()).await;
        assert_eq!(r.status, 400, "[{}] {}", t.name, r.text);
        assert_eq!(t.count("users").await, 0);
        t
    })
    .await;
}
