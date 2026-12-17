//! Build checks of `Api::scope(..)` (KERVAN-E083 to E085), and handing the scopes to every
//! endpoint.

use super::route::Route;
use crate::endpoints::EndpointDef;
use crate::error::BuildError;
use crate::include::Include;
use crate::scope::{PendingScope, Scopes};

/// KERVAN-E083: one scope per table.
pub(crate) fn duplicates<S>(pending: &[PendingScope<S>]) -> Vec<BuildError> {
    let mut errors = Vec::new();
    for (i, scope) in pending.iter().enumerate() {
        if let Some(first) = pending[..i]
            .iter()
            .find(|p| p.table.name == scope.table.name)
        {
            errors.push(BuildError::new(
                "KERVAN-E083",
                format!("scope {}", scope.table.name),
                format!("table `{}` has two scopes: {} and {}", scope.table.name, first.name, scope.name),
                "keep one `api.scope(..)` per table; put both rules in one function.",
            ));
        }
    }
    errors
}

/// Gives every endpoint the scopes, and checks the upserts (KERVAN-E084).
pub(crate) fn routes<S>(routes: &mut [Route<S>], scopes: &Scopes) -> Vec<BuildError> {
    let mut errors = Vec::new();
    for route in routes.iter_mut() {
        route.endpoint.set_row_scopes(scopes);
        let (EndpointDef::Upsert(upsert), Some(info)) = (&route.endpoint, &route.info) else {
            continue;
        };
        let at = format!("{} {}", route.method, route.path);
        let scoped = scopes.get(info.table.name).is_some();
        match (scoped, upsert.unscoped) {
            (true, None) => errors.push(BuildError::new(
                "KERVAN-E084",
                at,
                format!(
                    "upsert on `{}`, which has a scope: the row it overwrites is found by its unique key, so the scope cannot guard it",
                    info.table.name
                ),
                "guard it in a `before_upsert` hook (e.g. set the owner column from the session and make it part of the conflict key), then say so: `.unscoped(\"why\")`.",
            )),
            (false, Some(_)) => errors.push(BuildError::new(
                "KERVAN-E084",
                at,
                format!("`.unscoped(..)` on `{}`, which has no scope", info.table.name),
                "remove `.unscoped(..)`.",
            )),
            (true, Some(why)) if why.trim().is_empty() => errors.push(BuildError::new(
                "KERVAN-E084",
                at,
                "`.unscoped(\"\")` without a reason",
                "write why the upsert is safe without the scope.",
            )),
            _ => {}
        }
    }
    errors
}

/// KERVAN-E085: a cached endpoint that reads a scoped table must not share entries between
/// clients: one client's rows would reach another. Its cache scope needs a part (a cookie, a
/// header, `.from(..)`) that tells clients apart.
pub(crate) fn cache<S>(routes: &[Route<S>], scopes: &Scopes) -> Vec<BuildError> {
    let mut errors = Vec::new();
    for route in routes {
        let (Some(cache), Some(info)) = (route.endpoint.cache(), &route.info) else {
            continue;
        };
        let Some(cache_scope) = cache.scope else { continue };
        if !cache_scope.is_shared() {
            continue;
        }
        let mut tables = vec![info.table.name];
        tables.extend(route.endpoint.parents().iter().map(|p| p.key.table));
        if let Some(rules) = route.endpoint.query_rules() {
            include_tables(&rules.includes, &mut tables);
        }
        if let Some(table) = tables.into_iter().find(|t| scopes.get(t).is_some()) {
            errors.push(BuildError::new(
                "KERVAN-E085",
                format!("{} {}", route.method, route.path),
                format!(
                    "cached with scope `{}`, which every client shares, but it reads `{table}`, which has a row scope",
                    cache_scope.name
                ),
                "use a cache scope that names the caller (a session cookie, the authorization header or `.from(..)`), or remove `.cache(..)`.",
            ));
        }
    }
    errors
}

fn include_tables(includes: &[Include], out: &mut Vec<&'static str>) {
    for include in includes {
        out.push(include.view.table.name);
        include_tables(&include.children, out);
    }
}
