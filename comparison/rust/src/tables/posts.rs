//! The `posts` table, published twice: `/posts`, and again under its author at
//! `/users/{user_id}/posts`.

use std::sync::{Arc, LazyLock};

use axum::Json;
use axum::body::Bytes;
use axum::extract::Path;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use sea_query::{Alias, Expr, Order, SelectStatement};
use serde_json::{Value, json};

use crate::app::{AppState, State};
use crate::kit::db::col;
use crate::kit::error::{ApiError, ApiResult};
use crate::kit::i18n::Message;
use crate::kit::openapi::{Api, RouteDoc, body, page, record};
use crate::kit::query::{ListRules, Op, Relation, pagination, parse};
use crate::kit::request::Req;
use crate::kit::resource::{ListOptions, find_or_404, list_page, parse_id, show_item};
use crate::kit::search::{SearchQuery, highlight, words};
use crate::kit::validation::{Form, Rule::*, Rules, json_body, now, pick, validate};
use crate::kit::views::{Include, View, load_includes, present};
use crate::middlewares::require_admin;
use crate::schema::{POSTS, USERS};
use crate::search::{POSTS_INDEX, sync_post, unindex_post};
use crate::shared::{PAGINATE_DEFAULTS, PUBLIC_USER, public_user_fields};

/// The fields a request may set. The author (`user_id`) is added where the body names it.
const FIELDS: &[&str] = &["title", "body", "published"];
const INSERT_FIELDS: &[&str] = &["title", "body", "published", "user_id"];

/// `posts.user_id → users.id`: `?with=author`.
static AUTHOR: Relation = Relation { name: "author", local: "user_id", table: &USERS, remote: "id", many: false };

fn rules() -> Rules {
    vec![("title", vec![Required, Min(3), Max(200)]), ("body", vec![Required])]
}

fn insert_rules() -> Rules {
    let mut rules = rules();
    rules.push(("user_id", vec![Required, Integer]));
    rules
}

// GET /posts: published posts, newest first.
static LIST: LazyLock<ListRules> = LazyLock::new(|| ListRules {
    per_page: Some(PerPage { default: 20, max: 50, ..PAGINATE_DEFAULTS }),
    fields: Some(&["id", "title", "user_id", "created_at"]),
    sortable: Some(&["created_at", "title"]),
    default_sort: vec![("created_at", Order::Desc)],
    filters: vec![("title", Op::TEXT), ("user_id", Op::EQUALITY)],
    related: vec![(&AUTHOR, "name", &[Op::Eq])],
    includes: vec![Include::has_one(&AUTHOR, PUBLIC_USER)],
});

// GET /posts/search?text=..
static SEARCH: LazyLock<ListRules> = LazyLock::new(|| ListRules {
    per_page: Some(PAGINATE_DEFAULTS),
    fields: Some(&["id", "title", "user_id", "created_at"]),
    sortable: Some(&["created_at"]),
    filters: vec![("user_id", Op::EQUALITY)],
    includes: vec![Include::has_one(&AUTHOR, PUBLIC_USER)],
    ..Default::default()
});
const MAX_TEXT: usize = 200;

static SHOW: LazyLock<ListRules> =
    LazyLock::new(|| ListRules { includes: vec![Include::has_one(&AUTHOR, PUBLIC_USER)], ..Default::default() });
static NESTED: LazyLock<ListRules> =
    LazyLock::new(|| ListRules { per_page: Some(PAGINATE_DEFAULTS), ..Default::default() });

use crate::kit::query::PerPage;

const LIVE: Option<&str> = Some("deleted_at");
const TAG: &str = "posts";

fn published(query: &mut SelectStatement) {
    query.and_where(col("posts", "published").eq(true));
}

pub fn posts(api: &mut Api<Arc<AppState>>) {
    let post = || Some(record(&POSTS, &[], json!({})));
    let with_author = || record(&POSTS, &[], json!({ "author": record(&USERS, &["email"], public_user_fields()) }));
    let doc = |summary, ok| RouteDoc { summary, tag: TAG, ok, ..Default::default() };
    let item = |summary, ok| RouteDoc { params: &["id"], errors: &[404], ..doc(summary, ok) };
    let insert_body = Some(body(&POSTS, INSERT_FIELDS, &insert_rules(), true, false));
    api.add("post", "/posts", insert, RouteDoc { body: insert_body, ..doc("Create a post", (201, post())) });
    let list_doc = doc("List published posts", (200, Some(page(with_author()))));
    api.add("get", "/posts", list, RouteDoc { list: Some(&LIST), ..list_doc });
    let search_doc = doc("Search published posts", (200, Some(page(with_author()))));
    api.add("get", "/posts/search", search, RouteDoc { list: Some(&SEARCH), text: true, errors: &[503], ..search_doc });
    let show_doc = item("Show a published post", (200, Some(with_author())));
    api.add("get", "/posts/{id}", show, RouteDoc { with: &["author"], ..show_doc });
    let write_body = |patch| Some(body(&POSTS, FIELDS, &rules(), true, patch));
    api.add(
        "put",
        "/posts/{id}",
        put_post,
        RouteDoc { body: write_body(false), ..item("Replace a post", (200, post())) },
    );
    api.add(
        "patch",
        "/posts/{id}",
        patch_post,
        RouteDoc { body: write_body(true), ..item("Change a post", (200, post())) },
    );
    api.add("delete", "/posts/{id}", delete, RouteDoc { admin: true, ..item("Delete a post", (204, None)) });
    let force_doc = RouteDoc { admin: true, ..item("Delete a post for good", (204, None)) };
    api.add("delete", "/posts/{id}/force", force_delete, force_doc);
}

/// POST /posts: the body names the author, who must exist. Unknown keys are a 400.
async fn insert(state: State, req: Req, body: Bytes) -> ApiResult<Response> {
    let body = json_body(&body)?;
    let mut form = pick(&body, INSERT_FIELDS, req.lang, true)?;
    validate(&POSTS, &insert_rules(), &form, &form, req.lang)?;
    let user_id = form["user_id"].as_i64().unwrap_or_default();
    if state.db.conn().find(&USERS, user_id).await?.is_none() {
        let message = Message::new("reference", "user_id")
            .with("value", user_id)
            .render(req.lang);
        return Err(ApiError::field("user_id", message));
    }
    let at = now();
    form.insert("created_at".into(), at.clone().into());
    form.insert("updated_at".into(), at.into());
    let mut tx = state.db.begin().await?;
    let post = tx.conn().insert(&POSTS, &form).await?;
    tx.commit().await?;
    sync_post(&state, &post).await;
    Ok((StatusCode::CREATED, Json(post)).into_response())
}

async fn list(state: State, req: Req) -> ApiResult<Json<Value>> {
    let options = ListOptions { soft_delete: LIVE, scope: &published, ..ListOptions::new(&POSTS, &LIST) };
    Ok(Json(list_page(state.db.conn(), &req, options).await?))
}

/// GET /posts/search?text=..: published posts whose title or body has every word, best first.
/// The engine finds ids; the rows (and the `published` check) come from the database.
async fn search(state: State, req: Req) -> ApiResult<Json<Value>> {
    let c = parse(&req.query, &SEARCH, &POSTS)?;
    let text = req
        .query("text")
        .ok_or_else(|| ApiError::bad_request("The text parameter is required."))?;
    if text.chars().count() > MAX_TEXT {
        return Err(ApiError::bad_request(format!("The text parameter is too long (at most {MAX_TEXT} characters).")));
    }
    let query = SearchQuery {
        text,
        equals: vec![("published", json!(true))],
        filter: c.filter.as_ref(),
        sort: &c.sort,
        from: ((c.page - 1) * c.per_page) as usize,
        size: c.per_page as usize,
    };
    let hits = state
        .search
        .search(&POSTS_INDEX, &query)
        .await
        .map_err(|e| ApiError::new(StatusCode::SERVICE_UNAVAILABLE, format!("Search is unavailable: {e}")))?;
    let mut conn = state.db.conn();
    let mut found = Vec::new();
    if !hits.ids.is_empty() {
        let mut stmt = crate::kit::db::select_all(&POSTS);
        stmt.and_where(Expr::col(Alias::new("id")).is_in(hits.ids.clone()))
            .and_where(col("posts", "deleted_at").is_null());
        published(&mut stmt);
        found = conn.select(&POSTS, &stmt).await?;
    }
    let rows: Vec<Form> = hits
        .ids
        .iter()
        .filter_map(|id| {
            found
                .iter()
                .find(|r| r["id"].as_i64() == Some(*id))
                .cloned()
        })
        .collect();
    let mut data: Vec<Form> = rows
        .iter()
        .map(|r| present(r, &View::default(), c.fields.as_deref()))
        .collect();
    load_includes(&mut conn, &req, &c.with, &rows, &mut data).await?;
    let wanted = words(text);
    for (row, shown) in rows.iter().zip(data.iter_mut()) {
        let title = highlight(row["title"].as_str().unwrap_or_default(), &wanted);
        shown.insert("_highlight".into(), if title.is_empty() { json!({}) } else { json!({ "title": title }) });
    }
    Ok(Json(json!({ "data": data, "pagination": pagination(hits.total, &c, rows.len()) })))
}

/// GET /posts/{id}: a draft is a 404.
async fn show(state: State, req: Req, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let post = find_or_404(&mut state.db.conn(), &POSTS, parse_id(&id)?, LIVE, &published).await?;
    Ok(Json(show_item(state.db.conn(), &req, post, &POSTS, &SHOW).await?))
}

async fn put_post(state: State, req: Req, Path(id): Path<String>, body: Bytes) -> ApiResult<Json<Value>> {
    write(state, req, id, body, false).await
}

async fn patch_post(state: State, req: Req, Path(id): Path<String>, body: Bytes) -> ApiResult<Json<Value>> {
    write(state, req, id, body, true).await
}

/// PUT and PATCH /posts/{id}: the author does not change.
async fn write(state: State, req: Req, id: String, body: Bytes, patch: bool) -> ApiResult<Json<Value>> {
    let body = json_body(&body)?;
    let mut tx = state.db.begin().await?;
    let post = find_or_404(&mut tx.conn(), &POSTS, parse_id(&id)?, LIVE, &|_| {}).await?;
    let mut form = pick(&body, FIELDS, req.lang, true)?;
    let mut subject = if patch { post.clone() } else { Default::default() };
    subject.extend(form.clone());
    validate(&POSTS, &rules(), &form, &subject, req.lang)?;
    form.insert("updated_at".into(), now().into());
    let post = tx
        .conn()
        .update(&POSTS, post["id"].as_i64().unwrap_or_default(), &form)
        .await?;
    tx.commit().await?;
    sync_post(&state, &post).await;
    Ok(Json(Value::Object(post)))
}

/// DELETE /posts/{id} keeps the row. Admins only.
async fn delete(state: State, req: Req, Path(id): Path<String>) -> ApiResult<StatusCode> {
    require_admin(&req, &state)?;
    let mut conn = state.db.conn();
    let post = find_or_404(&mut conn, &POSTS, parse_id(&id)?, LIVE, &|_| {}).await?;
    let id = post["id"].as_i64().unwrap_or_default();
    conn.update(&POSTS, id, &Form::from_iter([("deleted_at".to_string(), now().into())]))
        .await?;
    unindex_post(&state, id).await;
    Ok(StatusCode::NO_CONTENT)
}

/// DELETE /posts/{id}/force removes the row. Admins only.
async fn force_delete(state: State, req: Req, Path(id): Path<String>) -> ApiResult<StatusCode> {
    require_admin(&req, &state)?;
    let mut conn = state.db.conn();
    let post = find_or_404(&mut conn, &POSTS, parse_id(&id)?, None, &|_| {}).await?;
    let id = post["id"].as_i64().unwrap_or_default();
    conn.delete(&POSTS, id).await?;
    unindex_post(&state, id).await;
    Ok(StatusCode::NO_CONTENT)
}

/// The posts table under its author: the user must exist, and `user_id` comes from the path.
pub fn user_posts(api: &mut Api<Arc<AppState>>) {
    let base =
        |summary, ok| RouteDoc { summary, tag: TAG, params: &["user_id"], errors: &[404], ok, ..Default::default() };
    let insert_doc = base("Create a post for a user", (201, Some(record(&POSTS, &[], json!({})))));
    api.add(
        "post",
        "/users/{user_id}/posts",
        nested_insert,
        RouteDoc { body: Some(body(&POSTS, FIELDS, &rules(), false, false)), ..insert_doc },
    );
    let list_doc = base("List a user's published posts", (200, Some(page(record(&POSTS, &[], json!({}))))));
    api.add("get", "/users/{user_id}/posts", nested_list, RouteDoc { list: Some(&NESTED), ..list_doc });
}

async fn user_id(state: &AppState, raw: &str) -> ApiResult<i64> {
    let user = find_or_404(&mut state.db.conn(), &USERS, parse_id(raw)?, None, &|_| {}).await?;
    Ok(user["id"].as_i64().unwrap_or_default())
}

async fn nested_insert(state: State, req: Req, Path(user): Path<String>, body: Bytes) -> ApiResult<Response> {
    let body = json_body(&body)?;
    let user_id = user_id(&state, &user).await?;
    let mut form = pick(&body, FIELDS, req.lang, false)?;
    validate(&POSTS, &rules(), &form, &form, req.lang)?;
    let at = now();
    form.insert("user_id".into(), user_id.into());
    form.insert("created_at".into(), at.clone().into());
    form.insert("updated_at".into(), at.into());
    let post = state.db.conn().insert(&POSTS, &form).await?;
    sync_post(&state, &post).await;
    Ok((StatusCode::CREATED, Json(post)).into_response())
}

async fn nested_list(state: State, req: Req, Path(user): Path<String>) -> ApiResult<Json<Value>> {
    let user_id = user_id(&state, &user).await?;
    let scope = move |query: &mut SelectStatement| {
        query.and_where(col("posts", "user_id").eq(user_id));
        published(query);
    };
    let options = ListOptions { soft_delete: LIVE, scope: &scope, ..ListOptions::new(&POSTS, &NESTED) };
    Ok(Json(list_page(state.db.conn(), &req, options).await?))
}
