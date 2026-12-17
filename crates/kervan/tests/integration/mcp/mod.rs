//! MCP: profiles, tools, the protocol, tokens. Every tool call must answer exactly what the same
//! HTTP request answers.

mod auth;
mod build;
mod protocol;
mod tools;

use kervan::BuiltApp;
use kervan::prelude::*;
use kervan::testing::{TestClient, TestResponse};
use serde_json::Value;

use crate::common::TestDb;
use crate::common::schema::users;

pub(super) type Ctx = kervan::RequestCtx<()>;

pub(super) fn app(t: &TestDb, setup: impl FnOnce(&mut Api<()>)) -> BuiltApp<()> {
    let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
    api.prefix("/api");
    setup(&mut api);
    api.build().unwrap_or_else(|e| panic!("build: {e}"))
}

/// A users resource with every endpoint described.
pub(super) fn users(api: &mut Api<()>) {
    let users = api.resource("users", &users::TABLE);
    users
        .paginate(PerPage { default: 10, min: 1, max: 50 })
        .mcp("Lists users, 10 per page.");
    users.show().mcp("Shows one user by id.");
    users
        .insert()
        .fillable([users::EMAIL, users::NAME])
        .mcp("Adds a user.");
    users.patch().fillable([users::NAME]).mcp("Renames a user.");
    users.delete().mcp("Deletes a user.");
}

pub(super) fn result(r: &TestResponse) -> &Value {
    &r.body["result"]
}

/// The text the model reads: `HTTP <status> <reason>\n<body>` for an error.
pub(super) fn text(r: &TestResponse) -> String {
    r.body["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

pub(super) fn names(r: &TestResponse) -> Vec<String> {
    r.body["result"]["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t["name"].as_str().map(str::to_string))
        .collect()
}

pub(super) async fn seed(client: &TestClient) {
    for (email, name) in [("ada@example.com", "Ada"), ("alan@example.com", "Alan")] {
        let r = client
            .post("/api/users", serde_json::json!({ "email": email, "name": name }))
            .await;
        assert_eq!(r.status, 201, "{}", r.text);
    }
}
