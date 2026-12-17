use axum::http::Method;

use crate::context::{EndpointInfo, EndpointKind, RequestCtx};
use crate::endpoints::EndpointDef;
use crate::hooks::Slot;
use crate::i18n::Languages;
use crate::parents::Parent;

/// One built route: method + path pattern + the endpoint config its handler reads.
pub(crate) struct Route<S> {
    pub method: Method,
    /// axum/matchit syntax: `/api/users/{id}`.
    pub path: String,
    /// The resource path segment, or `""` for a route outside a resource.
    pub resource: &'static str,
    /// `None` for custom routes outside a resource.
    pub info: Option<EndpointInfo>,
    /// The app's languages.
    pub languages: Languages,
    /// Resource middlewares, then the endpoint's own.
    pub middleware: Slot<RequestCtx<S>>,
    pub endpoint: EndpointDef<S>,
}

/// Method and path of each endpoint kind, relative to the resource base path.
pub(crate) struct RouteShape {
    pub method: Method,
    /// Adds `/{id}`.
    pub item: bool,
    /// Adds a fixed segment after it, e.g. `all` → `/users/all`.
    pub suffix: Option<&'static str>,
}

pub(crate) fn shape_of(kind: EndpointKind) -> RouteShape {
    let (method, item, suffix) = match kind {
        EndpointKind::Insert => (Method::POST, false, None),
        EndpointKind::Upsert => (Method::PUT, false, None),
        EndpointKind::BulkInsert => (Method::POST, false, Some("bulk")),
        EndpointKind::BulkPatch => (Method::PATCH, false, Some("bulk")),
        EndpointKind::BulkDelete => (Method::DELETE, false, Some("bulk")),
        EndpointKind::BulkForceDelete => (Method::DELETE, false, Some("bulk/force")),
        EndpointKind::PatchWhere => (Method::PATCH, false, None),
        EndpointKind::DeleteWhere => (Method::DELETE, false, None),
        EndpointKind::Paginate => (Method::GET, false, None),
        EndpointKind::CursorPaginate => (Method::GET, false, None),
        EndpointKind::Search => (Method::GET, false, Some("search")),
        EndpointKind::ListAll => (Method::GET, false, Some("all")),
        EndpointKind::Show => (Method::GET, true, None),
        EndpointKind::Update => (Method::PUT, true, None),
        EndpointKind::Patch => (Method::PATCH, true, None),
        EndpointKind::Delete => (Method::DELETE, true, None),
        EndpointKind::ForceDelete => (Method::DELETE, true, Some("force")),
        EndpointKind::Attach => (Method::POST, false, None),
        EndpointKind::Detach => (Method::DELETE, true, None),
        EndpointKind::Sync => (Method::PUT, false, None),
        // Custom routes carry their own method and path; `Api::build()` reads them directly.
        EndpointKind::Custom => (Method::GET, false, None),
    };
    RouteShape { method, item, suffix }
}

impl RouteShape {
    /// `base` + `/{id_param}` + `/suffix`.
    pub(crate) fn path(&self, base: &str, id_param: &str) -> String {
        let mut path = base.to_string();
        if self.item {
            path.push_str(&format!("/{{{id_param}}}"));
        }
        if let Some(suffix) = self.suffix {
            path.push('/');
            path.push_str(suffix);
        }
        path
    }
}

/// `{prefix}/{parent}/{param}/../{resource}`, without empty segments.
pub(crate) fn base_path(prefix: &str, parents: &[Parent], resource: &str) -> String {
    let mut segments: Vec<String> = vec![prefix.to_string()];
    for parent in parents {
        segments.push(parent.segment.to_string());
        segments.push(format!("{{{}}}", parent.param.unwrap_or("missing_param")));
    }
    segments.push(resource.to_string());
    let mut path = String::new();
    for segment in &segments {
        let segment = segment.trim_matches('/');
        if !segment.is_empty() {
            path.push('/');
            path.push_str(segment);
        }
    }
    path
}

pub(crate) fn handler_name(kind: EndpointKind) -> &'static str {
    match kind {
        EndpointKind::Insert => "kervan::handlers::insert",
        EndpointKind::Upsert => "kervan::handlers::upsert",
        EndpointKind::BulkInsert => "kervan::handlers::bulk_insert",
        EndpointKind::BulkPatch => "kervan::handlers::bulk_patch",
        EndpointKind::BulkDelete => "kervan::handlers::bulk_delete",
        EndpointKind::BulkForceDelete => "kervan::handlers::bulk_delete",
        EndpointKind::PatchWhere => "kervan::handlers::patch_where",
        EndpointKind::DeleteWhere => "kervan::handlers::delete_where",
        EndpointKind::Paginate => "kervan::handlers::paginate",
        EndpointKind::CursorPaginate => "kervan::handlers::cursor_paginate",
        EndpointKind::Search => "kervan::handlers::search",
        EndpointKind::ListAll => "kervan::handlers::list_all",
        EndpointKind::Show => "kervan::handlers::show",
        EndpointKind::Update => "kervan::handlers::update",
        EndpointKind::Patch => "kervan::handlers::patch",
        EndpointKind::Delete => "kervan::handlers::delete",
        EndpointKind::ForceDelete => "kervan::handlers::force_delete",
        EndpointKind::Attach | EndpointKind::Detach | EndpointKind::Sync => "kervan::handlers::link",
        EndpointKind::Custom => "custom",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_segments() {
        assert_eq!(base_path("/api", &[], "users"), "/api/users");
        assert_eq!(base_path("/api/v1", &[], "users"), "/api/v1/users");
        assert_eq!(base_path("", &[], "users"), "/users");
    }

    #[test]
    fn shapes() {
        assert_eq!(shape_of(EndpointKind::ListAll).path("/api/users", "id"), "/api/users/all");
        assert_eq!(shape_of(EndpointKind::Show).path("/api/users", "user_id"), "/api/users/{user_id}");
        assert_eq!(shape_of(EndpointKind::Insert).path("/api/users", "id"), "/api/users");
        assert_eq!(shape_of(EndpointKind::BulkPatch).path("/api/users", "id"), "/api/users/bulk");
        assert_eq!(shape_of(EndpointKind::BulkForceDelete).path("/api/users", "id"), "/api/users/bulk/force");
    }
}
