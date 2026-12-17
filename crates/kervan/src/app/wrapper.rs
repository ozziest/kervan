//! The shared wrapper every route goes through. The exact list:
//!
//! 1. build the `RequestCtx`
//! 2. run the middlewares: the resource's, then the endpoint's (no transaction yet)
//!    [.cache] look the request up in the cache store; a hit is returned as it was stored
//!    [Api::actor] load the actor (who is asking) into the request
//! 3. open the transaction if the endpoint has `.transaction()`
//! 4. call the handler (a built-in one gets a `ResourceCtx`; a custom one the `RequestCtx`)
//! 5. turn a `Halt` into a response
//! 6. catch a panic from user code → 500 (the server keeps running)
//! 7. commit if status < 400, otherwise roll back
//! 8. [.invalidate_cache] remove the tagged cache entries that read the table
//! 9. [.sync_search] queue the written row for its search indexes (sent in the background)
//! 10. start `after_commit_event`s if the response succeeded and the commit worked
//! 11. [Resource::version] a `GET` whose `If-None-Match` matches the response's `ETag` → `304`

use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use futures::FutureExt;

use super::built::Runtime;
use super::route::Route;
use crate::context::RequestCtx;
use crate::db::{Db, Pending, TxHandle};
use crate::endpoints::EndpointDef;
use crate::error::Halt;
use crate::handlers::{self, Outcome};
use crate::http::{Request, Response};
use crate::search::SearchOp;
use crate::trace;

pub(crate) async fn run_route<S: Send + Sync + 'static>(
    route: &Route<S>,
    runtime: &Runtime<S>,
    req: Request,
) -> Response {
    let language = route.languages.choose(req.header("accept-language"));
    let req = req.with_language(language);
    // Read now: `req` moves into the handler. Only `GET` answers `304` (RFC 9110 §13.1.2).
    let if_none_match: Vec<String> = if req.method() == axum::http::Method::GET {
        req.header_values("if-none-match")
            .into_iter()
            .map(str::to_string)
            .collect()
    } else {
        Vec::new()
    };
    let render = crate::i18n::Render::new(language, runtime.translate.as_ref());
    let mut tx: Option<(TxHandle, Pending)> = None;
    // `AssertUnwindSafe`: after a panic, the request's whole context is dropped and never reused;
    // only the transaction box survives, and it is rolled back below.
    let outcome = AssertUnwindSafe(execute(route, runtime, req, &mut tx))
        .catch_unwind()
        .await;
    let (response, after_commit, written) = match outcome {
        Ok(Ok(Outcome { response, after_commit, written })) => (response, after_commit, written),
        Ok(Err(halt)) => (halt.into_response(render), None, Vec::new()),
        Err(panic) => (
            Halt::internal(format!("handler panicked: {}", panic_message(&panic))).into_response(render),
            None,
            Vec::new(),
        ),
    };
    let success = response.status.as_u16() < 400;

    if let Some((handle, pending)) = tx {
        match handle.finish(success).await {
            Ok(_) => trace::step(if success { "transaction.commit" } else { "transaction.rollback" }),
            Err(e) => return Halt::internal(format!("transaction finish failed: {e}")).into_response(render),
        }
        // `ctx.db.invalidate_cache(..)` and `ctx.db.sync_search(..)` calls made inside the
        // transaction, now that it committed.
        let work = std::mem::take(
            &mut *pending
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        );
        if success && let Some(store) = &runtime.cache {
            for table in work.tables {
                store.invalidate(table).await;
            }
        }
        if success && let Some(search) = &runtime.search {
            search.send(work.search);
        }
    }
    // After the commit, so a request that reads right after this one never stores old rows.
    if success
        && let (Some(crate::endpoints::Invalidation::Clear), Some(store), Some(info)) =
            (route.endpoint.invalidation(), &runtime.cache, &route.info)
    {
        store.invalidate(route.endpoint.table_written(info)).await;
        trace::step("cache.invalidate");
    }
    // After the commit too: the worker reads the row as committed.
    if success
        && let Some(search) = &runtime.search
        && !written.is_empty()
    {
        let indexes = route.endpoint.search_sync();
        if !indexes.is_empty() {
            search.send(written.iter().flat_map(|id| {
                indexes
                    .iter()
                    .map(|index| SearchOp { index: *index, id: id.clone() })
            }));
            trace::step("search.sync");
        }
    }
    if success && let Some(start) = after_commit {
        start();
    }
    let response = with_language(response, &route.languages, language);
    not_modified(response, &if_none_match)
}

/// A `200` with an `ETag` that `If-None-Match` names becomes a `304` with the same headers and
/// no body. Also for a response that came from the cache.
fn not_modified(response: Response, if_none_match: &[String]) -> Response {
    if if_none_match.is_empty() || response.status != axum::http::StatusCode::OK {
        return response;
    }
    let values: Vec<&str> = if_none_match.iter().map(String::as_str).collect();
    let matches = response
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("etag"))
        .is_some_and(|(_, etag)| crate::etag::none_match(&values, etag));
    if !matches {
        return response;
    }
    trace::step("etag.not_modified");
    Response { status: axum::http::StatusCode::NOT_MODIFIED, headers: response.headers, body: crate::http::Body::Empty }
}

/// JSON responses say which language their messages are in, and, when the app has more than
/// one, that the language came from `Accept-Language` (`Vary`, so a shared cache keeps them apart).
pub(crate) fn with_language(response: Response, languages: &crate::i18n::Languages, language: &str) -> Response {
    match response.body {
        crate::http::Body::Json(_) => {
            let response = response.header("content-language", language);
            if languages.supported.len() > 1 { response.header("vary", "Accept-Language") } else { response }
        }
        _ => response,
    }
}

async fn execute<S: Send + Sync + 'static>(
    route: &Route<S>,
    runtime: &Runtime<S>,
    req: Request,
    tx: &mut Option<(TxHandle, Pending)>,
) -> Result<Outcome, Halt> {
    let db = Db::new(runtime.db.clone())
        .with_cache(runtime.cache.clone())
        .with_search(runtime.search.clone());
    let ctx = RequestCtx { req, db, state: Arc::clone(&runtime.state), endpoint: route.info };
    // Before the transaction: a rejected request (401, 403, 429) never opens one.
    let mut ctx = route.middleware.run(ctx).await?;

    // After the middlewares: a rejected request is never answered from the cache.
    let mut bypass = None;
    let cached = match (route.endpoint.cache(), &runtime.cache) {
        (Some(cache), Some(store)) => {
            trace::step("cache.lookup");
            // `Api::build()` gave every cached endpoint a scope.
            let scope = cache
                .scope
                .ok_or_else(|| Halt::internal("a cached endpoint has no scope"))?;
            let secret = store
                .secret()
                .ok_or_else(|| Halt::internal("the cache store has no key secret"))?;
            // An MCP call with a checked token runs without its `Authorization` header, so a
            // scope keyed on it would no longer tell callers apart: no cache for it.
            let key = match ctx.req.mcp_token() {
                Some(_) => None,
                None => crate::cache::key(cache.prefix, &scope, secret, &ctx.req),
            };
            match key {
                // The scope says not to cache this request: neither read nor written.
                None => {
                    bypass = Some(cache);
                    None
                }
                Some(key) => match store.get(&key).await {
                    Ok(Some(response)) => {
                        return Ok(Outcome {
                            response: mark(response, cache, "Hit"),
                            after_commit: None,
                            written: Vec::new(),
                        });
                    }
                    Ok(None) => Some((cache, store, key)),
                    // The store is unreachable: no cache at all for this request.
                    Err(()) => None,
                },
            }
        }
        _ => None,
    };

    // After the cache: a hit needs no actor. Before the transaction: a refused actor (403)
    // never opens one.
    if let Some(actor) = &runtime.actor {
        actor.load(&mut ctx.req, &ctx.db).await?;
    }

    if route.endpoint.transaction() {
        let (db, handle) = Db::begin(&runtime.db).await?;
        let pending = Pending::default();
        ctx.db = Db {
            cache: runtime.cache.clone(),
            search: runtime.search.clone(),
            pending: Some(Arc::clone(&pending)),
            ..db
        };
        *tx = Some((handle, pending));
        trace::step("transaction.open");
    }

    if let EndpointDef::Custom(custom) = &route.endpoint {
        trace::step(trace::hook_label("handler", custom.handler.name()));
        let response = custom.handler.call(ctx).await?;
        return Ok(Outcome { response, after_commit: None, written: Vec::new() });
    }
    let ctx = ctx.into_resource()?;
    let mut outcome = match &route.endpoint {
        EndpointDef::Insert(cfg) => handlers::insert(ctx, cfg).await,
        EndpointDef::Upsert(cfg) => handlers::upsert(ctx, cfg).await,
        EndpointDef::BulkInsert(cfg) => handlers::bulk_insert(ctx, cfg).await,
        EndpointDef::BulkPatch(cfg) => handlers::bulk_patch(ctx, cfg).await,
        EndpointDef::BulkDelete(cfg) => handlers::bulk_delete(ctx, cfg).await,
        EndpointDef::BulkForceDelete(cfg) => handlers::bulk_delete(ctx, cfg).await,
        EndpointDef::PatchWhere(cfg) => handlers::patch_where(ctx, cfg).await,
        EndpointDef::DeleteWhere(cfg) => handlers::delete_where(ctx, cfg).await,
        EndpointDef::Paginate(cfg) => handlers::paginate(ctx, cfg).await,
        EndpointDef::CursorPaginate(cfg) => handlers::cursor_paginate(ctx, cfg).await,
        EndpointDef::Search(cfg) => handlers::search(ctx, cfg, runtime.search.as_ref()).await,
        EndpointDef::ListAll(cfg) => handlers::list_all(ctx, cfg).await,
        EndpointDef::Show(cfg) => handlers::show(ctx, cfg).await,
        EndpointDef::Update(cfg) => handlers::update(ctx, cfg).await,
        EndpointDef::Patch(cfg) => handlers::patch(ctx, cfg).await,
        EndpointDef::Delete(cfg) => handlers::delete(ctx, cfg).await,
        EndpointDef::ForceDelete(cfg) => handlers::force_delete(ctx, cfg).await,
        EndpointDef::Link(cfg) => handlers::link(ctx, cfg).await,
        EndpointDef::Custom(_) => Err(Halt::internal("custom route reached the built-in dispatch")),
    }?;
    if let Some((cache, store, key)) = cached {
        if crate::cache::storable(&outcome.response) {
            let tags = match (&route.info, cache.tagged) {
                (Some(info), true) => route.endpoint.tables_read(info),
                _ => Vec::new(),
            };
            store
                .set(key, outcome.response.clone(), cache.ttl, tags)
                .await;
        }
        outcome.response = mark(outcome.response, cache, "Missed");
    }
    if let Some(cache) = bypass {
        outcome.response = mark(outcome.response, cache, "Bypass");
    }
    Ok(outcome)
}

fn mark(response: Response, cache: &crate::cache::Cache, state: &str) -> Response {
    if cache.header { response.header(crate::cache::CACHE_HEADER, state) } else { response }
}

fn panic_message(panic: &Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = panic.downcast_ref::<&str>() {
        s.to_string()
    } else if let Some(s) = panic.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic payload".to_string()
    }
}
