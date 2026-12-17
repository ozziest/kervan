//! The `tags` table: CRUD where every write clears the cached tag list, plus an upsert that
//! finds a tag by its name.

use std::sync::{Arc, LazyLock};
use std::time::Duration;

use axum::Json;
use axum::body::Bytes;
use axum::extract::Path;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

use crate::app::{AppState, State};
use crate::cache::PUBLIC;
use crate::kit::error::ApiResult;
use crate::kit::openapi::{Api, RouteDoc, body, page, record};
use crate::kit::query::ListRules;
use crate::kit::request::Req;
use crate::kit::resource::{ListOptions, find_or_404, list_page, parse_id, show_item};
use crate::kit::validation::{Rule::*, Rules, json_body, pick, validate};
use crate::middlewares::require_admin;
use crate::schema::TAGS;
use crate::shared::PAGINATE_DEFAULTS;

const FIELDS: &[&str] = &["name"];
const TAG: &str = "tags";

fn rules() -> Rules {
    vec![("name", vec![Required, Min(2), Max(50)])]
}

static LIST: LazyLock<ListRules> =
    LazyLock::new(|| ListRules { per_page: Some(PAGINATE_DEFAULTS), ..Default::default() });
static SHOW: LazyLock<ListRules> = LazyLock::new(ListRules::default);

pub fn tags(api: &mut Api<Arc<AppState>>) {
    let tag = || Some(record(&TAGS, &[], json!({})));
    let doc = |summary, ok| RouteDoc { summary, tag: TAG, ok, ..Default::default() };
    let item = |summary, ok| RouteDoc { params: &["id"], errors: &[404], ..doc(summary, ok) };
    let body = |patch| Some(body(&TAGS, FIELDS, &rules(), false, patch));
    api.add(
        "get",
        "/tags",
        list,
        RouteDoc { list: Some(&LIST), ..doc("List tags", (200, Some(page(record(&TAGS, &[], json!({})))))) },
    );
    api.add("get", "/tags/{id}", show, item("Show a tag", (200, tag())));
    api.add("post", "/tags", insert, RouteDoc { body: body(false), ..doc("Create a tag", (201, tag())) });
    api.add("put", "/tags/{id}", put_tag, RouteDoc { body: body(false), ..item("Replace a tag", (200, tag())) });
    api.add("patch", "/tags/{id}", patch_tag, RouteDoc { body: body(true), ..item("Change a tag", (200, tag())) });
    api.add("delete", "/tags/{id}", delete, RouteDoc { admin: true, ..item("Delete a tag", (204, None)) });
    let upsert_doc =
        RouteDoc { body: body(false), also: Some(200), ..doc("Find or create a tag by name", (201, tag())) };
    api.add("put", "/tags", upsert, upsert_doc);
}

/// Read often, written rarely: answered from the cache for 10 minutes, or until a write below
/// clears it. The list is the same for every caller: one entry per language.
async fn list(state: State, req: Req) -> ApiResult<Response> {
    let key = state.cache.key("GET", &req, &PUBLIC);
    let (body, status) = match state.cache.get(&key) {
        Some(body) => (body, "Hit"),
        None => {
            let body = list_page(state.db.conn(), &req, ListOptions::new(&TAGS, &LIST)).await?;
            state
                .cache
                .set(key, body.clone(), Duration::from_secs(600), vec![TAGS.name]);
            (body, "Missed")
        }
    };
    let mut response = Json(body).into_response();
    response
        .headers_mut()
        .insert("x-kervan-cache", HeaderValue::from_static(status));
    Ok(response)
}

async fn show(state: State, req: Req, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let tag = find_or_404(&mut state.db.conn(), &TAGS, parse_id(&id)?, None, &|_| {}).await?;
    Ok(Json(show_item(state.db.conn(), &req, tag, &TAGS, &SHOW).await?))
}

async fn insert(state: State, req: Req, body: Bytes) -> ApiResult<Response> {
    let form = pick(&json_body(&body)?, FIELDS, req.lang, false)?;
    validate(&TAGS, &rules(), &form, &form, req.lang)?;
    let tag = state.db.conn().insert(&TAGS, &form).await?;
    state.cache.invalidate(TAGS.name);
    Ok((StatusCode::CREATED, Json(tag)).into_response())
}

async fn put_tag(state: State, req: Req, Path(id): Path<String>, body: Bytes) -> ApiResult<Json<Value>> {
    write(state, req, id, body, false).await
}

async fn patch_tag(state: State, req: Req, Path(id): Path<String>, body: Bytes) -> ApiResult<Json<Value>> {
    write(state, req, id, body, true).await
}

async fn write(state: State, req: Req, id: String, body: Bytes, patch: bool) -> ApiResult<Json<Value>> {
    let body = json_body(&body)?;
    let mut conn = state.db.conn();
    let tag = find_or_404(&mut conn, &TAGS, parse_id(&id)?, None, &|_| {}).await?;
    let form = pick(&body, FIELDS, req.lang, false)?;
    let mut subject = if patch { tag.clone() } else { Default::default() };
    subject.extend(form.clone());
    validate(&TAGS, &rules(), &form, &subject, req.lang)?;
    let tag = conn
        .update(&TAGS, tag["id"].as_i64().unwrap_or_default(), &form)
        .await?;
    state.cache.invalidate(TAGS.name);
    Ok(Json(Value::Object(tag)))
}

async fn delete(state: State, req: Req, Path(id): Path<String>) -> ApiResult<StatusCode> {
    require_admin(&req, &state)?;
    let mut conn = state.db.conn();
    let tag = find_or_404(&mut conn, &TAGS, parse_id(&id)?, None, &|_| {}).await?;
    conn.delete(&TAGS, tag["id"].as_i64().unwrap_or_default())
        .await?;
    state.cache.invalidate(TAGS.name);
    Ok(StatusCode::NO_CONTENT)
}

/// PUT /tags {"name": "rust"}: the tag with that name, created if it does not exist yet.
/// `tags.name` is UNIQUE in the migrations, which ON CONFLICT needs.
async fn upsert(state: State, req: Req, body: Bytes) -> ApiResult<Response> {
    let form = pick(&json_body(&body)?, FIELDS, req.lang, false)?;
    validate(&TAGS, &rules(), &form, &form, req.lang)?;
    let (tag, existed) = state.db.conn().upsert(&TAGS, &form, "name").await?;
    state.cache.invalidate(TAGS.name);
    let status = if existed { StatusCode::OK } else { StatusCode::CREATED };
    Ok((status, Json(tag)).into_response())
}
