//! The examples of the filter operator reference (the website's "Filter operators" page and
//! llm/queries.md), run on every backend. Each case is one line of the reference: a `q` filter, and
//! the rows it finds or the error it gets. When the filter language changes, this test fails
//! until the reference is updated.

use crate::common::schema::{ddl, users};
use crate::common::{TestDb, each_backend};
use crate::query::urlencode;
use kervan::prelude::*;
use kervan::testing::TestClient;
use serde_json::json;

/// The reference's table: `GET /api/users`, sorted by id.
fn app(t: &TestDb) -> TestClient {
    let mut api = Api::new(AppConfig::default(), t.db.clone(), ());
    api.prefix("/api");
    let resource = api.resource("users", &users::TABLE);
    resource
        .insert()
        .fillable([users::EMAIL, users::NAME, users::AGE, users::CREATED_AT]);
    let list = resource.paginate(PerPage { default: 20, min: 1, max: 20 });
    list.default_sort([asc(users::ID)])
        .filter(users::ID, Ops::SET)
        .filter(users::NAME, Ops::TEXT)
        .filter(users::AGE, Ops::COMPARE)
        .filter(users::AGE, Ops::RANGE)
        .filter(users::AGE, Ops::SET)
        .filter(users::AGE, Ops::NULLS)
        .filter(users::CREATED_AT, Ops::COMPARE)
        .filter(users::CREATED_AT, Ops::RANGE)
        .filter(users::CREATED_AT, Ops::NULLS);
    if t.name != "sqlite" {
        // The same table at /api/people, with the case-insensitive operators (KERVAN-E014 on SQLite).
        api.resource("people", &users::TABLE)
            .paginate(PerPage { default: 20, min: 1, max: 20 })
            .default_sort([asc(users::ID)])
            .filter(users::NAME, Ops::TEXT_CI);
    }
    api.build().expect("build").test_client()
}

/// The rows of the reference, ids 1 to 8.
const ROWS: &[(&str, Option<i64>, Option<&str>)] = &[
    ("Ada", Some(36), Some("2026-01-10T09:00:00Z")),
    ("Grace", Some(85), Some("2026-03-01T12:00:00Z")),
    ("Linus", None, None),
    ("adam", Some(18), Some("2026-02-15T08:30:00Z")),
    ("50% off", Some(50), None),
    ("500 off", Some(60), None),
    ("a_b", Some(25), None),
    ("axb", Some(40), None),
];

async fn seed(client: &TestClient) {
    for (i, (name, age, created_at)) in ROWS.iter().enumerate() {
        let body = json!({ "email": format!("u{i}@x.io"), "name": name, "age": age, "created_at": created_at });
        let r = client.post("/api/users", body).await;
        assert_eq!(r.status, 201, "{}", r.text);
    }
}

/// The names found, joined with ", " (`(none)` for no row), or `400 <code>: <message>`.
async fn run(client: &TestClient, q: &str) -> String {
    run_on(client, "users", q).await
}

async fn run_on(client: &TestClient, path: &str, q: &str) -> String {
    let r = client.get(&format!("/api/{path}?q={}", urlencode(q))).await;
    if r.status != 200 {
        return format!(
            "{} {}: {}",
            r.status,
            r.body["code"].as_str().unwrap_or("?"),
            r.body["message"].as_str().unwrap_or("?")
        );
    }
    let names: Vec<&str> = r.body["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|u| u["name"].as_str())
        .collect();
    if names.is_empty() { "(none)".to_string() } else { names.join(", ") }
}

/// The same on every backend.
const CASES: &[(&str, &str)] = &[
    // = (no suffix)
    (r#"{"age":36}"#, "Ada"),
    (r#"{"name":"Grace"}"#, "Grace"),
    (r#"{"created_at":"2026-01-10T09:00:00Z"}"#, "Ada"),
    (r#"{"created_at":"2026-01-10T10:00:00+01:00"}"#, "Ada"),
    (r#"{"age":"36"}"#, "400 filter.value: Invalid filter value for age: The age must be an integer."),
    (r#"{"age":36.5}"#, "400 filter.value: Invalid filter value for age: The age must be an integer."),
    (
        r#"{"created_at":"2026-01-10"}"#,
        "400 filter.value: Invalid filter value for created_at: The created_at must be an RFC 3339 timestamp.",
    ),
    // null
    (r#"{"age":null}"#, "Linus"),
    (r#"{"created_at":null}"#, "Linus, 50% off, 500 off, a_b, axb"),
    (
        r#"{"name":null}"#,
        "400 filter.operator_not_allowed: The filter `name is null` is not allowed. Allowed on name: =, <>, like, not like",
    ),
    (r#"{"age.$gt":null}"#, "400 filter.null_operator: null is only allowed with = and $not."),
    // $not
    (r#"{"age.$not":36}"#, "Grace, adam, 50% off, 500 off, a_b, axb"),
    (r#"{"name.$not":"Ada"}"#, "Grace, Linus, adam, 50% off, 500 off, a_b, axb"),
    (r#"{"age.$not":null}"#, "Ada, Grace, adam, 50% off, 500 off, a_b, axb"),
    (r#"[{"age.$not":36},{"$or.age":null}]"#, "Grace, Linus, adam, 50% off, 500 off, a_b, axb"),
    // $gt, $gte, $lt, $lte
    (r#"{"age.$gt":50}"#, "Grace, 500 off"),
    (r#"{"age.$gte":50}"#, "Grace, 50% off, 500 off"),
    (r#"{"age.$lt":25}"#, "adam"),
    (r#"{"age.$lte":25}"#, "adam, a_b"),
    (r#"{"age.$gte":18,"age.$lt":40}"#, "Ada, adam, a_b"),
    (r#"{"created_at.$gte":"2026-02-01T00:00:00Z"}"#, "Grace, adam"),
    (r#"{"created_at.$lt":"2026-02-15T08:30:00Z"}"#, "Ada"),
    (
        r#"{"name.$gt":"B"}"#,
        "400 filter.operator_not_allowed: The filter `name >` is not allowed. Allowed on name: =, <>, like, not like",
    ),
    // $in, $notIn
    (r#"{"id.$in":[1,3,99]}"#, "Ada, Linus"),
    (r#"{"id.$in":[2,2,2]}"#, "Grace"),
    (r#"{"age.$notIn":[36,85]}"#, "adam, 50% off, 500 off, a_b, axb"),
    (r#"{"id.$in":[]}"#, "400 filter.in_values: id needs an array of 1 to 100 values."),
    (r#"{"id.$in":5}"#, "400 filter.in_values: id needs an array of 1 to 100 values."),
    (r#"{"id.$in":[1,"2"]}"#, "400 filter.value: Invalid filter value for id: The id must be an integer."),
    // $between, $notBetween
    (r#"{"age.$between":[25,50]}"#, "Ada, 50% off, a_b, axb"),
    (r#"{"age.$between":[50,25]}"#, "(none)"),
    (r#"{"age.$notBetween":[25,50]}"#, "Grace, adam, 500 off"),
    (r#"{"created_at.$between":["2026-01-01T00:00:00Z","2026-02-28T23:59:59Z"]}"#, "Ada, adam"),
    (r#"{"age.$between":[25]}"#, "400 filter.between_values: age needs exactly two values: [from, to]."),
    (r#"{"age.$between":[25,50,75]}"#, "400 filter.between_values: age needs exactly two values: [from, to]."),
    // $like, $notLike
    (r#"{"name.$like":"*off"}"#, "50% off, 500 off"),
    (r#"{"name.$like":"50%*"}"#, "50% off"),
    (r#"{"name.$like":"a_b"}"#, "a_b"),
    (r#"{"name.$like":"G*e"}"#, "Grace"),
    (r#"{"name.$like":"Gra"}"#, "(none)"),
    (r#"{"name.$notLike":"*off"}"#, "Ada, Grace, Linus, adam, a_b, axb"),
    (r#"{"name.$like":5}"#, "400 filter.like_text: name needs a text value."),
    (
        r#"{"age.$like":"3*"}"#,
        "400 filter.operator_not_allowed: The filter `age like` is not allowed. Allowed on age: =, <>, >, >=, <, <=, between, not between, in, not in, is null, is not null",
    ),
    // the shape of the filter
    ("not json", "400 filter.syntax: The `q` parameter is not valid JSON."),
    (r#""age""#, "400 filter.shape: The filter must be a JSON object or array."),
    ("[]", "400 filter.empty_group: A filter group is empty."),
    ("[[[[[[[{}]]]]]]]", "400 filter.too_deep: The filter is nested too deeply (more than 6 levels)."),
    (
        r#"{"age":36,"$or.name":"Grace","id.$in":[1]}"#,
        "400 filter.ambiguous: Ambiguous filter: AND and OR are mixed at the same level. Group conditions with arrays, e.g. [{\"a\":1},[{\"$or.b\":2},{\"c\":3}]]",
    ),
    (r#"{"name; DROP TABLE users":1}"#, "400 filter.field_name: A filter field name is not valid."),
    // unknown operators and fields
    (r#"{"age.$eq":36}"#, "400 filter.unknown_operator: The filter uses an unknown operator."),
    (r#"{"email":"u0@x.io"}"#, "400 filter.not_allowed: Filtering on this field is not allowed on this endpoint."),
    (r#"{"nope":1}"#, "400 filter.unknown: The filter names a column the table does not have."),
];

/// `$like` and `=` on text follow the database's comparison: (q, sqlite, postgres, mysql).
const BY_BACKEND: &[(&str, &str, &str, &str)] =
    &[(r#"{"name.$like":"ada*"}"#, "Ada, adam", "adam", "Ada, adam"), (r#"{"name":"ada"}"#, "(none)", "(none)", "Ada")];

/// `$iLike` and `$notILike`: PostgreSQL and MySQL (SQLite refuses them at build, KERVAN-E014).
const CASE_INSENSITIVE: &[(&str, &str)] = &[
    (r#"{"name.$iLike":"ADA*"}"#, "Ada, adam"),
    (r#"{"name.$iLike":"*OFF"}"#, "50% off, 500 off"),
    (r#"{"name.$notILike":"a*"}"#, "Grace, Linus, 50% off, 500 off"),
    (r#"{"name.$iLike":"A_B"}"#, "a_b"),
    (r#"{"name.$iLike":7}"#, "400 filter.like_text: name needs a text value."),
];

#[tokio::test]
async fn every_filter_example_of_the_reference() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        seed(&client).await;
        let mut wrong = Vec::new();
        let mut check = |q: &str, want: &str, got: String| {
            if got != want {
                wrong.push(format!("{q}\n    want: {want}\n    got:  {got}"));
            }
        };
        for (q, want) in CASES {
            check(q, want, run(&client, q).await);
        }
        for (q, sqlite, postgres, mysql) in BY_BACKEND {
            let want = match t.name {
                "sqlite" => sqlite,
                "postgres" => postgres,
                _ => mysql,
            };
            check(q, want, run(&client, q).await);
        }
        if t.name != "sqlite" {
            for (q, want) in CASE_INSENSITIVE {
                check(q, want, run_on(&client, "people", q).await);
            }
        }
        assert!(wrong.is_empty(), "[{}] the reference is out of date:\n{}", t.name, wrong.join("\n"));
        t
    })
    .await;
}

/// 40 conditions are fine, 41 are refused.
#[tokio::test]
async fn a_filter_has_at_most_40_conditions() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        seed(&client).await;
        let conditions = |n: usize| {
            let list: Vec<String> = (0..n)
                .map(|i| format!(r#"{{"age.$not":{}}}"#, 1000 + i))
                .collect();
            format!("[{}]", list.join(","))
        };
        assert_eq!(run(&client, &conditions(40)).await, "Ada, Grace, adam, 50% off, 500 off, a_b, axb");
        assert_eq!(
            run(&client, &conditions(41)).await,
            "400 filter.too_many: The filter has too many conditions (more than 40)."
        );
        t
    })
    .await;
}

/// A list of 101 values is refused; 100 are fine.
#[tokio::test]
async fn in_takes_at_most_100_values() {
    each_backend(ddl, |t| async move {
        let client = app(&t);
        seed(&client).await;
        let list = |n: i64| json!({ "id.$in": (1..=n).collect::<Vec<_>>() }).to_string();
        assert_eq!(run(&client, &list(100)).await, "Ada, Grace, Linus, adam, 50% off, 500 off, a_b, axb");
        assert_eq!(run(&client, &list(101)).await, "400 filter.in_values: id needs an array of 1 to 100 values.");
        t
    })
    .await;
}
