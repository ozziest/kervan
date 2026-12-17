//! login, refresh, logout, logout_everywhere, me, register.

use axum::http::StatusCode;
use serde_json::{Map, Value};

use super::{RouteSpec, field_message, invalid, issued, own_caller, password_problems, required_texts, signed_out};
use crate::auth::context::{AuthCtx, RegisterCtx};
use crate::auth::store::{Kind, same_id};
use crate::auth::{AuthRuntime, password, token};
use crate::context::RequestCtx;
use crate::error::{ApiError, Halt};
use crate::http::Response;
use crate::record::Record;

fn wrong_credentials() -> Halt {
    ApiError::unauthorized("auth.invalid_credentials", "The login or password is wrong.").into()
}

/// `POST /{auth}/login`. The same `401 auth.invalid_credentials`, after the same work, whether
/// the login is unknown or the password is wrong.
pub(super) async fn login<S: Send + Sync + 'static>(
    ctx: RequestCtx<S>,
    auth: &AuthRuntime,
    spec: &RouteSpec<S>,
) -> Result<Response, Halt> {
    let users = auth.users()?;
    let texts = required_texts(&ctx.req, &[users.login.name, "password"])?;
    let (login, given) = (texts[0], texts[1]);
    let user = users.by_login(&ctx.db, login).await?;
    let stored = user
        .as_ref()
        .and_then(|u| u.opt_str(users.password).ok().flatten())
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let (user, stored) = match (user, stored) {
        (Some(user), Some(stored)) => (user, stored),
        _ => {
            password::verify_dummy(given).await?;
            return Err(wrong_credentials());
        }
    };
    if !password::verify(given, &stored).await? {
        return Err(wrong_credentials());
    }
    if spec.require_verified
        && let Some(column) = users.verified_at
        && user.get(column).is_none_or(Value::is_null)
    {
        return Err(ApiError::forbidden("auth.unverified", "Verify your email address first.").into());
    }
    let user_id = users.id_of(&user)?;
    if password::needs_rehash(&stored) {
        let rehashed = Record::new().with(users.password, password::hash(given).await?);
        ctx.db
            .update(users.table, user_id.clone(), &rehashed)
            .await?;
    }
    let ctx = AuthCtx { req: ctx.req, db: ctx.db, state: ctx.state, user };
    let ctx = spec.before.run(ctx).await?;
    let out = auth.issue(&ctx.db, &ctx.user, &user_id, None, true).await?;
    let ctx = spec.after.run(ctx).await?;
    let _ = ctx;
    Ok(issued(StatusCode::OK, out, Map::new()))
}

/// `error`, clearing the guard's cookies (a refresh cookie that failed is of no use).
fn refresh_refused(auth: &AuthRuntime, mut error: ApiError) -> Halt {
    for cookie in auth.clear_cookies() {
        error = error.header("set-cookie", cookie);
    }
    error.into()
}

/// `POST /{auth}/refresh`.
pub(super) async fn refresh<S: Send + Sync + 'static>(
    ctx: RequestCtx<S>,
    auth: &AuthRuntime,
    spec: &RouteSpec<S>,
) -> Result<Response, Halt> {
    let users = auth.users()?;
    let refresh = auth
        .guard
        .refresh
        .clone()
        .ok_or_else(|| Halt::internal("refresh() on a guard without .refresh(..)"))?;
    let invalid =
        || refresh_refused(auth, ApiError::unauthorized("auth.refresh_invalid", "The refresh token is not valid."));
    let raw = auth
        .refresh_token(&ctx.req, &refresh)?
        .ok_or_else(invalid)?;
    if !token::plausible(&raw) {
        return Err(invalid());
    }
    let hash = token::digest(&raw);
    let store = auth.guard.store_ref()?;
    let entry = store
        .find(&ctx.db, Kind::Refresh, &hash)
        .await?
        .ok_or_else(invalid)?;
    if refresh.rotating && (entry.used_at.is_some() || !store.consume(&ctx.db, Kind::Refresh, &hash).await?) {
        // A used refresh token came back: someone kept a copy. End the whole sign-in, outside the
        // request's transaction (this request answers 401 and rolls back).
        store
            .delete_family(&ctx.db.detached(), &entry.family)
            .await?;
        tracing::warn!(target: "kervan", auth = auth.name, "a used refresh token came back; the sign-in was ended");
        return Err(refresh_refused(
            auth,
            ApiError::unauthorized("auth.refresh_reused", "The refresh token was already used. Sign in again."),
        ));
    }
    let Some(user) = users.by_id(&ctx.db, &entry.user_id).await? else {
        store
            .delete_family(&ctx.db.detached(), &entry.family)
            .await?;
        return Err(invalid());
    };
    let user_id = users.id_of(&user)?;
    let ctx = AuthCtx { req: ctx.req, db: ctx.db, state: ctx.state, user };
    let ctx = spec.before.run(ctx).await?;
    let out = auth
        .issue(&ctx.db, &ctx.user, &user_id, Some(entry.family), refresh.rotating)
        .await?;
    Ok(issued(StatusCode::OK, out, Map::new()))
}

/// `POST /{auth}/logout`: ends the sign-in of the refresh token if one was sent, else the
/// caller's.
pub(super) async fn logout<S: Send + Sync + 'static>(ctx: RequestCtx<S>, auth: &AuthRuntime) -> Result<Response, Halt> {
    let store = auth.guard.store_ref()?;
    if let Some(refresh) = &auth.guard.refresh
        && let Some(raw) = auth.refresh_token(&ctx.req, refresh)?
        && token::plausible(&raw)
        && let Some(entry) = store
            .find(&ctx.db, Kind::Refresh, &token::digest(&raw))
            .await?
    {
        store.delete_family(&ctx.db, &entry.family).await?;
        return Ok(signed_out(auth));
    }
    let caller = own_caller(&ctx, auth).await?;
    if let Some(family) = &caller.session {
        store.delete_family(&ctx.db, family).await?;
    }
    Ok(signed_out(auth))
}

/// `POST /{auth}/logout-all`.
pub(super) async fn logout_everywhere<S: Send + Sync + 'static>(
    ctx: RequestCtx<S>,
    auth: &AuthRuntime,
) -> Result<Response, Halt> {
    let caller = own_caller(&ctx, auth).await?;
    auth.guard
        .store_ref()?
        .delete_user(&ctx.db, &caller.user_id, &[Kind::Session, Kind::Access, Kind::Refresh])
        .await?;
    Ok(signed_out(auth))
}

/// `GET /{auth}/me`.
pub(super) async fn me<S: Send + Sync + 'static>(
    ctx: RequestCtx<S>,
    auth: &AuthRuntime,
    spec: &RouteSpec<S>,
) -> Result<Response, Halt> {
    let users = auth.users()?;
    let caller = own_caller(&ctx, auth).await?;
    let user = users
        .by_id(&ctx.db, &caller.user_id)
        .await?
        .ok_or_else(|| super::super::unauthorized(&auth.guard))?;
    let user = users.public(user);
    let shown = match &spec.view {
        Some(view) => {
            crate::view::Presenter { view: Some(view.clone()), ..Default::default() }.apply(user, &ctx.req, None)?
        }
        None => user,
    };
    // The view may have added it back through a map.
    let shown = users.public(shown);
    Ok(Response::ok(shown.into_json()).header("cache-control", "no-store"))
}

/// `POST /{auth}/register`: writes the user and signs them in.
pub(super) async fn register<S: Send + Sync + 'static>(
    ctx: RequestCtx<S>,
    auth: &AuthRuntime,
    spec: &RouteSpec<S>,
) -> Result<Response, Halt> {
    let users = auth.users()?;
    let login_field = users.login.name;
    let mut form = crate::form::pick(&ctx.req, &spec.form)?;
    let mut errors: Vec<(String, Vec<crate::i18n::Message>)> = Vec::new();
    match super::body_text(&ctx.req, login_field)? {
        Some(login) if !login.is_empty() => form.set(users.login, login),
        _ => errors.push((login_field.to_string(), vec![field_message("required", login_field)])),
    }
    if let Err(halt) = crate::form::validate(users.table, spec.form.rules(), &form, &ctx.req) {
        match halt {
            Halt::Api(error) if error.code == "validation" => {
                for (field, messages) in error.errors {
                    match errors.iter_mut().find(|(f, _)| *f == field) {
                        Some((_, existing)) => existing.extend(messages),
                        None => errors.push((field, messages)),
                    }
                }
            }
            other => return Err(other),
        }
    }
    let problems = password_problems(&ctx.req, spec);
    if !problems.is_empty() {
        errors.push(("password".to_string(), problems));
    }
    if errors.is_empty()
        && let Some(login) = form.get(users.login).and_then(Value::as_str)
        && users.by_login(&ctx.db, login).await?.is_some()
    {
        errors.push((login_field.to_string(), vec![field_message("taken", login_field)]));
    }
    if !errors.is_empty() {
        return Err(invalid(errors));
    }
    let given = super::body_text(&ctx.req, "password")?.unwrap_or_default();
    form.set(users.password, password::hash(given).await?);
    crate::form::stamp(&mut form, &spec.timestamps);
    let ctx = RegisterCtx { req: ctx.req, db: ctx.db, state: ctx.state, form };
    let ctx = spec.before_register.run(ctx).await?;
    let user = ctx.db.insert(users.table, &ctx.form).await?;
    let user_id = users.id_of(&user)?;
    let ctx = AuthCtx { req: ctx.req, db: ctx.db, state: ctx.state, user };
    let ctx = spec.after.run(ctx).await?;
    let out = auth.issue(&ctx.db, &ctx.user, &user_id, None, true).await?;
    let mut extra = Map::new();
    extra.insert("user_id".into(), user_id);
    Ok(issued(StatusCode::CREATED, out, extra))
}

/// True when the stored entry belongs to the caller.
pub(super) fn owns(entry_user: &Value, caller: &Value) -> bool {
    same_id(entry_user, caller)
}
