//! password_forgot, password_reset, password_change, send_verification_email, verify_email.

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use super::{RouteSpec, field_message, invalid, own_caller, password_problems, required_texts};
use crate::auth::context::TokenMail;
use crate::auth::store::{Entry, Kind};
use crate::auth::{AuthRuntime, password, token};
use crate::context::RequestCtx;
use crate::error::{ApiError, Halt};
use crate::hooks::event;
use crate::http::Response;
use crate::record::Record;
use crate::value::{format_timestamp, now};

fn token_invalid() -> Halt {
    ApiError::bad_request("auth.token_invalid", "The token is not valid or has expired.").into()
}

/// A one-use token for `user`, stored, then handed to the route's sender on its own task.
#[allow(clippy::too_many_arguments)]
async fn mail_token<S: Send + Sync + 'static>(
    ctx: &RequestCtx<S>,
    auth: &AuthRuntime,
    spec: &RouteSpec<S>,
    user: Record,
    user_id: Value,
    kind: Kind,
    prefix: &str,
    default_ttl: Duration,
) -> Result<(), Halt> {
    let sender = spec
        .send
        .as_ref()
        .ok_or_else(|| Halt::internal("a mailing auth route without .send_with(..)"))?;
    let ttl = spec.ttl.unwrap_or(default_ttl);
    let raw = token::generate(prefix)?;
    let family = token::random_id()?;
    let entry = Entry::new(kind, token::digest(&raw), user_id, family, Some(ttl));
    auth.guard.store_ref()?.insert(&ctx.db, &entry).await?;
    let mail =
        TokenMail { req: ctx.req.clone(), state: Arc::clone(&ctx.state), user, token: raw, expires_in: ttl.as_secs() };
    event::spawn(Arc::clone(sender), mail);
    Ok(())
}

/// `POST /{auth}/password/forgot`: `204` whether or not the login exists.
pub(super) async fn password_forgot<S: Send + Sync + 'static>(
    ctx: RequestCtx<S>,
    auth: &AuthRuntime,
    spec: &RouteSpec<S>,
) -> Result<Response, Halt> {
    let users = auth.users()?;
    let login = required_texts(&ctx.req, &[users.login.name])?[0].to_string();
    if let Some(user) = users.by_login(&ctx.db, &login).await? {
        let user_id = users.id_of(&user)?;
        mail_token(&ctx, auth, spec, user, user_id, Kind::Reset, "kvp_", Duration::from_secs(3600)).await?;
    }
    Ok(Response::no_content())
}

/// Stores a new hash of `given` for the user.
async fn set_password<S>(ctx: &RequestCtx<S>, auth: &AuthRuntime, user_id: &Value, given: &str) -> Result<(), Halt> {
    let users = auth.users()?;
    let row = Record::new().with(users.password, password::hash(given).await?);
    ctx.db
        .update(users.table, user_id.clone(), &row)
        .await?
        .ok_or_else(token_invalid)?;
    Ok(())
}

/// `POST /{auth}/password/reset`: a new password; every sign-in of the user ends.
pub(super) async fn password_reset<S: Send + Sync + 'static>(
    ctx: RequestCtx<S>,
    auth: &AuthRuntime,
    spec: &RouteSpec<S>,
) -> Result<Response, Halt> {
    let mut errors = Vec::new();
    let raw = super::body_text(&ctx.req, "token")?
        .unwrap_or_default()
        .to_string();
    if raw.is_empty() {
        errors.push(("token".to_string(), vec![field_message("required", "token")]));
    }
    let problems = password_problems(&ctx.req, spec);
    if !problems.is_empty() {
        errors.push(("password".to_string(), problems));
    }
    if !errors.is_empty() {
        return Err(invalid(errors));
    }
    if !token::plausible(&raw) {
        return Err(token_invalid());
    }
    let store = auth.guard.store_ref()?;
    let hash = token::digest(&raw);
    let entry = store
        .find(&ctx.db, Kind::Reset, &hash)
        .await?
        .ok_or_else(token_invalid)?;
    if !store.consume(&ctx.db, Kind::Reset, &hash).await? {
        return Err(token_invalid());
    }
    let given = super::body_text(&ctx.req, "password")?.unwrap_or_default();
    set_password(&ctx, auth, &entry.user_id, given).await?;
    store
        .delete_user(&ctx.db, &entry.user_id, &[Kind::Session, Kind::Access, Kind::Refresh, Kind::Reset])
        .await?;
    Ok(Response::no_content())
}

/// `POST /{auth}/password/change`: the caller's password; their other sign-ins end.
pub(super) async fn password_change<S: Send + Sync + 'static>(
    ctx: RequestCtx<S>,
    auth: &AuthRuntime,
    spec: &RouteSpec<S>,
) -> Result<Response, Halt> {
    let users = auth.users()?;
    let caller = own_caller(&ctx, auth).await?;
    let mut errors = Vec::new();
    let current = super::body_text(&ctx.req, "current_password")?
        .unwrap_or_default()
        .to_string();
    if current.is_empty() {
        errors.push(("current_password".to_string(), vec![field_message("required", "current_password")]));
    }
    let problems = password_problems(&ctx.req, spec);
    if !problems.is_empty() {
        errors.push(("password".to_string(), problems));
    }
    if !errors.is_empty() {
        return Err(invalid(errors));
    }
    let user = users
        .by_id(&ctx.db, &caller.user_id)
        .await?
        .ok_or_else(|| crate::auth::unauthorized(&auth.guard))?;
    let stored = user
        .opt_str(users.password)?
        .unwrap_or_default()
        .to_string();
    let matches = if stored.is_empty() {
        password::verify_dummy(&current).await?
    } else {
        password::verify(&current, &stored).await?
    };
    if !matches {
        return Err(invalid(vec![(
            "current_password".to_string(),
            vec![field_message("current_password", "current_password")],
        )]));
    }
    let given = super::body_text(&ctx.req, "password")?.unwrap_or_default();
    set_password(&ctx, auth, &caller.user_id, given).await?;
    let store = auth.guard.store_ref()?;
    let others = store
        .list_user(&ctx.db, &caller.user_id, &[Kind::Session, Kind::Access, Kind::Refresh])
        .await?;
    for entry in others {
        if caller.session.as_deref() != Some(entry.family.as_str()) {
            store.delete_family(&ctx.db, &entry.family).await?;
        }
    }
    Ok(Response::no_content())
}

/// `POST /{auth}/email/send`: mails the caller a verification token (nothing when already verified).
pub(super) async fn send_verification<S: Send + Sync + 'static>(
    ctx: RequestCtx<S>,
    auth: &AuthRuntime,
    spec: &RouteSpec<S>,
) -> Result<Response, Halt> {
    let users = auth.users()?;
    let column = users
        .verified_at
        .ok_or_else(|| Halt::internal("send_verification_email() without AuthUsers::verified_at"))?;
    let caller = own_caller(&ctx, auth).await?;
    let user = users
        .by_id(&ctx.db, &caller.user_id)
        .await?
        .ok_or_else(|| crate::auth::unauthorized(&auth.guard))?;
    if user.get(column).is_some_and(|v| !v.is_null()) {
        return Ok(Response::no_content());
    }
    let user_id = users.id_of(&user)?;
    mail_token(&ctx, auth, spec, user, user_id, Kind::Verify, "kve_", Duration::from_secs(24 * 3600)).await?;
    Ok(Response::no_content())
}

/// `POST /{auth}/email/verify`.
pub(super) async fn verify_email<S: Send + Sync + 'static>(
    ctx: RequestCtx<S>,
    auth: &AuthRuntime,
) -> Result<Response, Halt> {
    let users = auth.users()?;
    let column = users
        .verified_at
        .ok_or_else(|| Halt::internal("verify_email() without AuthUsers::verified_at"))?;
    let raw = required_texts(&ctx.req, &["token"])?[0].to_string();
    if !token::plausible(&raw) {
        return Err(token_invalid());
    }
    let store = auth.guard.store_ref()?;
    let hash = token::digest(&raw);
    let entry = store
        .find(&ctx.db, Kind::Verify, &hash)
        .await?
        .ok_or_else(token_invalid)?;
    if !store.consume(&ctx.db, Kind::Verify, &hash).await? {
        return Err(token_invalid());
    }
    let row = Record::new().with(column, format_timestamp(&now()));
    ctx.db
        .update(users.table, entry.user_id.clone(), &row)
        .await?
        .ok_or_else(token_invalid)?;
    Ok(Response::no_content())
}
