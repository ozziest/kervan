//! The handlers of an auth's routes. Each is a plain async function; `--explain` names it
//! (`kervan::auth::login` ...).

mod account;
mod keys;
mod sign_in;

use std::sync::Arc;

use serde_json::{Map, Value};

use super::resource::{RouteKind, RouteSpec};
use super::{AuthRuntime, Authenticated, Issued};
use crate::context::RequestCtx;
use crate::error::{ApiError, Halt};
use crate::hooks::BoxFuture;
use crate::http::{Request, Response};
use crate::i18n::Message;
use crate::record::Record;
use crate::route::RouteHandler;

/// The custom route handler of one auth route.
pub(crate) struct AuthHandler<S> {
    pub auth: Arc<AuthRuntime>,
    pub spec: Arc<RouteSpec<S>>,
}

impl<S: Send + Sync + 'static> RouteHandler<S> for AuthHandler<S> {
    fn call(&self, ctx: RequestCtx<S>) -> BoxFuture<Result<Response, Halt>> {
        let (auth, spec) = (Arc::clone(&self.auth), Arc::clone(&self.spec));
        Box::pin(async move {
            for limit in &spec.rate_limits {
                limit.check(&ctx.req).await?;
            }
            match spec.kind {
                RouteKind::Login => sign_in::login(ctx, &auth, &spec).await,
                RouteKind::Refresh => sign_in::refresh(ctx, &auth, &spec).await,
                RouteKind::Logout => sign_in::logout(ctx, &auth).await,
                RouteKind::LogoutEverywhere => sign_in::logout_everywhere(ctx, &auth).await,
                RouteKind::Me => sign_in::me(ctx, &auth, &spec).await,
                RouteKind::Register => sign_in::register(ctx, &auth, &spec).await,
                RouteKind::PasswordForgot => account::password_forgot(ctx, &auth, &spec).await,
                RouteKind::PasswordReset => account::password_reset(ctx, &auth, &spec).await,
                RouteKind::PasswordChange => account::password_change(ctx, &auth, &spec).await,
                RouteKind::SendVerification => account::send_verification(ctx, &auth, &spec).await,
                RouteKind::VerifyEmail => account::verify_email(ctx, &auth).await,
                RouteKind::Sessions => keys::sessions(ctx, &auth).await,
                RouteKind::EndSession => keys::end_session(ctx, &auth).await,
                RouteKind::CreateKey => keys::create_key(ctx, &auth).await,
                RouteKind::Keys => keys::keys(ctx, &auth).await,
                RouteKind::DeleteKey => keys::delete_key(ctx, &auth).await,
            }
        })
    }

    fn name(&self) -> &'static str {
        self.spec.kind.handler_name()
    }
}

/// `400 validation` with these field messages.
fn invalid(errors: Vec<(String, Vec<Message>)>) -> Halt {
    ApiError::validation(errors).into()
}

fn field_message(code: &'static str, field: &str) -> Message {
    Message::new(code).with("field", field.to_string())
}

/// A string field of the body: `Ok(None)` when missing or `null`; a non-string is a type error.
fn body_text<'a>(req: &'a Request, field: &str) -> Result<Option<&'a str>, Halt> {
    match req.body() {
        Value::Object(map) => match map.get(field) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.as_str())),
            Some(_) => Err(invalid(vec![(field.to_string(), vec![field_message("string", field)])])),
        },
        Value::Null => Ok(None),
        _ => Err(ApiError::bad_request("body.not_object", "The request body must be a JSON object.").into()),
    }
}

/// String fields that must all be there: every missing one is reported at once.
fn required_texts<'a>(req: &'a Request, fields: &[&str]) -> Result<Vec<&'a str>, Halt> {
    let mut found = Vec::new();
    let mut errors = Vec::new();
    for field in fields {
        match body_text(req, field)? {
            Some(text) if !text.is_empty() => found.push(text),
            _ => errors.push((field.to_string(), vec![field_message("required", field)])),
        }
    }
    if errors.is_empty() { Ok(found) } else { Err(invalid(errors)) }
}

/// The `password` field against the route's rules; the messages, if any.
fn password_problems<S: Send + Sync + 'static>(req: &Request, spec: &RouteSpec<S>) -> Vec<Message> {
    let value = req.body().get("password");
    let mut record = Record::new();
    if let Some(confirmation) = req.body().get("password_confirmation") {
        record.set_extra("password_confirmation", confirmation.clone());
    }
    spec.password_rules()
        .iter()
        .filter_map(|rule| rule.run("password", value, &record).err())
        .collect()
}

/// The caller, recognized by this auth's own guard, or `401`.
async fn own_caller<S>(ctx: &RequestCtx<S>, auth: &AuthRuntime) -> Result<Authenticated, Halt> {
    auth.recognize(&ctx.db, &ctx.req)
        .await?
        .ok_or_else(|| super::unauthorized(&auth.guard).into())
}

/// The caller a middleware stored (API key routes are reached with another auth's sign-in).
fn stored_caller(req: &Request) -> Result<Authenticated, Halt> {
    Authenticated::from_request(req).cloned()
}

/// The JSON response of a sign-in, with its cookies.
fn issued(status: axum::http::StatusCode, issued: Issued, extra: Map<String, Value>) -> Response {
    let mut body = issued.body;
    body.extend(extra);
    let mut response = Response::json(status, Value::Object(body));
    for cookie in issued.cookies {
        response = response.header("set-cookie", cookie);
    }
    response.header("cache-control", "no-store")
}

/// `204` that clears the guard's cookies.
fn signed_out(auth: &AuthRuntime) -> Response {
    let mut response = Response::no_content();
    for cookie in auth.clear_cookies() {
        response = response.header("set-cookie", cookie);
    }
    response
}
