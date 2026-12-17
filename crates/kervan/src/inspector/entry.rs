//! One recorded request, and its JSON forms (the list's summary and the full entry).

use std::time::Duration;

use chrono::{DateTime, Utc};
use serde_json::{Value, json};

/// One SQL statement: its text (placeholders, no values), duration and whether it succeeded.
#[derive(Debug, Clone)]
pub(crate) struct Query {
    pub sql: String,
    pub took: Duration,
    pub ok: bool,
}

/// One `tracing` event of the request (info, warn or error).
#[derive(Debug, Clone)]
pub(crate) struct LogLine {
    pub level: &'static str,
    pub target: String,
    pub message: String,
}

/// The error a request ended with: the response's `code` and `message`, and the logged detail
/// of an internal error.
#[derive(Debug, Clone, Default)]
pub(crate) struct ErrorInfo {
    pub code: Option<String>,
    pub message: Option<String>,
    pub detail: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct Entry {
    pub id: u64,
    pub at: DateTime<Utc>,
    pub method: String,
    pub path: String,
    pub route: Option<String>,
    pub status: u16,
    pub took: Duration,
    pub request: Message,
    pub response: Message,
    pub steps: Vec<String>,
    pub queries: Vec<Query>,
    pub queries_dropped: usize,
    pub logs: Vec<LogLine>,
    pub logs_dropped: usize,
    pub error: Option<ErrorInfo>,
    pub warnings: Vec<String>,
}

/// A request or response: masked headers (`[[name, value], ..]`), masked query parameters
/// (requests only) and the body as `capture::body` kept it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Message {
    pub headers: Value,
    pub query: Option<Value>,
    pub body: Value,
}

pub(crate) fn millis(d: Duration) -> f64 {
    (d.as_secs_f64() * 10_000.0).round() / 10.0
}

impl Entry {
    /// What the list shows.
    pub(crate) fn summary(&self) -> Value {
        json!({
            "id": self.id,
            "at": self.at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            "method": self.method,
            "path": self.path,
            "route": self.route,
            "status": self.status,
            "duration_ms": millis(self.took),
            "queries": self.queries.len() + self.queries_dropped,
            "error": self.error.as_ref().and_then(|e| e.code.clone()),
            "warnings": self.warnings,
        })
    }

    /// The whole entry.
    pub(crate) fn full(&self) -> Value {
        let mut out = self.summary();
        out["request"] = message(&self.request);
        out["response"] = message(&self.response);
        out["steps"] = json!(self.steps);
        out["queries"] = Value::Array(
            self.queries
                .iter()
                .map(|q| json!({ "sql": q.sql, "duration_ms": millis(q.took), "ok": q.ok }))
                .collect(),
        );
        out["queries_dropped"] = json!(self.queries_dropped);
        out["logs"] = Value::Array(
            self.logs
                .iter()
                .map(|l| json!({ "level": l.level, "target": l.target, "message": l.message }))
                .collect(),
        );
        out["logs_dropped"] = json!(self.logs_dropped);
        out["error"] = match &self.error {
            Some(e) => json!({ "code": e.code, "message": e.message, "detail": e.detail }),
            None => Value::Null,
        };
        out
    }
}

fn message(m: &Message) -> Value {
    let mut out = json!({ "headers": m.headers, "body": m.body });
    if let Some(query) = &m.query {
        out["query"] = query.clone();
    }
    out
}
