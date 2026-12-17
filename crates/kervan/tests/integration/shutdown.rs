//! Graceful shutdown with a real server: running requests and events finish, new connections
//! are refused, and the timeout cuts off what takes too long.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::common::each_backend;
use crate::common::schema::{ddl, users};
use kervan::prelude::*;
use kervan::{AfterInsert, RequestCtx, route};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::oneshot;

struct State {
    event_done: Arc<AtomicBool>,
}

async fn slow(_: RequestCtx<State>) -> Result<Response, Halt> {
    tokio::time::sleep(Duration::from_millis(400)).await;
    Ok(Response::text(StatusCode::OK, "done"))
}

async fn very_slow(_: RequestCtx<State>) -> Result<Response, Halt> {
    tokio::time::sleep(Duration::from_secs(30)).await;
    Ok(Response::text(StatusCode::OK, "never"))
}

async fn slow_event(ctx: AfterInsert<State>) -> TaskResult {
    tokio::time::sleep(Duration::from_millis(400)).await;
    ctx.state.event_done.store(true, Ordering::SeqCst);
    Ok(())
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .expect("bind")
        .local_addr()
        .expect("addr")
        .port()
}

/// Starts `api` on a free port; returns the port, the trigger and the server task.
async fn start(api: Api<State>) -> (u16, oneshot::Sender<()>, tokio::task::JoinHandle<Result<(), kervan::Error>>) {
    let app = api.build().expect("build");
    let port = app_port(&app);
    let (stop, stopped) = oneshot::channel::<()>();
    let server = tokio::spawn(app.serve_until(async move {
        let _ = stopped.await;
    }));
    for _ in 0..100 {
        if TcpStream::connect(("127.0.0.1", port)).await.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    (port, stop, server)
}

fn app_port(app: &kervan::BuiltApp<State>) -> u16 {
    app.config().port
}

fn api(db: Database, timeout: Duration, event_done: Arc<AtomicBool>) -> Api<State> {
    let config =
        AppConfig { host: "127.0.0.1".into(), port: free_port(), shutdown_timeout: timeout, ..AppConfig::default() };
    Api::new(config, db, State { event_done })
}

async fn send(port: u16, request: String) -> std::io::Result<String> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await?;
    stream.write_all(request.as_bytes()).await?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer).await?;
    Ok(answer)
}

fn get(path: &str) -> String {
    format!("GET {path} HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n")
}

#[tokio::test]
async fn a_running_request_finishes_and_new_connections_are_refused() {
    let mut api = api(Database::lazy_for_tests(), Duration::from_secs(5), Arc::default());
    api.route(route::get("/slow")).handler(slow);
    let (port, stop, server) = start(api).await;

    let running = tokio::spawn(send(port, get("/slow")));
    tokio::time::sleep(Duration::from_millis(100)).await;
    stop.send(()).expect("server is running");
    tokio::time::sleep(Duration::from_millis(50)).await;

    let late = send(port, get("/slow")).await;
    assert!(matches!(late.as_deref(), Err(_) | Ok("")), "a new connection was served: {late:?}");
    let answer = running.await.expect("task").expect("answer");
    assert!(answer.starts_with("HTTP/1.1 200") && answer.ends_with("done"), "{answer}");
    server.await.expect("task").expect("serve returns Ok");
}

#[tokio::test]
async fn the_timeout_cuts_off_what_takes_too_long() {
    let mut api = api(Database::lazy_for_tests(), Duration::from_millis(200), Arc::default());
    api.route(route::get("/very-slow")).handler(very_slow);
    let (port, stop, server) = start(api).await;

    let running = tokio::spawn(send(port, get("/very-slow")));
    tokio::time::sleep(Duration::from_millis(100)).await;
    let began = Instant::now();
    stop.send(()).expect("server is running");
    server.await.expect("task").expect("serve returns Ok");
    assert!(began.elapsed() < Duration::from_secs(3), "took {:?}", began.elapsed());
    // The cut-off request ends when the process exits after `serve` returns; here, by hand.
    running.abort();
}

#[tokio::test]
async fn running_events_finish_before_the_pool_closes() {
    each_backend(ddl, |t| async move {
        let done = Arc::new(AtomicBool::new(false));
        let mut api = api(t.db.clone(), Duration::from_secs(5), Arc::clone(&done));
        api.resource("users", &users::TABLE)
            .insert()
            .fillable([users::EMAIL, users::NAME])
            .after_commit_event(slow_event);
        let app = api.build().expect("build");
        let port = app.config().port;
        let (stop, stopped) = oneshot::channel::<()>();
        let server = tokio::spawn(app.serve_until(async move {
            let _ = stopped.await;
        }));
        for _ in 0..100 {
            if TcpStream::connect(("127.0.0.1", port)).await.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let body = r#"{"email":"ada@x.io","name":"Ada"}"#;
        let request = format!(
            "POST /users HTTP/1.1\r\nhost: x\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        let answer = send(port, request).await.expect("answer");
        assert!(answer.starts_with("HTTP/1.1 201"), "[{}] {answer}", t.name);
        assert!(!done.load(Ordering::SeqCst), "[{}] the event is still sleeping", t.name);
        stop.send(()).expect("server is running");
        server.await.expect("task").expect("serve returns Ok");
        assert!(done.load(Ordering::SeqCst), "[{}] serve returned before the event finished", t.name);
        t
    })
    .await;
}
