//! The `users` table: who signs up, what a list shows, and when a user may be deleted.

use std::sync::{Arc, LazyLock};

use axum::Json;
use axum::body::Bytes;
use axum::extract::Path;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use sea_query::{Order, SelectStatement};
use serde_json::{Value, json};

use crate::app::{AppState, State};
use crate::kit::db::{Conn, col, select_all};
use crate::kit::error::{ApiError, ApiResult};
use crate::kit::openapi::{Api, RouteDoc, body, page, record};
use crate::kit::query::{ListRules, Relation};
use crate::kit::request::Req;
use crate::kit::resource::{ListOptions, find_or_404, list_page, parse_id, show_item};
use crate::kit::validation::{Rule::*, Rules, json_body, now, pick, validate};
use crate::kit::views::{Include, View};
use crate::middlewares::{is_admin, require_admin};
use crate::schema::{POSTS, USERS};
use crate::shared::{PAGINATE_DEFAULTS, PUBLIC_USER, public_user_fields};

/// The fields a request may set after sign-up. The email is set once, at sign-up.
const FIELDS: &[&str] = &["name", "age"];
const SIGN_UP_FIELDS: &[&str] = &["name", "age", "email"];

fn rules() -> Rules {
    vec![("name", vec![Required, Min(2), Max(50)]), ("age", vec![Integer, Between(13, 130)])]
}

fn sign_up_rules() -> Rules {
    let mut rules = rules();
    rules.push(("email", vec![Required, Email, Max(255)]));
    rules
}

/// `users.id ← posts.user_id`: `?with=posts`.
static POSTS_OF: Relation = Relation { name: "posts", local: "id", table: &POSTS, remote: "user_id", many: true };

/// `?with=posts`: the user's newest 10 posts without their body. Drafts only for admins.
static SHOW: LazyLock<ListRules> = LazyLock::new(|| ListRules {
    includes: vec![Include {
        relation: &POSTS_OF,
        view: View { hide: &["body"], map: None },
        fields: &[],
        order_by: vec![("created_at", Order::Desc)],
        limit: Some(10),
        soft_delete: Some("deleted_at"),
        before_query: Some(drafts_for_admins_only),
    }],
    ..Default::default()
});

static LIST: LazyLock<ListRules> =
    LazyLock::new(|| ListRules { per_page: Some(PAGINATE_DEFAULTS), ..Default::default() });

const TAG: &str = "users";

pub fn users(api: &mut Api<Arc<AppState>>) {
    let user = || Some(record(&USERS, &[], json!({})));
    let doc = |summary, ok| RouteDoc { summary, tag: TAG, ok, ..Default::default() };
    api.add(
        "post",
        "/users",
        sign_up,
        RouteDoc {
            body: Some(body(&USERS, SIGN_UP_FIELDS, &sign_up_rules(), false, false)),
            errors: &[429],
            ..doc("Sign up", (201, user()))
        },
    );
    let public = record(&USERS, &["email"], public_user_fields());
    api.add("get", "/users", list, RouteDoc { list: Some(&LIST), ..doc("List users", (200, Some(page(public)))) });
    let with_posts =
        record(&USERS, &[], json!({ "posts": { "type": "array", "items": record(&POSTS, &["body"], json!({})) } }));
    let item = |summary, ok| RouteDoc { params: &["id"], errors: &[404], ..doc(summary, ok) };
    api.add("get", "/users/{id}", show, RouteDoc { with: &["posts"], ..item("Show a user", (200, Some(with_posts))) });
    let write_body = |patch| Some(body(&USERS, FIELDS, &rules(), false, patch));
    api.add(
        "put",
        "/users/{id}",
        put_user,
        RouteDoc { body: write_body(false), ..item("Replace a user", (200, user())) },
    );
    api.add(
        "patch",
        "/users/{id}",
        patch_user,
        RouteDoc { body: write_body(true), ..item("Change a user", (200, user())) },
    );
    api.add("delete", "/users/{id}", delete, RouteDoc { admin: true, ..item("Delete a user", (204, None)) });
}

/// POST /users: sign up. 20 per client IP a minute.
async fn sign_up(state: State, req: Req, body: Bytes) -> ApiResult<Response> {
    let body = json_body(&body)?;
    state.signup_limit.check(&req)?;
    let mut form = pick(&body, SIGN_UP_FIELDS, req.lang, false)?;
    validate(&USERS, &sign_up_rules(), &form, &form, req.lang)?;
    let at = now();
    form.insert("created_at".into(), at.clone().into());
    form.insert("updated_at".into(), at.into());
    // `Ada@Example.COM` → `ada@example.com`.
    let email = form["email"].as_str().unwrap_or_default().to_lowercase();
    form.insert("email".into(), email.clone().into());
    let mut tx = state.db.begin().await?;
    email_must_be_unique(&mut tx.conn(), &email).await?;
    let user = tx.conn().insert(&USERS, &form).await?;
    tx.commit().await?;
    // Mail cannot be undone, so it runs only after the user row is committed.
    state.mailer.send_welcome(&email).await;
    Ok((StatusCode::CREATED, Json(user)).into_response())
}

/// GET /users: lists do not show emails.
async fn list(state: State, req: Req) -> ApiResult<Json<Value>> {
    Ok(Json(
        list_page(state.db.conn(), &req, ListOptions { view: PUBLIC_USER, ..ListOptions::new(&USERS, &LIST) }).await?,
    ))
}

/// GET /users/{id}, and ?with=posts.
async fn show(state: State, mut req: Req, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    req.admin = is_admin(&req, &state);
    let user = find_or_404(&mut state.db.conn(), &USERS, parse_id(&id)?, None, &|_| {}).await?;
    Ok(Json(show_item(state.db.conn(), &req, user, &USERS, &SHOW).await?))
}

async fn put_user(state: State, req: Req, Path(id): Path<String>, body: Bytes) -> ApiResult<Json<Value>> {
    write(state, req, id, body, false).await
}

async fn patch_user(state: State, req: Req, Path(id): Path<String>, body: Bytes) -> ApiResult<Json<Value>> {
    write(state, req, id, body, true).await
}

/// PUT and PATCH /users/{id}. PATCH rules see the stored row with the sent fields on top.
async fn write(state: State, req: Req, id: String, body: Bytes, patch: bool) -> ApiResult<Json<Value>> {
    let body = json_body(&body)?;
    let mut conn = state.db.conn();
    let user = find_or_404(&mut conn, &USERS, parse_id(&id)?, None, &|_| {}).await?;
    let mut form = pick(&body, FIELDS, req.lang, false)?;
    let mut subject = if patch { user.clone() } else { Default::default() };
    subject.extend(form.clone());
    validate(&USERS, &rules(), &form, &subject, req.lang)?;
    form.insert("updated_at".into(), now().into());
    Ok(Json(Value::Object(
        conn.update(&USERS, user["id"].as_i64().unwrap_or_default(), &form)
            .await?,
    )))
}

/// DELETE /users/{id}: admins only, and never a user who still has posts.
async fn delete(state: State, req: Req, Path(id): Path<String>) -> ApiResult<StatusCode> {
    require_admin(&req, &state)?;
    let mut tx = state.db.begin().await?;
    let user = find_or_404(&mut tx.conn(), &USERS, parse_id(&id)?, None, &|_| {}).await?;
    let id = user["id"].as_i64().unwrap_or_default();
    refuse_if_user_has_posts(&mut tx.conn(), id).await?;
    tx.conn().delete(&USERS, id).await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn email_must_be_unique(conn: &mut Conn<'_>, email: &str) -> ApiResult<()> {
    let mut query = select_all(&USERS);
    query.and_where(col("users", "email").eq(email));
    match conn.first(&USERS, &query).await? {
        Some(_) => Err(ApiError::bad_request("The email is already in use.")),
        None => Ok(()),
    }
}

/// Visitors see published posts only.
fn drafts_for_admins_only(query: &mut SelectStatement, req: &Req) {
    if !req.admin {
        query.and_where(col("posts", "published").eq(true));
    }
}

/// Counts soft-deleted posts too: their rows still reference the user.
async fn refuse_if_user_has_posts(conn: &mut Conn<'_>, id: i64) -> ApiResult<()> {
    let mut query = select_all(&POSTS);
    query.and_where(col("posts", "user_id").eq(id));
    let count = conn.count(&query).await?;
    if count > 0 {
        return Err(ApiError::new(StatusCode::CONFLICT, format!("The user still has {count} post(s).")));
    }
    Ok(())
}
