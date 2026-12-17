//! `cargo run -- kervan inspect [last | last-error | <id>]`: asks the running app (at the
//! config's host and port) for an entry and prints it as text (`?format=llm`). Plain HTTP/1.1
//! to the local server; no client library.

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::PATH;

pub(crate) const USAGE: &str = "usage: kervan inspect [last | last-error | <id>]";

/// `args` are the arguments after `inspect`.
pub(crate) async fn run(host: &str, port: u16, args: &[String]) -> Result<String, String> {
    let which = match args {
        [] => "last",
        [one] => one.as_str(),
        _ => return Err(USAGE.to_string()),
    };
    let id = match which {
        "last" | "last-error" => {
            let filter = if which == "last" { "" } else { "&errors=1" };
            let list = get(host, port, &format!("{PATH}/entries?limit=1{filter}")).await?;
            let list: serde_json::Value =
                serde_json::from_str(&list).map_err(|e| format!("unexpected answer from the inspector: {e}"))?;
            match list["entries"][0]["id"].as_u64() {
                Some(id) => id,
                None if which == "last" => return Ok("no requests recorded yet".into()),
                None => return Ok("no failed request recorded (status 400 or more)".into()),
            }
        }
        id => id
            .parse()
            .map_err(|_| format!("`{id}` is not an entry id. {USAGE}"))?,
    };
    get(host, port, &format!("{PATH}/entries/{id}?format=llm")).await
}

async fn get(host: &str, port: u16, path: &str) -> Result<String, String> {
    let address = format!("{host}:{port}");
    let unreachable = |e: std::io::Error| {
        format!("cannot reach the app at {address} ({e}). Start it (`cargo run`) with `api.inspector(..)` on.")
    };
    let mut stream = tokio::net::TcpStream::connect(&address)
        .await
        .map_err(unreachable)?;
    let request = format!("GET {path} HTTP/1.1\r\nHost: {address}\r\nAccept: */*\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .await
        .map_err(unreachable)?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.map_err(unreachable)?;
    let raw = String::from_utf8_lossy(&raw);
    let (head, body) = raw
        .split_once("\r\n\r\n")
        .ok_or_else(|| format!("no HTTP answer from {address}"))?;
    let status = head.split(' ').nth(1).unwrap_or("");
    match status {
        "200" => Ok(body.to_string()),
        "404" if path.contains("/entries/") => Err("no such entry (it may have been pushed out)".into()),
        "404" => Err(format!("{address} answers, but the inspector is off (`api.inspector(..)` in a debug build)")),
        other => Err(format!("the inspector answered {other}: {body}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inspector::{Inspector, Runtime, routes, wrap};

    #[tokio::test]
    async fn prints_entries_of_a_running_app() {
        let runtime = Runtime::new(&Inspector::new());
        let app = axum::Router::new().route("/hello", axum::routing::get(|| async { "hi" }));
        let app = wrap(app, &runtime).merge(routes(&runtime));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("port");
        let port = listener.local_addr().expect("address").port();
        tokio::spawn(async move { axum::serve(listener, app).await });
        let inspect = |which: &str| {
            let args = vec![which.to_string()];
            async move { run("127.0.0.1", port, &args).await }
        };

        assert_eq!(inspect("last").await.as_deref(), Ok("no requests recorded yet"));
        assert_eq!(get("127.0.0.1", port, "/hello").await.as_deref(), Ok("hi"));
        let text = inspect("last").await.expect("an entry");
        assert!(text.starts_with("Request #1: GET /hello -> 200 ("), "{text}");
        assert_eq!(inspect("1").await.as_deref(), Ok(text.as_str()));
        assert_eq!(inspect("last-error").await.as_deref(), Ok("no failed request recorded (status 400 or more)"));
        assert!(
            inspect("99")
                .await
                .is_err_and(|e| e.starts_with("no such entry"))
        );
        assert!(inspect("x").await.is_err_and(|e| e.contains(USAGE)));
    }

    #[tokio::test]
    async fn says_when_the_app_is_not_running() {
        let port = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("port");
            listener.local_addr().expect("address").port()
        };
        let error = run("127.0.0.1", port, &[])
            .await
            .expect_err("nothing listens");
        assert!(error.starts_with(&format!("cannot reach the app at 127.0.0.1:{port}")), "{error}");
    }
}
