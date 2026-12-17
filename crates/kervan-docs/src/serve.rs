//! A local preview server for the built site. It only listens on 127.0.0.1.
//!
//! With a `base_path` such as `/kervan`, the site is served under that folder, the way GitHub
//! Pages serves it, so a link that forgets the base path is broken here too.

use std::net::SocketAddr;
use std::path::Path;

use axum::Router;
use axum::http::StatusCode;
use axum::response::Redirect;
use tower_http::services::{ServeDir, ServeFile};
use tower_http::set_status::SetStatus;

pub async fn serve(dist: &Path, base_path: &str, port: u16) -> std::io::Result<()> {
    let not_found = SetStatus::new(ServeFile::new(dist.join("404.html")), StatusCode::NOT_FOUND);
    let files = ServeDir::new(dist).not_found_service(not_found.clone());
    let app = if base_path.is_empty() {
        Router::new().fallback_service(files)
    } else {
        let home = format!("{base_path}/");
        Router::new()
            .route("/", axum::routing::get(move || async move { Redirect::temporary(&home) }))
            .nest_service(base_path, files)
            .fallback_service(not_found)
    };
    let address = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = tokio::net::TcpListener::bind(address).await?;
    println!("docs: http://{address}{base_path}/  (Ctrl+C to stop)");
    axum::serve(listener, app).await
}
