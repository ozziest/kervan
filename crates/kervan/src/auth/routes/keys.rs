//! sessions, end_session, create_key, keys, delete_key.

use serde_json::{Value, json};

use super::sign_in::owns;
use super::{field_message, invalid, own_caller, stored_caller};
use crate::auth::store::{Entry, Kind};
use crate::auth::{AuthRuntime, token};
use crate::context::RequestCtx;
use crate::error::{ApiError, Halt};
use crate::http::Response;
use crate::value::format_timestamp;

fn not_found() -> Halt {
    ApiError::not_found("item.not_found", "Not found.").into()
}

/// What a guard's sign-ins are stored as.
fn sign_in_kinds(auth: &AuthRuntime) -> Vec<Kind> {
    let mut kinds = vec![auth.guard.kind()];
    if auth.guard.refresh.is_some() {
        kinds.push(Kind::Refresh);
    }
    kinds
}

/// One sign-in per family: first created, last expiring.
fn families(entries: Vec<Entry>) -> Vec<(String, Entry, Option<chrono::DateTime<chrono::Utc>>)> {
    let mut out: Vec<(String, Entry, Option<chrono::DateTime<chrono::Utc>>)> = Vec::new();
    for entry in entries {
        match out.iter_mut().find(|(family, ..)| *family == entry.family) {
            Some((_, _, expires)) => {
                *expires = match (*expires, entry.expires_at) {
                    (Some(a), Some(b)) => Some(a.max(b)),
                    _ => None,
                }
            }
            None => {
                let expires = entry.expires_at;
                out.push((entry.family.clone(), entry, expires));
            }
        }
    }
    out
}

/// `GET /{auth}/sessions`.
pub(super) async fn sessions<S>(ctx: RequestCtx<S>, auth: &AuthRuntime) -> Result<Response, Halt> {
    let caller = own_caller(&ctx, auth).await?;
    let entries = auth
        .guard
        .store_ref()?
        .list_user(&ctx.db, &caller.user_id, &sign_in_kinds(auth))
        .await?;
    let data: Vec<Value> = families(entries)
        .into_iter()
        .map(|(family, first, expires)| {
            json!({
                "id": family,
                "created_at": format_timestamp(&first.created_at),
                "expires_at": expires.as_ref().map(format_timestamp),
                "current": caller.session.as_deref() == Some(family.as_str()),
            })
        })
        .collect();
    Ok(Response::ok(json!({ "data": data })).header("cache-control", "no-store"))
}

/// The family `id` if it is one of the user's entries of these kinds.
async fn owned_family<S>(
    ctx: &RequestCtx<S>,
    auth: &AuthRuntime,
    user_id: &Value,
    kinds: &[Kind],
) -> Result<String, Halt> {
    let id = ctx.req.param("id").unwrap_or_default().to_string();
    let entries = auth
        .guard
        .store_ref()?
        .list_user(&ctx.db, user_id, kinds)
        .await?;
    entries
        .iter()
        .any(|e| e.family == id && owns(&e.user_id, user_id))
        .then_some(id)
        .ok_or_else(not_found)
}

/// `DELETE /{auth}/sessions/{id}`.
pub(super) async fn end_session<S>(ctx: RequestCtx<S>, auth: &AuthRuntime) -> Result<Response, Halt> {
    let caller = own_caller(&ctx, auth).await?;
    let family = owned_family(&ctx, auth, &caller.user_id, &sign_in_kinds(auth)).await?;
    auth.guard
        .store_ref()?
        .delete_family(&ctx.db, &family)
        .await?;
    Ok(Response::no_content())
}

/// `POST /{auth}/keys`: `{"label": ..}` (optional, at most 100 characters). The key is in this
/// response only.
pub(super) async fn create_key<S>(ctx: RequestCtx<S>, auth: &AuthRuntime) -> Result<Response, Halt> {
    let caller = stored_caller(&ctx.req)?;
    let label = super::body_text(&ctx.req, "label")?
        .map(str::trim)
        .filter(|l| !l.is_empty());
    if label.is_some_and(|l| l.chars().count() > 100) {
        return Err(invalid(vec![("label".to_string(), vec![field_message("max.chars", "label").with("n", 100)])]));
    }
    let crate::auth::guard::Carrier::ApiKey { prefix, .. } = &auth.guard.carrier else {
        return Err(Halt::internal("create_key() on a guard that is not Guard::api_key"));
    };
    let raw = token::generate(prefix)?;
    let mut entry =
        Entry::new(Kind::ApiKey, token::digest(&raw), caller.user_id.clone(), token::random_id()?, auth.guard.ttl);
    entry.label = label.map(str::to_string);
    auth.guard.store_ref()?.insert(&ctx.db, &entry).await?;
    Ok(Response::created(json!({
        "id": entry.family,
        "key": raw,
        "label": entry.label,
        "created_at": format_timestamp(&entry.created_at),
        "expires_at": entry.expires_at.as_ref().map(format_timestamp),
    }))
    .header("cache-control", "no-store"))
}

/// `GET /{auth}/keys`.
pub(super) async fn keys<S>(ctx: RequestCtx<S>, auth: &AuthRuntime) -> Result<Response, Halt> {
    let caller = stored_caller(&ctx.req)?;
    let entries = auth
        .guard
        .store_ref()?
        .list_user(&ctx.db, &caller.user_id, &[Kind::ApiKey])
        .await?;
    let data: Vec<Value> = entries
        .iter()
        .map(|e| {
            json!({
                "id": e.family,
                "label": e.label,
                "created_at": format_timestamp(&e.created_at),
                "expires_at": e.expires_at.as_ref().map(format_timestamp),
            })
        })
        .collect();
    Ok(Response::ok(json!({ "data": data })))
}

/// `DELETE /{auth}/keys/{id}`.
pub(super) async fn delete_key<S>(ctx: RequestCtx<S>, auth: &AuthRuntime) -> Result<Response, Halt> {
    let caller = stored_caller(&ctx.req)?;
    let family = owned_family(&ctx, auth, &caller.user_id, &[Kind::ApiKey]).await?;
    auth.guard
        .store_ref()?
        .delete_family(&ctx.db, &family)
        .await?;
    Ok(Response::no_content())
}
