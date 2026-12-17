//! An entry as plain text for an LLM (or a person in a terminal): what was asked, what the route
//! is configured to do (`--explain`), what ran, and how it ended. Masked values stay masked.

use std::fmt::Write;

use serde_json::Value;

use super::entry::Entry;

pub(crate) fn text(entry: &Entry, explain: Option<&str>) -> String {
    let full = entry.full();
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Request #{}: {} {} -> {} ({} ms) at {}",
        entry.id,
        entry.method,
        entry.path,
        entry.status,
        full["duration_ms"],
        full["at"].as_str().unwrap_or("")
    );
    let _ = writeln!(out, "Route: {}", entry.route.as_deref().unwrap_or("none matched"));
    if let Some(error) = &entry.error {
        out.push_str("\n## Error\n");
        for (name, value) in [("code", &error.code), ("message", &error.message), ("detail", &error.detail)] {
            if let Some(value) = value {
                let _ = writeln!(out, "{name}: {value}");
            }
        }
    }
    if !entry.warnings.is_empty() {
        out.push_str("\n## Warnings\n");
        for warning in &entry.warnings {
            let _ = writeln!(out, "- {warning}");
        }
    }
    if let Some(explain) = explain {
        out.push_str("\n## Route configuration (`kervan routes --explain`)\n");
        out.push_str(explain.trim_end());
        out.push('\n');
    }
    if !entry.steps.is_empty() {
        out.push_str("\n## Steps that ran\n");
        for (i, step) in entry.steps.iter().enumerate() {
            let _ = writeln!(out, "{}. {step}", i + 1);
        }
    }
    if !entry.queries.is_empty() {
        let _ = writeln!(out, "\n## SQL ({}; values are not recorded)", entry.queries.len() + entry.queries_dropped);
        for (i, query) in full["queries"].as_array().into_iter().flatten().enumerate() {
            let failed = if query["ok"] == Value::Bool(false) { " FAILED" } else { "" };
            let _ = writeln!(
                out,
                "{}. [{} ms{failed}] {}",
                i + 1,
                query["duration_ms"],
                query["sql"].as_str().unwrap_or("")
            );
        }
        if entry.queries_dropped > 0 {
            let _ = writeln!(out, "({} more not kept)", entry.queries_dropped);
        }
    }
    if !entry.logs.is_empty() {
        out.push_str("\n## Logs\n");
        for log in &entry.logs {
            let _ = writeln!(out, "{} {}: {}", log.level.to_uppercase(), log.target, log.message);
        }
    }
    for (title, message) in [("Request", &full["request"]), ("Response", &full["response"])] {
        let _ = writeln!(out, "\n## {title}");
        for pair in message["headers"].as_array().into_iter().flatten() {
            let _ = writeln!(out, "{}: {}", pair[0].as_str().unwrap_or(""), pair[1].as_str().unwrap_or(""));
        }
        if let Some(query) = message
            .get("query")
            .filter(|q| q.as_object().is_some_and(|o| !o.is_empty()))
        {
            let _ = writeln!(out, "query: {query}");
        }
        match &message["body"] {
            Value::Null => out.push_str("(no body)\n"),
            body => {
                let pretty = serde_json::to_string_pretty(body).unwrap_or_default();
                let _ = writeln!(out, "\n{pretty}");
            }
        }
    }
    out
}
