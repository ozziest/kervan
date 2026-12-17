//! The examples of the include reference (the website's "Includes" page and llm/queries.md), run on
//! every backend. Each case is one line of the reference: a request, and the part of the answer
//! it shows. When includes change, this test fails until the reference is updated.

use crate::common::{TestDb, each_backend};
use kervan::prelude::*;
use kervan::schema::Relation;
use kervan::testing::TestClient;
use serde_json::Value;

pub mod roles {
    use kervan::schema::{Column, ColumnType, Table};
    pub const TABLE: Table = Table::new("roles", ID, &[ID, TITLE]);
    pub const ID: Column = Column::new("roles", "id", ColumnType::BigInt);
    pub const TITLE: Column = Column::new("roles", "title", ColumnType::Text);
}

pub mod authors {
    use kervan::schema::{Column, ColumnType, Table};
    pub const TABLE: Table = Table::new("authors", ID, &[ID, NAME, EMAIL, ROLE_ID]);
    pub const ID: Column = Column::new("authors", "id", ColumnType::BigInt);
    pub const NAME: Column = Column::new("authors", "name", ColumnType::Text);
    pub const EMAIL: Column = Column::new("authors", "email", ColumnType::Text);
    pub const ROLE_ID: Column = Column::new("authors", "role_id", ColumnType::BigInt).nullable();
}

pub mod articles {
    use kervan::schema::{Column, ColumnType, Table};
    pub const TABLE: Table = Table::new("articles", ID, &[ID, AUTHOR_ID, TITLE, DELETED_AT]);
    pub const ID: Column = Column::new("articles", "id", ColumnType::BigInt);
    pub const AUTHOR_ID: Column = Column::new("articles", "author_id", ColumnType::BigInt).nullable();
    pub const TITLE: Column = Column::new("articles", "title", ColumnType::Text);
    pub const DELETED_AT: Column = Column::new("articles", "deleted_at", ColumnType::Timestamp).nullable();
}

pub mod comments {
    use kervan::schema::{Column, ColumnType, Table};
    pub const TABLE: Table = Table::new("comments", ID, &[ID, ARTICLE_ID, BODY, APPROVED]);
    pub const ID: Column = Column::new("comments", "id", ColumnType::BigInt);
    pub const ARTICLE_ID: Column = Column::new("comments", "article_id", ColumnType::BigInt);
    pub const BODY: Column = Column::new("comments", "body", ColumnType::Text);
    pub const APPROVED: Column = Column::new("comments", "approved", ColumnType::Boolean);
}

pub mod tags {
    use kervan::schema::{Column, ColumnType, Table};
    pub const TABLE: Table = Table::new("tags", ID, &[ID, NAME]);
    pub const ID: Column = Column::new("tags", "id", ColumnType::BigInt);
    pub const NAME: Column = Column::new("tags", "name", ColumnType::Text);
}

#[allow(dead_code)]
pub mod article_tags {
    use kervan::schema::{Column, ColumnType, Table};
    pub const TABLE: Table = Table::new("article_tags", ID, &[ID, ARTICLE_ID, TAG_ID, POSITION]);
    pub const ID: Column = Column::new("article_tags", "id", ColumnType::BigInt);
    pub const ARTICLE_ID: Column = Column::new("article_tags", "article_id", ColumnType::BigInt);
    pub const TAG_ID: Column = Column::new("article_tags", "tag_id", ColumnType::BigInt);
    pub const POSITION: Column = Column::new("article_tags", "position", ColumnType::Integer);
}

const AUTHOR: Relation = Relation::has_one("author", articles::AUTHOR_ID, authors::ID);
const ROLE: Relation = Relation::has_one("role", authors::ROLE_ID, roles::ID);
const COMMENTS: Relation = Relation::has_many("comments", articles::ID, comments::ARTICLE_ID);
const ALL_COMMENTS: Relation = Relation::has_many("all_comments", articles::ID, comments::ARTICLE_ID);
const TAGS: Relation =
    Relation::through("tags", articles::ID, article_tags::ARTICLE_ID, article_tags::TAG_ID, tags::ID);
const ARTICLES: Relation = Relation::has_many("articles", authors::ID, articles::AUTHOR_ID);

fn ddl(backend: &str) -> String {
    let (id, ts, boolean) = match backend {
        "postgres" => ("BIGSERIAL PRIMARY KEY", "TIMESTAMPTZ", "BOOLEAN"),
        "mysql" => ("BIGINT AUTO_INCREMENT PRIMARY KEY", "DATETIME(6)", "BOOLEAN"),
        _ => ("INTEGER PRIMARY KEY AUTOINCREMENT", "TIMESTAMP", "BOOLEAN"),
    };
    let big = if backend == "sqlite" { "INTEGER" } else { "BIGINT" };
    format!(
        "CREATE TABLE roles (id {id}, title TEXT NOT NULL);
         CREATE TABLE authors (id {id}, name TEXT NOT NULL, email TEXT NOT NULL, role_id {big} REFERENCES roles (id));
         CREATE TABLE articles (id {id}, author_id {big} REFERENCES authors (id), title TEXT NOT NULL, deleted_at {ts});
         CREATE TABLE comments (id {id}, article_id {big} NOT NULL REFERENCES articles (id), body TEXT NOT NULL, approved {boolean} NOT NULL);
         CREATE TABLE tags (id {id}, name TEXT NOT NULL);
         CREATE TABLE article_tags (id {id}, article_id {big} NOT NULL REFERENCES articles (id), tag_id {big} NOT NULL REFERENCES tags (id), position INTEGER NOT NULL)"
    )
}

/// The rows of the reference.
async fn seed(t: &TestDb) {
    t.exec(
        "INSERT INTO roles (id, title) VALUES (1, 'admin'), (2, 'editor');
         INSERT INTO authors (id, name, email, role_id) VALUES
             (1, 'Ada', 'ada@x.io', 1), (2, 'Grace', 'grace@x.io', 2), (3, 'Linus', 'linus@x.io', NULL);
         INSERT INTO articles (id, author_id, title, deleted_at) VALUES
             (1, 1, 'Rust', NULL), (2, 1, 'SQL', NULL), (3, 1, 'Draft', '2026-01-01 00:00:00'), (4, NULL, 'Anonymous', NULL);
         INSERT INTO comments (id, article_id, body, approved) VALUES
             (1, 1, 'first', TRUE), (2, 1, 'spam', FALSE), (3, 1, 'second', TRUE), (4, 1, 'third', TRUE), (5, 2, 'only', TRUE);
         INSERT INTO tags (id, name) VALUES (1, 'rust'), (2, 'db'), (3, 'web');
         INSERT INTO article_tags (article_id, tag_id, position) VALUES (1, 3, 1), (1, 1, 2), (2, 2, 1)",
    )
    .await;
}

/// `all_comments`: a request with `x-approved-only: yes` sees only approved comments.
async fn approved_only(mut ctx: IncludeQuery) -> HookResult<IncludeQuery> {
    if ctx.req.header("x-approved-only") == Some("yes") {
        ctx.query.where_eq(comments::APPROVED, true)?;
    }
    Ok(ctx)
}

fn includes() -> Vec<Include> {
    vec![
        Include::new(AUTHOR, View::new(&authors::TABLE).hide([authors::EMAIL]))
            .fields([authors::ID, authors::NAME, authors::ROLE_ID])
            .include(Include::new(ROLE, View::raw(&roles::TABLE))),
        Include::new(COMMENTS, View::raw(&comments::TABLE))
            .where_eq(comments::APPROVED, true)
            .order_by([desc(comments::ID)])
            .limit(2),
        Include::new(ALL_COMMENTS, View::raw(&comments::TABLE))
            .fields([comments::ID, comments::BODY])
            .before_query(approved_only)
            .unlimited("test: an article has a few comments"),
        Include::new(TAGS, View::raw(&tags::TABLE))
            .order_by([asc(tags::NAME)])
            .pivot([article_tags::POSITION])
            .unlimited("an article has a few tags"),
    ]
}

fn app(t: &TestDb) -> TestClient {
    let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
    api.prefix("/api");
    let articles_resource = api.resource("articles", &articles::TABLE);
    articles_resource.soft_delete(articles::DELETED_AT);
    let show = articles_resource.show();
    show.fields([articles::ID, articles::TITLE, articles::AUTHOR_ID]);
    for include in includes() {
        show.include_spec(include);
    }
    let list = articles_resource.paginate(PerPage { default: 10, min: 1, max: 10 });
    list.default_sort([asc(articles::ID)])
        .include(AUTHOR, View::new(&authors::TABLE).hide([authors::EMAIL]));
    let authors_resource = api.resource("authors", &authors::TABLE);
    authors_resource
        .show()
        .include_spec(Include::new(ARTICLES, View::raw(&articles::TABLE)).limit(10));
    authors_resource.list_all();
    api.build().expect("build").test_client()
}

/// One line of the reference: the request, which part of the answer to show (`""`: all of it,
/// `"titles"`: `data[].title` with `author`), and the answer.
const CASES: &[(&str, &str, &str)] = &[
    ("/api/articles/1", "", r#"{"id":1,"author_id":1,"title":"Rust","deleted_at":null}"#),
    ("/api/articles/1?with=author", "author", r#"{"id":1,"name":"Ada","role_id":1}"#),
    ("/api/articles/4?with=author", "author", r#"null"#),
    ("/api/articles/1?with=author{name}", "author", r#"{"name":"Ada"}"#),
    ("/api/articles/1?with=author{name,role}", "author", r#"{"name":"Ada","role":{"id":1,"title":"admin"}}"#),
    (
        "/api/articles/1?with=author{role}",
        "author",
        r#"{"id":1,"name":"Ada","role_id":1,"role":{"id":1,"title":"admin"}}"#,
    ),
    ("/api/articles/1?with=author{name|role}", "author", r#"{"name":"Ada","role":{"id":1,"title":"admin"}}"#),
    ("/api/articles/1?fields=title&with=author{name}", "", r#"{"title":"Rust","author":{"name":"Ada"}}"#),
    (
        "/api/articles/1?with=comments",
        "comments",
        r#"[{"id":4,"article_id":1,"body":"third","approved":true},{"id":3,"article_id":1,"body":"second","approved":true}]"#,
    ),
    ("/api/articles/4?with=comments", "comments", r#"[]"#),
    (
        "/api/articles/1?with=all_comments",
        "all_comments",
        r#"[{"id":1,"article_id":1,"body":"first","approved":true},{"id":2,"article_id":1,"body":"spam","approved":false},{"id":3,"article_id":1,"body":"second","approved":true},{"id":4,"article_id":1,"body":"third","approved":true}]"#,
    ),
    (
        "/api/articles/1?with=tags",
        "tags",
        r#"[{"id":1,"name":"rust","pivot":{"position":2}},{"id":3,"name":"web","pivot":{"position":1}}]"#,
    ),
    (
        "/api/articles/1?with=author{name},%20tags",
        "",
        r#"{"id":1,"author_id":1,"title":"Rust","deleted_at":null,"author":{"name":"Ada"},"tags":[{"id":1,"name":"rust","pivot":{"position":2}},{"id":3,"name":"web","pivot":{"position":1}}]}"#,
    ),
    ("/api/articles/1?with=", "", r#"{"id":1,"author_id":1,"title":"Rust","deleted_at":null}"#),
    (
        "/api/articles?with=author",
        "list",
        r#"[{"title":"Rust","author":{"id":1,"name":"Ada","role_id":1}},{"title":"SQL","author":{"id":1,"name":"Ada","role_id":1}},{"title":"Anonymous","author":null}]"#,
    ),
    (
        "/api/authors/1?with=articles",
        "articles",
        r#"[{"id":1,"author_id":1,"title":"Rust","deleted_at":null},{"id":2,"author_id":1,"title":"SQL","deleted_at":null}]"#,
    ),
    // errors
    (
        "/api/articles/1?with=editor",
        "error",
        r#"400 include.unknown: `with` names a relation this endpoint does not include. {}"#,
    ),
    (
        "/api/articles/1?with=author{email}",
        "error",
        r#"400 include.field_not_allowed: The field `email` cannot be selected in `author`. {"field":"email","relation":"author"}"#,
    ),
    (
        "/api/articles/1?with=author{nope}",
        "error",
        r#"400 include.unknown: `with` names something `author` does not have. {"relation":"author"}"#,
    ),
    (
        "/api/articles/1?with=author{role{title}}",
        "error",
        r#"400 include.field_not_allowed: The field `title` cannot be selected in `role`. {"field":"title","relation":"role"}"#,
    ),
    (
        "/api/articles/1?with=author{name{x}}",
        "error",
        r#"400 include.unknown: `with` names something `author` does not have. {"relation":"author"}"#,
    ),
    (
        "/api/articles/1?with=author,author",
        "error",
        r#"400 include.duplicate: `author` is requested twice in with. {"relation":"author"}"#,
    ),
    ("/api/articles/1?with=author{name,name}", "author", r#"{"name":"Ada"}"#),
    ("/api/articles/1?with=author{", "error", r#"400 include.syntax: The `with` parameter is not valid. {}"#),
    ("/api/articles/1?with=author}", "error", r#"400 include.syntax: The `with` parameter is not valid. {}"#),
    ("/api/articles/1?with=author.role", "error", r#"400 include.syntax: The `with` parameter is not valid. {}"#),
    (
        "/api/authors/all?with=articles",
        "error",
        r#"400 query.not_enabled: The `with` parameter is not enabled on this endpoint. {"param":"with"}"#,
    ),
];

async fn answer(client: &TestClient, path: &str, part: &str) -> String {
    let r = client.get(path).await;
    if part == "error" {
        return format!(
            "{} {}: {} {}",
            r.status,
            r.body["code"].as_str().unwrap_or("?"),
            r.body["message"].as_str().unwrap_or("?"),
            r.body["params"]
        );
    }
    assert_eq!(r.status, 200, "{path}: {}", r.text);
    let shown: Value = match part {
        "" => r.body.clone(),
        "list" => Value::Array(
            r.body["data"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|a| serde_json::json!({ "title": a["title"], "author": a["author"] }))
                .collect(),
        ),
        key => r.body[key].clone(),
    };
    shown.to_string()
}

#[tokio::test]
async fn every_include_example_of_the_reference() {
    each_backend(ddl, |t| async move {
        seed(&t).await;
        let client = app(&t);
        let mut wrong = Vec::new();
        for (path, part, want) in CASES {
            let got = answer(&client, path, part).await;
            if got != *want {
                wrong.push(format!("{path} [{part}]\n    want: {want}\n    got:  {got}"));
            }
        }
        let path = "/api/articles/1?with=all_comments";
        let got = answer(&client.with_header("x-approved-only", "yes"), path, "all_comments").await;
        let want = r#"[{"id":1,"article_id":1,"body":"first","approved":true},{"id":3,"article_id":1,"body":"second","approved":true},{"id":4,"article_id":1,"body":"third","approved":true}]"#;
        if got != want {
            wrong.push(format!("{path} (x-approved-only: yes)\n    want: {want}\n    got:  {got}"));
        }
        assert!(wrong.is_empty(), "[{}] the reference is out of date:\n{}", t.name, wrong.join("\n"));
        t
    })
    .await;
}

/// The build checks of includes, one per line of the reference.
#[tokio::test]
async fn includes_that_cannot_work_stop_the_build() {
    let cases: Vec<(Include, &str)> = vec![
        (Include::new(ROLE, View::raw(&roles::TABLE)), "KERVAN-E020"),
        (Include::new(AUTHOR, View::raw(&roles::TABLE)), "KERVAN-E021"),
        (Include::new(COMMENTS, View::raw(&comments::TABLE)), "KERVAN-E054"),
        (Include::new(COMMENTS, View::raw(&comments::TABLE)).limit(5000), "KERVAN-E054"),
        (
            Include::new(COMMENTS, View::raw(&comments::TABLE))
                .limit(5)
                .unlimited("both"),
            "KERVAN-E054",
        ),
        (Include::new(COMMENTS, View::raw(&comments::TABLE)).unlimited(" "), "KERVAN-E054"),
        (Include::new(AUTHOR, View::raw(&authors::TABLE)).limit(1), "KERVAN-E054"),
        (Include::new(AUTHOR, View::raw(&authors::TABLE)).where_eq(authors::NAME, 5), "KERVAN-E053"),
        (Include::new(AUTHOR, View::raw(&authors::TABLE)).where_eq(comments::APPROVED, true), "KERVAN-E053"),
        (Include::new(AUTHOR, View::raw(&authors::TABLE)).pivot([article_tags::POSITION]), "KERVAN-E090"),
        (
            Include::new(TAGS, View::raw(&tags::TABLE))
                .pivot([comments::BODY])
                .unlimited("few"),
            "KERVAN-E090",
        ),
    ];
    for (include, code) in cases {
        let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
        api.resource("articles", &articles::TABLE)
            .show()
            .include_spec(include);
        let errors = api.build().err().expect("build must fail");
        assert_eq!(errors.codes(), [code], "{errors}");
    }
    let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
    let show = api.resource("articles", &articles::TABLE).show();
    show.include(AUTHOR, View::raw(&authors::TABLE));
    show.include(AUTHOR, View::raw(&authors::TABLE));
    let errors = api.build().err().expect("build must fail");
    assert_eq!(errors.codes(), ["KERVAN-E020"], "{errors}");
}
