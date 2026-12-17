//! `POST /api/uploads` (`routes::upload`): a multipart image, checked by its bytes.

use http::Method;
use kervan::serde_json::json;
use kervan::testing::{TestClient, TestResponse};

use crate::common::each_backend;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n rest of the image";

async fn send(client: &TestClient, field: &str, file_name: &str, bytes: &[u8]) -> TestResponse {
    let mut body = format!(
        "--b\r\ncontent-disposition: form-data; name=\"{field}\"; filename=\"{file_name}\"\r\ncontent-type: image/png\r\n\r\n"
    )
    .into_bytes();
    body.extend_from_slice(bytes);
    body.extend_from_slice(b"\r\n--b--\r\n");
    client
        .send_typed(Method::POST, "/api/uploads", "multipart/form-data; boundary=b", body)
        .await
}

#[tokio::test]
async fn an_image_is_stored_under_a_name_the_server_makes() {
    each_backend(|env| async move {
        let r = send(&env.admin, "file", "../../etc/passwd.png", PNG).await;
        assert_eq!(r.status, 201, "[{}] {}", env.backend, r.text);
        let name = r.body["file"].as_str().expect("file").to_string();
        assert!(name.ends_with(".png") && !name.contains('/'), "{name}");
        let dir = &env.upload_dir;
        assert_eq!(std::fs::read(dir.join(&name)).expect("stored"), PNG);
        let _ = std::fs::remove_dir_all(dir);
    })
    .await;
}

#[tokio::test]
async fn a_file_that_is_not_an_image_is_refused() {
    each_backend(|env| async move {
        for bytes in [b"<script>".as_slice(), b"RIFF\0\0\0\0WAVEfmt "] {
            let r = send(&env.admin, "file", "photo.png", bytes).await;
            assert_eq!((r.status, &r.body["code"]), (400, &json!("upload.not_an_image")), "[{}]", env.backend);
        }
        let r = send(&env.admin, "avatar", "photo.png", PNG).await;
        assert_eq!((r.status, &r.body["code"]), (400, &json!("upload.missing")));
    })
    .await;
}

#[tokio::test]
async fn only_an_admin_uploads() {
    each_backend(|env| async move {
        assert_eq!(send(&env.client, "file", "a.png", PNG).await.status, 401, "[{}]", env.backend);
    })
    .await;
}
