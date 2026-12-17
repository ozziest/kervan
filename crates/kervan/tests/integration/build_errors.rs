//! `App::build()` reports every configuration problem at once, before the server starts.

use crate::common::schema::{posts, users};
use kervan::prelude::*;
use kervan::rules::required;

#[tokio::test]
async fn reports_all_problems_at_once() {
    let users_resource = |api: &mut Api<_>| {
        let resource = api.resource("users", &users::TABLE);
        resource
            .insert()
            .fillable([users::EMAIL, posts::TITLE])
            .validation(Rules::new().field(users::NAME, [required()]))
            .timestamps(users::NAME, users::UPDATED_AT);
        resource
            .update()
            .fillable([users::NAME])
            .touch(posts::TITLE);
        resource
            .patch()
            .fillable([users::NAME])
            .validation(Rules::new().field(users::AGE, [required()]));
        resource.show();
        resource.show();
    }; // KERVAN-E030
    let result = {
        let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
        api.prefix("/api/");
        (users_resource)(&mut api);
        api.resource("a/b", &posts::TABLE);
        api.build()
    };

    let errors = result.err().expect("build must fail");
    let mut codes = errors.codes();
    codes.sort_unstable();
    assert_eq!(
        codes,
        [
            "KERVAN-E001",
            "KERVAN-E003",
            "KERVAN-E010",
            "KERVAN-E010",
            "KERVAN-E011",
            "KERVAN-E011",
            "KERVAN-E016",
            "KERVAN-E030"
        ]
    );

    let text = errors.to_string();
    assert!(text.contains("error[KERVAN-E010] users · insert"), "{text}");
    assert!(text.contains("fillable: posts.title does not belong to table users."), "{text}");
    assert!(text.contains("fix: add name to .fillable([..]) or remove its rule."), "{text}");
    assert!(text.contains("prefix `/api/` is not a path like `/api` or `/api/v1`."), "{text}");
    assert!(text.contains("duplicate route: GET /api/users/{id}"), "{text}");
}

#[tokio::test]
async fn a_valid_app_builds_and_lists_routes() {
    let app = {
        let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
        let resource = api.resource("users", &users::TABLE);
        resource.id_param("user_id");
        resource.paginate(PerPage { default: 10, min: 10, max: 10 });
        resource.show();
        resource.delete();
        api.build().expect("build")
    };
    let routes: Vec<String> = app
        .routes()
        .iter()
        .map(|r| format!("{} {}", r.method, r.path))
        .collect();
    assert_eq!(
        routes,
        ["GET /users", "GET /users/{user_id}", "DELETE /users/{user_id}"],
        "no prefix: paths start at /"
    );
}

#[tokio::test]
async fn the_prefix_starts_every_path() {
    let app = {
        let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
        api.prefix("/api/v1");
        let resource = api.resource("users", &users::TABLE);
        resource.paginate(PerPage { default: 10, min: 10, max: 10 });
        api.route(route::get("/health")).handler(health);
        api.openapi("/openapi.json");
        api.docs_ui("/docs");
        api.routes_endpoint("/routes");
        api.build().expect("build")
    };
    let routes: Vec<String> = app
        .routes()
        .iter()
        .map(|r| format!("{} {}", r.method, r.path))
        .collect();
    assert_eq!(
        routes,
        [
            "GET /api/v1/users",
            "GET /api/v1/health",
            "GET /api/v1/openapi.json",
            "GET /api/v1/docs",
            "GET /api/v1/routes"
        ]
    );
}

#[tokio::test]
async fn prefixes_must_be_paths() {
    for bad in ["api", "/", "/api/", "//api", "/a b", "/api/{v}"] {
        let errors = {
            let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
            api.prefix(bad);
            api.build()
                .err()
                .unwrap_or_else(|| panic!("`{bad}` must be refused"))
        };
        assert_eq!(errors.codes(), ["KERVAN-E001"], "{bad}: {errors}");
    }
}

async fn health(_ctx: kervan::RequestCtx<()>) -> Result<Response, Halt> {
    Ok(Response::ok(json!({ "status": "ok" })))
}

mod odd_enums {
    use kervan::schema::{Column, ColumnType, EnumType, Table};

    pub const TABLE: Table = Table::new("odd", ID, &[ID, NAMED, UNNAMED, CONTROL]);

    pub const ID: Column = Column::new("odd", "id", ColumnType::BigInt);
    pub const NAMED: Column =
        Column::new("odd", "named", ColumnType::Enum(&EnumType { type_name: "Bad\"Name", values: &["a"] }));
    pub const UNNAMED: Column =
        Column::new("odd", "unnamed", ColumnType::Enum(&EnumType { type_name: "", values: &["a"] }));
    pub const CONTROL: Column =
        Column::new("odd", "control", ColumnType::Enum(&EnumType { type_name: "ok", values: &["line\nbreak"] }));
}

/// KERVAN-E044: an enum type name goes into SQL on PostgreSQL (`$1::"name"`), so it must be a
/// plain name, and PostgreSQL needs one; values must be printable.
#[tokio::test]
async fn enum_columns_with_unsafe_names_or_values_are_refused() {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect_lazy("postgres://nobody@localhost/none")
        .expect("lazy pool");
    let mut api = Api::new(AppConfig::default(), Database::Postgres(pool), ());
    api.resource("odd", &odd_enums::TABLE).show();
    let errors = api.build().err().expect("build must fail");
    assert_eq!(errors.codes(), ["KERVAN-E044", "KERVAN-E044", "KERVAN-E044"], "{errors}");
    let text = errors.to_string();
    assert!(text.contains(r#"odd.named: enum type name "Bad\"Name" must be lowercase"#), "{text}");
    assert!(text.contains("odd.unnamed: an enum column on PostgreSQL needs its type name"), "{text}");
    assert!(text.contains(r#"odd.control: enum value "line\nbreak" has a control character."#), "{text}");

    // SQLite and MySQL need no type name.
    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    api.resource("odd", &odd_enums::TABLE).show();
    assert_eq!(api.build().err().expect("still fails").codes().len(), 2);
}
