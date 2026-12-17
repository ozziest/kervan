//! `kervan routes --explain`: what a route does, from its config.

use serde_json::{Value, json};

use super::route::{Route, handler_name};
use crate::context::{EndpointInfo, EndpointKind};
use crate::endpoints::EndpointDef;
use crate::handlers::{self, Step};
use crate::trace;

/// One route as `kervan routes` shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteInfo {
    pub method: String,
    pub path: String,
    pub resource: &'static str,
    pub kind: &'static str,
    pub handler: &'static str,
    pub table: &'static str,
    pub primary_key: String,
    pub transaction: bool,
    /// Steps of a successful request, in order (wrapper + handler + commit events). Labels are
    /// exactly what the request records (`x-kervan-steps`).
    pub steps: Vec<Step>,
}

pub(crate) fn route_info<S: Send + Sync + 'static>(route: &Route<S>) -> RouteInfo {
    let transaction = route.endpoint.transaction();
    let mut steps = handlers::slot_steps(&route.middleware);
    if let Some(cache) = route.endpoint.cache() {
        steps.push(Step::new("cache.lookup", cache.describe()));
    }
    if transaction {
        steps.push(Step::new("transaction.open", ""));
    }
    let (handler_steps, commit_events) = match (&route.endpoint, &route.info) {
        (EndpointDef::Custom(custom), _) => {
            (vec![Step::new(trace::hook_label("handler", custom.handler.name()), "")], Vec::new())
        }
        (endpoint, Some(info)) => describe(endpoint, info),
        // Only custom routes are built without an EndpointInfo.
        (_, None) => (Vec::new(), Vec::new()),
    };
    steps.extend(handler_steps);
    if transaction {
        steps.push(Step::new("transaction.commit", ""));
    }
    if let (Some(crate::endpoints::Invalidation::Clear), Some(info)) = (route.endpoint.invalidation(), &route.info) {
        steps.push(Step::new("cache.invalidate", format!("tagged entries that read {}", info.table.name)));
    }
    let synced: Vec<&str> = route
        .endpoint
        .search_sync()
        .iter()
        .map(|i| i.name)
        .collect();
    if !synced.is_empty() {
        steps.push(Step::new(
            "search.sync",
            format!(
                "queue the {} for {} (sent in the background)",
                if matches!(
                    route.endpoint.kind(),
                    EndpointKind::BulkInsert
                        | EndpointKind::BulkPatch
                        | EndpointKind::BulkDelete
                        | EndpointKind::BulkForceDelete
                        | EndpointKind::PatchWhere
                        | EndpointKind::DeleteWhere
                ) {
                    "rows"
                } else {
                    "row"
                },
                synced.join(", ")
            ),
        ));
    }
    steps.extend(commit_events.into_iter().map(|label| Step::new(label, "")));

    let (table, primary_key) = match &route.info {
        Some(info) => {
            let pk = info.table.primary_key;
            (info.table.name, format!("{}, {}", pk.name, pk.ty.label()))
        }
        None => ("-", "-".to_string()),
    };
    let handler = match &route.endpoint {
        EndpointDef::Custom(custom) => custom.handler.name(),
        other => handler_name(other.kind()),
    };
    RouteInfo {
        method: route.method.to_string(),
        path: route.path.clone(),
        resource: if route.resource.is_empty() { "-" } else { route.resource },
        kind: route.endpoint.kind().as_str(),
        handler,
        table,
        primary_key,
        transaction,
        steps,
    }
}

/// The built-in handler's steps and the commit event labels.
fn describe<S: Send + Sync + 'static>(endpoint: &EndpointDef<S>, info: &EndpointInfo) -> (Vec<Step>, Vec<String>) {
    match endpoint {
        EndpointDef::Insert(cfg) => (handlers::describe_insert(cfg, info), cfg.common.commit_events.step_names()),
        EndpointDef::Upsert(cfg) => (handlers::describe_upsert(cfg, info), cfg.common.commit_events.step_names()),
        EndpointDef::BulkInsert(cfg) => {
            (handlers::describe_bulk_insert(cfg, info), cfg.common.commit_events.step_names())
        }
        EndpointDef::BulkPatch(cfg) => {
            (handlers::describe_bulk_patch(cfg, info), cfg.common.commit_events.step_names())
        }
        EndpointDef::BulkDelete(cfg) => {
            (handlers::describe_bulk_delete(cfg, info), cfg.common.commit_events.step_names())
        }
        EndpointDef::BulkForceDelete(cfg) => {
            (handlers::describe_bulk_delete(cfg, info), cfg.common.commit_events.step_names())
        }
        EndpointDef::PatchWhere(cfg) => {
            (handlers::describe_patch_where(cfg, info), cfg.common.commit_events.step_names())
        }
        EndpointDef::DeleteWhere(cfg) => {
            (handlers::describe_delete_where(cfg, info), cfg.common.commit_events.step_names())
        }
        EndpointDef::Paginate(cfg) => (handlers::describe_paginate(cfg, info), cfg.common.commit_events.step_names()),
        EndpointDef::CursorPaginate(cfg) => {
            (handlers::describe_cursor_paginate(cfg, info), cfg.common.commit_events.step_names())
        }
        EndpointDef::Search(cfg) => (handlers::describe_search(cfg, info), cfg.common.commit_events.step_names()),
        EndpointDef::ListAll(cfg) => (handlers::describe_list_all(cfg, info), cfg.common.commit_events.step_names()),
        EndpointDef::Show(cfg) => (handlers::describe_show(cfg, info), cfg.common.commit_events.step_names()),
        EndpointDef::Update(cfg) => (handlers::describe_update(cfg, info), cfg.common.commit_events.step_names()),
        EndpointDef::Patch(cfg) => (handlers::describe_patch(cfg, info), cfg.common.commit_events.step_names()),
        EndpointDef::Delete(cfg) => (handlers::describe_delete(cfg, info), cfg.common.commit_events.step_names()),
        EndpointDef::ForceDelete(cfg) => {
            (handlers::describe_force_delete(cfg, info), cfg.common.commit_events.step_names())
        }
        EndpointDef::Link(cfg) => (handlers::describe_link(cfg, info), cfg.common.commit_events.step_names()),
        EndpointDef::Custom(_) => (Vec::new(), Vec::new()),
    }
}

impl RouteInfo {
    /// The step labels only, in order.
    pub fn step_labels(&self) -> Vec<String> {
        self.steps.iter().map(|s| s.label.clone()).collect()
    }

    /// `GET /api/users  users · paginate → kervan::handlers::paginate`
    pub fn summary(&self) -> String {
        format!("{} {}  {} · {} → {}", self.method, self.path, self.resource, self.kind, self.handler)
    }

    /// The full `--explain` text.
    pub fn explain(&self) -> String {
        let mut out = format!("{}\n", self.summary());
        if self.table == "-" {
            out.push_str("  table        -\n");
        } else {
            out.push_str(&format!("  table        {} (pk: {})\n", self.table, self.primary_key));
        }
        out.push_str(&format!("  transaction  {}\n", if self.transaction { "yes" } else { "no" }));
        out.push_str("  steps\n");
        for (i, step) in self.steps.iter().enumerate() {
            let label = match step.label.strip_prefix("> ") {
                Some(rest) => format!("▸ {rest}"),
                None => step.label.clone(),
            };
            let line = format!("    {:>2}  {label:<22}  {}", i + 1, step.detail);
            out.push_str(line.trim_end());
            out.push('\n');
        }
        out
    }

    pub fn to_json(&self) -> Value {
        json!({
            "method": self.method,
            "path": self.path,
            "resource": self.resource,
            "endpoint": self.kind,
            "handler": self.handler,
            "table": self.table,
            "primary_key": self.primary_key,
            "transaction": self.transaction,
            "steps": self.steps.iter().map(|s| json!({ "step": s.label, "detail": s.detail })).collect::<Vec<_>>(),
        })
    }
}
