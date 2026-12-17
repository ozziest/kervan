//! `--explain` must never drift from what really runs: for every endpoint type, the steps a
//! real request records (`x-kervan-steps`) must equal `describe` (what `kervan routes --explain` prints).

use crate::common::each_backend;
use crate::common::schema::{ddl, users};
use kervan::prelude::*;
use kervan::rules::required;
use kervan::{
    AfterDelete, AfterInsert, AfterUpdate, AllResult, BeforeDelete, BeforeInsert, BeforeUpdate, FoundItem, ItemQuery,
    ListQuery, PageResult, ShowQuery, ShowResult,
};
use serde_json::json;

async fn bi(ctx: BeforeInsert<()>) -> HookResult<BeforeInsert<()>> {
    Ok(ctx)
}
async fn ai(ctx: AfterInsert<()>) -> HookResult<AfterInsert<()>> {
    Ok(ctx)
}
async fn ai_event(_: AfterInsert<()>) -> TaskResult {
    Ok(())
}
async fn lq(ctx: ListQuery<()>) -> HookResult<ListQuery<()>> {
    Ok(ctx)
}
async fn pr(ctx: PageResult<()>) -> HookResult<PageResult<()>> {
    Ok(ctx)
}
async fn pr_event(_: PageResult<()>) -> TaskResult {
    Ok(())
}
async fn all_result(ctx: AllResult<()>) -> HookResult<AllResult<()>> {
    Ok(ctx)
}
async fn all_event(_: AllResult<()>) -> TaskResult {
    Ok(())
}
async fn sq(ctx: ShowQuery<()>) -> HookResult<ShowQuery<()>> {
    Ok(ctx)
}
async fn sr(ctx: ShowResult<()>) -> HookResult<ShowResult<()>> {
    Ok(ctx)
}
async fn iq(ctx: ItemQuery<()>) -> HookResult<ItemQuery<()>> {
    Ok(ctx)
}
async fn fi(ctx: FoundItem<()>) -> HookResult<FoundItem<()>> {
    Ok(ctx)
}
async fn bu(ctx: BeforeUpdate<()>) -> HookResult<BeforeUpdate<()>> {
    Ok(ctx)
}
async fn au(ctx: AfterUpdate<()>) -> HookResult<AfterUpdate<()>> {
    Ok(ctx)
}
async fn au_event(_: AfterUpdate<()>) -> TaskResult {
    Ok(())
}
async fn bd(ctx: BeforeDelete<()>) -> HookResult<BeforeDelete<()>> {
    Ok(ctx)
}
async fn bd_event(_: BeforeDelete<()>) -> TaskResult {
    Ok(())
}
async fn ad(ctx: AfterDelete<()>) -> HookResult<AfterDelete<()>> {
    Ok(ctx)
}
async fn ad_event(_: AfterDelete<()>) -> TaskResult {
    Ok(())
}

const USERS_INDEX: SearchIndex = SearchIndex::new("users", &users::TABLE).fields(&[users::NAME]);

fn app(db: Database) -> kervan::BuiltApp<()> {
    let resource = |api: &mut Api<_>| {
        let resource = api.resource("users", &users::TABLE);
        resource
            .insert()
            .transaction()
            .fillable([users::EMAIL, users::NAME])
            .validation(Rules::new().field(users::NAME, [required()]))
            .timestamps(users::CREATED_AT, users::UPDATED_AT)
            .before_insert(bi)
            .after_insert_event(ai_event)
            .after_insert(ai)
            .after_commit_event(ai_event)
            .sync_search(&USERS_INDEX);
        resource
            .upsert()
            .transaction()
            .fillable([users::EMAIL, users::NAME])
            .conflict_on([users::EMAIL])
            .timestamps(users::CREATED_AT, users::UPDATED_AT)
            .before_upsert(bi)
            .after_upsert(ai)
            .after_commit_event(ai_event)
            .skip_search_sync("explain test");
        resource
            .paginate(PerPage { default: 10, min: 10, max: 10 })
            .before_query(lq)
            .after_query(pr)
            .after_query_event(pr_event)
            .after_commit_event(pr_event);
        resource
            .list_all()
            .before_query(lq)
            .after_query(all_result)
            .after_commit_event(all_event)
            .cache(Cache::ttl(60));
        resource
            .show()
            .transaction()
            .before_query(sq)
            .after_query(sr);
        resource
            .update()
            .fillable([users::NAME])
            .touch(users::UPDATED_AT)
            .before_query(iq)
            .after_query(fi)
            .before_update(bu)
            .after_update(au)
            .after_commit_event(au_event)
            .invalidate_cache()
            .skip_search_sync("explain test");
        resource
            .patch()
            .fillable([users::NAME])
            .validation(Rules::new().field(users::NAME, [required()]))
            .touch(users::UPDATED_AT)
            .before_query(iq)
            .after_query(fi)
            .before_patch(bu)
            .after_patch_event(au_event)
            .after_patch(au)
            .after_commit_event(au_event)
            .skip_search_sync("explain test");
        resource
            .delete()
            .transaction()
            .before_query(iq)
            .after_query(fi)
            .before_delete_event(bd_event)
            .before_delete(bd)
            .after_delete(ad)
            .after_commit_event(ad_event)
            .sync_search(&USERS_INDEX);
        resource
            .bulk_insert()
            .max_items(10)
            .fillable([users::EMAIL, users::NAME])
            .validation(Rules::new().field(users::NAME, [required()]))
            .timestamps(users::CREATED_AT, users::UPDATED_AT)
            .before_insert(bi)
            .after_insert(ai)
            .after_commit_event(ai_event)
            .sync_search(&USERS_INDEX);
        resource
            .bulk_patch()
            .max_items(10)
            .fillable([users::NAME])
            .validation(Rules::new().field(users::NAME, [required()]))
            .touch(users::UPDATED_AT)
            .before_patch(bu)
            .after_patch(au)
            .after_commit_event(au_event)
            .skip_search_sync("explain test");
        resource
            .bulk_delete()
            .max_items(10)
            .before_delete(bd)
            .after_delete(ad)
            .after_commit_event(ad_event)
            .sync_search(&USERS_INDEX);
        resource
            .search(&USERS_INDEX, PerPage { default: 10, min: 1, max: 10 })
            .before_query(lq)
            .after_query(pr)
            .after_commit_event(pr_event);
    };
    let config = AppConfig { steps_header: true, ..AppConfig::default() };
    {
        let mut api = Api::new(config, db, ());
        api.prefix("/api")
            .cache_store(MemoryStore::new())
            .cache_scopes(CacheScope::new("everyone"), [])
            .search_engine(kervan::search::MemoryEngine::new());
        (resource)(&mut api);
        api.build().expect("build")
    }
}

fn described(app: &kervan::BuiltApp<()>, method: &str, path: &str) -> Vec<String> {
    app.routes()
        .into_iter()
        .find(|r| r.method == method && r.path == path)
        .map(|r| r.step_labels())
        .unwrap_or_default()
}

#[tokio::test]
async fn recorded_steps_equal_describe() {
    each_backend(ddl, |t| async move {
        t.exec("CREATE UNIQUE INDEX users_email ON users (email)")
            .await;
        let app = app(t.db.clone());
        let client = app.test_client();

        let r = client
            .post("/api/users", json!({ "email": "a@b.co", "name": "Ada" }))
            .await;
        assert_eq!(r.status, 201, "{}", r.text);
        assert_eq!(r.steps(), described(&app, "POST", "/api/users"), "[{}] insert", t.name);

        let r = client.get("/api/users").await;
        assert_eq!(r.steps(), described(&app, "GET", "/api/users"), "[{}] paginate", t.name);

        app.search_settled().await;
        let r = client.get("/api/users/search?text=ada").await;
        assert_eq!(r.status, 200, "{}", r.text);
        assert_eq!(r.body["pagination"]["total"], 1, "{}", r.text);
        assert_eq!(r.steps(), described(&app, "GET", "/api/users/search"), "[{}] search", t.name);

        let r = client.get("/api/users/all").await;
        assert_eq!(r.status, 200, "{}", r.text);
        assert_eq!(r.steps(), described(&app, "GET", "/api/users/all"), "[{}] list_all", t.name);

        let r = client.get("/api/users/1").await;
        assert_eq!(r.steps(), described(&app, "GET", "/api/users/{id}"), "[{}] show", t.name);

        let r = client
            .put("/api/users/1", json!({ "name": "Ada L." }))
            .await;
        assert_eq!(r.status, 200, "{}", r.text);
        assert_eq!(r.steps(), described(&app, "PUT", "/api/users/{id}"), "[{}] update", t.name);

        let r = client.patch("/api/users/1", json!({ "name": "Ada" })).await;
        assert_eq!(r.status, 200, "{}", r.text);
        assert_eq!(r.steps(), described(&app, "PATCH", "/api/users/{id}"), "[{}] patch", t.name);

        let r = client
            .put("/api/users", json!({ "email": "a@b.co", "name": "Ada U." }))
            .await;
        assert_eq!(r.status, 200, "{}", r.text);
        assert_eq!(r.steps(), described(&app, "PUT", "/api/users"), "[{}] upsert", t.name);

        let r = client
            .post("/api/users/bulk", json!({ "items": [{ "email": "b@b.co", "name": "Bo" }] }))
            .await;
        assert_eq!(r.status, 201, "{}", r.text);
        assert_eq!(r.steps(), described(&app, "POST", "/api/users/bulk"), "[{}] bulk_insert", t.name);
        let id = r.body["data"][0]["id"].clone();

        let r = client
            .patch("/api/users/bulk", json!({ "ids": [id], "set": { "name": "Bob" } }))
            .await;
        assert_eq!(r.status, 200, "{}", r.text);
        assert_eq!(r.steps(), described(&app, "PATCH", "/api/users/bulk"), "[{}] bulk_patch", t.name);

        let r = client
            .delete_json("/api/users/bulk", json!({ "ids": [id] }))
            .await;
        assert_eq!(r.status, 200, "{}", r.text);
        assert_eq!(r.steps(), described(&app, "DELETE", "/api/users/bulk"), "[{}] bulk_delete", t.name);

        let r = client.delete("/api/users/1").await;
        assert_eq!(r.status, 204);
        assert_eq!(r.steps(), described(&app, "DELETE", "/api/users/{id}"), "[{}] delete", t.name);

        let failed = client.get("/api/users/99").await;
        assert_eq!(failed.steps().last().map(String::as_str), Some("transaction.rollback"));
        t
    })
    .await;
}

#[tokio::test]
async fn explain_text_names_every_step() {
    let app = app(Database::lazy_for_tests());
    let text = app.explain("POST", "/api/users").unwrap_or_default();
    let expected = [
        "POST /api/users  users · insert → kervan::handlers::insert",
        "  table        users (pk: id, bigint)",
        "  transaction  yes",
        "  steps",
        "     1  transaction.open",
        "     2  form.fillable           email, name",
        "     3  form.validate           name: required · column types",
        "     4  form.timestamps         created_at, updated_at",
        "     5  ▸ before_insert integration::explain::bi",
        "     6  action.insert           INSERT .. RETURNING *",
        "     7  ▸ after_insert event integration::explain::ai_event",
        "     8  ▸ after_insert integration::explain::ai",
        "     9  transaction.commit",
        "    10  search.sync             queue the row for users (sent in the background)",
        "    11  ▸ after_commit event integration::explain::ai_event",
    ];
    assert_eq!(text.lines().collect::<Vec<_>>(), expected, "\n{text}");
}
