use sea_query::{PostgresQueryBuilder, SqliteQueryBuilder};
use serde_json::Value;

use super::Scope;
use crate::db::Backend;
use crate::query::{Op, SelectQuery};
use crate::schema::{Column, ColumnType, Table};
use crate::search::SearchFilter;

const ID: Column = Column::new("shifts", "id", ColumnType::BigInt);
const EMPLOYEE_ID: Column = Column::new("shifts", "employee_id", ColumnType::BigInt);
const DEPARTMENT_ID: Column = Column::new("shifts", "department_id", ColumnType::BigInt).nullable();
const NOTE: Column = Column::new("shifts", "note", ColumnType::Text).nullable();
const PAY: Column = Column::new("shifts", "pay", ColumnType::Numeric);
static TABLE: Table = Table::new("shifts", ID, &[ID, EMPLOYEE_ID, DEPARTMENT_ID, NOTE, PAY]);

const DEPT_ID: Column = Column::new("departments", "id", ColumnType::BigInt);
const MANAGER_ID: Column = Column::new("departments", "manager_id", ColumnType::BigInt).nullable();
const DEPT_NAME: Column = Column::new("departments", "name", ColumnType::Text);

fn text(scope: Scope) -> Option<String> {
    scope
        .condition(&TABLE, Backend::Postgres)
        .unwrap()
        .map(|(_, text)| text)
}

/// The SQL text, with values bound (`$1`, `?`), never written into it.
fn sql(scope: &Scope, backend: Backend) -> String {
    let mut query = SelectQuery::new(&TABLE);
    scope.narrow(&mut query, backend).unwrap();
    let stmt = query.select_stmt();
    match backend {
        Backend::Postgres => stmt.build(PostgresQueryBuilder).0,
        _ => stmt.build(SqliteQueryBuilder).0,
    }
}

fn mine_or_managed(me: i64) -> Scope {
    Scope::any([
        Scope::where_eq(EMPLOYEE_ID, me),
        Scope::where_in_select(DEPARTMENT_ID, DEPT_ID, Scope::where_eq(MANAGER_ID, me)),
    ])
}

#[test]
fn simple_scopes_keep_their_text() {
    assert_eq!(text(Scope::all()), None);
    assert_eq!(text(Scope::none()).unwrap(), "scope: no row");
    assert_eq!(text(Scope::where_eq(EMPLOYEE_ID, 7)).unwrap(), "scope: shifts.employee_id = 7");
    assert_eq!(
        text(Scope::where_in(EMPLOYEE_ID, [1, 2]).and_eq(ID, 3)).unwrap(),
        "scope: shifts.employee_id in (1, 2) AND shifts.id = 3"
    );
    assert_eq!(text(Scope::where_eq(DEPARTMENT_ID, Value::Null)).unwrap(), "scope: shifts.department_id is null");
}

#[test]
fn or_and_a_subquery_are_one_statement() {
    assert_eq!(
        text(mine_or_managed(7)).unwrap(),
        "scope: shifts.employee_id = 7 OR shifts.department_id IN \
         (SELECT departments.id FROM departments WHERE departments.manager_id = 7)"
    );
    assert_eq!(
        sql(&mine_or_managed(7), Backend::Postgres),
        r#"SELECT "shifts"."id", "shifts"."employee_id", "shifts"."department_id", "shifts"."note", "shifts"."pay" FROM "shifts" WHERE "shifts"."employee_id" = $1 OR "shifts"."department_id" IN (SELECT "departments"."id" FROM "departments" WHERE "departments"."manager_id" = $2)"#
    );
}

#[test]
fn groups_nest_with_parentheses() {
    let scope = Scope::where_not_null(NOTE)
        .and(Scope::any([Scope::where_eq(EMPLOYEE_ID, 1), Scope::where_gt(ID, 10).and(Scope::where_lte(ID, 20))]));
    assert_eq!(
        text(scope).unwrap(),
        "scope: shifts.note is not null AND (shifts.employee_id = 1 OR (shifts.id > 10 AND shifts.id <= 20))"
    );
}

#[test]
fn every_operator_has_a_builder() {
    assert_eq!(text(Scope::where_ne(EMPLOYEE_ID, 1)).unwrap(), "scope: shifts.employee_id <> 1");
    assert_eq!(text(Scope::where_ne(NOTE, Value::Null)).unwrap(), "scope: shifts.note is not null");
    assert_eq!(text(Scope::where_gte(ID, 2)).unwrap(), "scope: shifts.id >= 2");
    assert_eq!(text(Scope::where_lt(ID, 2)).unwrap(), "scope: shifts.id < 2");
    assert_eq!(text(Scope::where_between(ID, 1, 5)).unwrap(), "scope: shifts.id between [1, 5]");
    assert_eq!(text(Scope::where_not_between(ID, 1, 5)).unwrap(), "scope: shifts.id not between [1, 5]");
    assert_eq!(text(Scope::where_not_in(ID, [1, 2])).unwrap(), "scope: shifts.id not in (1, 2)");
    assert_eq!(text(Scope::where_like(NOTE, "a*")).unwrap(), "scope: shifts.note like \"a*\"");
    assert_eq!(text(Scope::where_not_like(NOTE, "a*")).unwrap(), "scope: shifts.note not like \"a*\"");
    assert_eq!(text(Scope::where_ilike(NOTE, "a*")).unwrap(), "scope: shifts.note ilike \"a*\"");
    assert!(sql(&Scope::where_like(NOTE, "50%*"), Backend::Sqlite).contains(r"LIKE ? ESCAPE '\'"));
}

#[test]
fn all_and_none_fold_away() {
    let own = || Scope::where_eq(EMPLOYEE_ID, 1);
    assert!(Scope::any([own(), Scope::all()]).is_all());
    assert_eq!(Scope::any([Scope::none(), own()]), own());
    assert!(Scope::any(Vec::<Scope>::new()).is_none());
    assert!(Scope::every([own(), Scope::none()]).is_none());
    assert_eq!(Scope::every([Scope::all(), own()]), own());
    assert!(Scope::every(Vec::<Scope>::new()).is_all());
    assert!(Scope::where_in(ID, Vec::<i64>::new()).is_none());
    assert!(Scope::where_not_in(ID, Vec::<i64>::new()).is_all());
    assert!(Scope::where_in_select(DEPARTMENT_ID, DEPT_ID, Scope::none()).is_none());
    assert!(Scope::where_not_in_select(DEPARTMENT_ID, DEPT_ID, Scope::none()).is_all());
    assert!(Scope::none().and_eq(ID, 1).is_none());
}

#[test]
fn not_in_select_leaves_out_nulls() {
    let scope = Scope::where_not_in_select(DEPARTMENT_ID, DEPT_ID, Scope::all());
    assert_eq!(
        text(scope.clone()).unwrap(),
        "scope: shifts.department_id NOT IN (SELECT departments.id FROM departments WHERE departments.id is not null)"
    );
    assert!(
        sql(&scope, Backend::Sqlite)
            .contains(r#"NOT IN (SELECT "departments"."id" FROM "departments" WHERE "departments"."id" IS NOT NULL)"#)
    );
}

#[test]
fn mistakes_are_a_500_that_names_them() {
    let fails = |scope: Scope, backend: Backend| scope.condition(&TABLE, backend).unwrap_err();
    // a column of another table, a value of the wrong type
    fails(Scope::where_eq(DEPT_ID, 1), Backend::Postgres);
    fails(Scope::where_eq(EMPLOYEE_ID, "seven"), Backend::Postgres);
    // the inner filter must be on the selected column's table
    fails(Scope::where_in_select(DEPARTMENT_ID, DEPT_ID, Scope::where_eq(EMPLOYEE_ID, 1)), Backend::Postgres);
    // the two sides of IN (SELECT ..) must hold the same kind of value
    fails(Scope::where_in_select(DEPARTMENT_ID, DEPT_NAME, Scope::all()), Backend::Postgres);
    // LIKE on a number, ILIKE or a NUMERIC order on SQLite, null where SQL would match nothing
    fails(Scope::where_like(ID, "1*"), Backend::Postgres);
    fails(Scope::where_ilike(NOTE, "a*"), Backend::Sqlite);
    fails(Scope::where_gt(PAY, "1.5"), Backend::Sqlite);
    fails(Scope::where_gt(ID, Value::Null), Backend::Postgres);
    fails(Scope::where_not_in(DEPARTMENT_ID, [Value::from(1), Value::Null]), Backend::Postgres);
    assert!(
        Scope::where_gt(PAY, "1.5")
            .condition(&TABLE, Backend::Postgres)
            .is_ok()
    );
}

#[tokio::test]
async fn the_engine_gets_the_same_tree() {
    // No `where_in_select` here, so the database is never asked.
    let db = crate::db::Db::lazy_for_tests();
    let keys = [ID, EMPLOYEE_ID];
    let scope = Scope::where_eq(EMPLOYEE_ID, 7).or(Scope::where_in(ID, [1, 2]));
    assert_eq!(
        scope
            .engine_filter("shifts", &keys, &db)
            .await
            .unwrap()
            .unwrap(),
        SearchFilter::Any(vec![
            SearchFilter::Cond { column: EMPLOYEE_ID, op: Op::Eq, values: vec![Value::from(7)] },
            SearchFilter::Cond { column: ID, op: Op::In, values: vec![Value::from(1), Value::from(2)] },
        ])
    );
    // not a key, or LIKE: the engine could not keep pages and totals right
    assert!(
        Scope::where_eq(DEPARTMENT_ID, 1)
            .engine_filter("shifts", &keys, &db)
            .await
            .is_err()
    );
    assert!(
        Scope::where_like(NOTE, "a*")
            .engine_filter("shifts", &[NOTE], &db)
            .await
            .is_err()
    );
    assert_eq!(
        Scope::all()
            .engine_filter("shifts", &[], &db)
            .await
            .unwrap(),
        None
    );
}

#[test]
fn a_timestamp_compares_with_rfc_3339_text() {
    const AT: Column = Column::new("shifts", "starts_at", ColumnType::Timestamp);
    static WITH_AT: Table = Table::new("shifts", ID, &[ID, AT]);
    let scope = Scope::where_gte(AT, "2026-01-01T00:00:00Z");
    assert!(scope.condition(&WITH_AT, Backend::Sqlite).is_ok());
    assert!(
        Scope::where_gte(AT, "yesterday")
            .condition(&WITH_AT, Backend::Sqlite)
            .is_err()
    );
}

#[test]
fn an_or_inside_not_in_select_keeps_its_parentheses() {
    let inner = Scope::where_eq(MANAGER_ID, 1).or(Scope::where_eq(MANAGER_ID, 2));
    assert_eq!(
        text(Scope::where_not_in_select(DEPARTMENT_ID, DEPT_ID, inner)).unwrap(),
        "scope: shifts.department_id NOT IN (SELECT departments.id FROM departments \
         WHERE departments.id is not null AND (departments.manager_id = 1 OR departments.manager_id = 2))"
    );
}
