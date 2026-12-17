//! The OpenAPI document of each auth route, made from the route's settings.

use serde_json::{Value, json};

use super::AuthRuntime;
use super::resource::{RouteKind, RouteSpec};
use crate::documentation::{RouteDocument, Shape};
use crate::view::View;

fn object(properties: Value, required: &[&str]) -> Shape {
    Shape::json(json!({ "type": "object", "properties": properties, "required": required }))
}

fn text() -> Value {
    json!({ "type": "string" })
}

/// The body of a sign-in, refresh or sign-up answer.
fn credentials(auth: &AuthRuntime, user_id: bool) -> Shape {
    let mut properties = serde_json::Map::new();
    let mut required = Vec::new();
    if !matches!(auth.guard.carrier, super::guard::Carrier::SessionCookie { .. }) {
        properties.insert("token_type".into(), json!({ "type": "string", "const": "Bearer" }));
        properties.insert("access_token".into(), text());
        required.extend(["token_type", "access_token"]);
    }
    if auth.guard.ttl.is_some() {
        properties.insert("expires_in".into(), json!({ "type": "integer", "description": "Seconds." }));
        required.push("expires_in");
    }
    if let Some(refresh) = &auth.guard.refresh {
        if refresh.cookie.is_none() {
            properties.insert("refresh_token".into(), text());
            required.push("refresh_token");
        }
        properties.insert("refresh_expires_in".into(), json!({ "type": "integer", "description": "Seconds." }));
        required.push("refresh_expires_in");
    }
    if user_id {
        properties.insert("user_id".into(), json!({}));
        required.push("user_id");
    }
    Shape::json(json!({ "type": "object", "properties": properties, "required": required }))
}

fn cookie_note(auth: &AuthRuntime) -> Option<String> {
    let mut notes = Vec::new();
    if let super::guard::Carrier::SessionCookie { name } = &auth.guard.carrier {
        notes.push(format!("The session is set in the `{name}` cookie (HttpOnly)."));
    }
    if let Some(name) = auth.guard.refresh.as_ref().and_then(|r| r.cookie) {
        notes.push(format!("The refresh token travels in the `{name}` cookie (HttpOnly, path `{}`).", auth.base));
    }
    (!notes.is_empty()).then(|| notes.join(" "))
}

fn password_body(extra: &[(&str, Value)], required: &[&str]) -> Shape {
    let mut properties = serde_json::Map::new();
    for (name, schema) in extra {
        properties.insert((*name).into(), schema.clone());
    }
    properties.insert("password".into(), text());
    let mut all: Vec<&str> = required.to_vec();
    all.push("password");
    object(Value::Object(properties), &all)
}

fn id_list(item: Value) -> Shape {
    Shape::json(
        json!({ "type": "object", "properties": { "data": { "type": "array", "items": item } }, "required": ["data"] }),
    )
}

pub(super) fn route<S: Send + Sync + 'static>(auth: &AuthRuntime, spec: &RouteSpec<S>) -> RouteDocument {
    let login = auth.users.map(|u| u.login.name).unwrap_or("login");
    let invalid = || Shape::validation_errors();
    let mut doc = match spec.kind {
        RouteKind::Login => {
            let mut doc = RouteDocument::new("Sign in")
                .body(object(json!({ login: text(), "password": text() }), &[login, "password"]))
                .response(200, "Signed in.", credentials(auth, false))
                .response(400, "A field is missing.", invalid())
                .response(401, "The login or password is wrong (`auth.invalid_credentials`).", Shape::error());
            if spec.require_verified {
                doc = doc.response(403, "The email address is not verified (`auth.unverified`).", Shape::error());
            }
            doc
        }
        RouteKind::Refresh => {
            let body = match auth.guard.refresh.as_ref().and_then(|r| r.cookie) {
                Some(_) => None,
                None => Some(object(json!({ "refresh_token": text() }), &["refresh_token"])),
            };
            let mut doc = RouteDocument::new("Trade a refresh token for a new access token")
                .response(200, "New tokens.", credentials(auth, false))
                .response(
                    401,
                    "The refresh token is unknown or expired (`auth.refresh_invalid`), or was used before (`auth.refresh_reused`).",
                    Shape::error(),
                );
            if let Some(body) = body {
                doc = doc.body(body);
            }
            doc
        }
        RouteKind::Logout => RouteDocument::new("Sign out")
            .response(204, "Signed out.", Shape::empty())
            .response(401, "Not signed in.", Shape::error()),
        RouteKind::LogoutEverywhere => RouteDocument::new("Sign out everywhere")
            .response(204, "Every sign-in of the user ended.", Shape::empty())
            .response(401, "Not signed in.", Shape::error()),
        RouteKind::Me => {
            let view = match (&spec.view, auth.users) {
                (Some(view), Some(users)) => with_secret(view.clone(), users.password),
                (None, Some(users)) => with_secret(View::new(users.table), users.password),
                (Some(view), None) => view.clone(),
                (None, None) => return RouteDocument::new("The signed-in user"),
            };
            RouteDocument::new("The signed-in user")
                .response(200, "The user.", Shape::view(view))
                .response(401, "Not signed in.", Shape::error())
        }
        RouteKind::Register => {
            let mut properties = serde_json::Map::new();
            if let Some(users) = auth.users {
                for column in spec.form.fillable_columns() {
                    properties.insert(column.name.into(), json!({}));
                }
                properties.insert(users.login.name.into(), text());
            }
            properties.insert("password".into(), text());
            RouteDocument::new("Sign up")
                .body(object(Value::Object(properties), &[login, "password"]))
                .response(201, "Signed up and signed in.", credentials(auth, true))
                .response(400, "Invalid fields, or the login is taken (`taken`).", invalid())
        }
        RouteKind::PasswordForgot => RouteDocument::new("Mail a password reset token")
            .body(object(json!({ login: text() }), &[login]))
            .response(204, "Sent when the login exists; the answer is the same either way.", Shape::empty())
            .response(400, "The field is missing.", invalid()),
        RouteKind::PasswordReset => RouteDocument::new("Set a new password with a reset token")
            .body(password_body(&[("token", text())], &["token"]))
            .response(204, "The password is set; every sign-in of the user ended.", Shape::empty())
            .response(400, "Invalid fields, or the token is not valid (`auth.token_invalid`).", Shape::error()),
        RouteKind::PasswordChange => RouteDocument::new("Change the signed-in user's password")
            .body(password_body(&[("current_password", text())], &["current_password"]))
            .response(204, "Changed; the user's other sign-ins ended.", Shape::empty())
            .response(400, "Invalid fields, or the current password is wrong.", invalid())
            .response(401, "Not signed in.", Shape::error()),
        RouteKind::SendVerification => RouteDocument::new("Mail an email verification token")
            .response(204, "Sent (nothing when the address is already verified).", Shape::empty())
            .response(401, "Not signed in.", Shape::error()),
        RouteKind::VerifyEmail => RouteDocument::new("Verify the email address with a token")
            .body(object(json!({ "token": text() }), &["token"]))
            .response(204, "Verified.", Shape::empty())
            .response(400, "The token is not valid (`auth.token_invalid`).", Shape::error()),
        RouteKind::Sessions => RouteDocument::new("The signed-in user's sign-ins")
            .response(
                200,
                "Each sign-in.",
                id_list(json!({
                    "type": "object",
                    "properties": {
                        "id": text(),
                        "created_at": { "type": "string", "format": "date-time" },
                        "expires_at": { "type": ["string", "null"], "format": "date-time" },
                        "current": { "type": "boolean" },
                    },
                    "required": ["id", "created_at", "expires_at", "current"],
                })),
            )
            .response(401, "Not signed in.", Shape::error()),
        RouteKind::EndSession => RouteDocument::new("End one sign-in")
            .response(204, "Ended.", Shape::empty())
            .response(401, "Not signed in.", Shape::error())
            .response(404, "No such sign-in of this user.", Shape::error()),
        RouteKind::CreateKey => RouteDocument::new("Create an API key")
            .body(Shape::json(
                json!({ "type": "object", "properties": { "label": { "type": "string", "maxLength": 100 } } }),
            ))
            .response(
                201,
                "The key. It is shown only here.",
                object(
                    json!({
                        "id": text(),
                        "key": text(),
                        "label": { "type": ["string", "null"] },
                        "created_at": { "type": "string", "format": "date-time" },
                        "expires_at": { "type": ["string", "null"], "format": "date-time" },
                    }),
                    &["id", "key", "label", "created_at", "expires_at"],
                ),
            )
            .response(401, "Not signed in.", Shape::error()),
        RouteKind::Keys => RouteDocument::new("The signed-in user's API keys")
            .response(
                200,
                "Each key (never the key itself).",
                id_list(json!({
                    "type": "object",
                    "properties": {
                        "id": text(),
                        "label": { "type": ["string", "null"] },
                        "created_at": { "type": "string", "format": "date-time" },
                        "expires_at": { "type": ["string", "null"], "format": "date-time" },
                    },
                    "required": ["id", "label", "created_at", "expires_at"],
                })),
            )
            .response(401, "Not signed in.", Shape::error()),
        RouteKind::DeleteKey => RouteDocument::new("Delete an API key")
            .response(204, "Deleted.", Shape::empty())
            .response(401, "Not signed in.", Shape::error())
            .response(404, "No such key of this user.", Shape::error()),
    };
    if let Some(note) = cookie_note(auth)
        && matches!(spec.kind, RouteKind::Login | RouteKind::Refresh | RouteKind::Register | RouteKind::Logout)
    {
        doc = doc.description(note);
    }
    if !spec.rate_limits.is_empty() {
        doc = doc.response(429, "Too many requests: wait `Retry-After` seconds.", Shape::error());
    }
    doc
}

/// The view with the password column as a secret: not sent, not in the schema's name.
fn with_secret(mut view: View, password: crate::schema::Column) -> View {
    view.secrets.push(password);
    view
}
