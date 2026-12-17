//! Build checks of `insert().nested(..)` (KERVAN-E117, E121, E122, E124), plus the usual form
//! checks (E004, E010, E011) on each relation's `.create([..])` and `.validation(..)`; and of
//! `insert().key(..)` (KERVAN-E118), and the update modes of `update()` / `patch()` (KERVAN-E119,
//! E120).

use crate::endpoints::{Key, Nested};
use crate::error::BuildError;
use crate::form::Form;
use crate::schema::{Column, ColumnType, RelationKind, Table};

const MAX_ITEMS: usize = 1000;

pub(crate) fn nested<S>(at: &str, table: &Table, parent: &Form, list: &[Nested<S>], errors: &mut Vec<BuildError>) {
    let mut names: Vec<&str> = Vec::new();
    for nested in list {
        let relation = nested.relation;
        let here = format!("{at} · nested {}", relation.name);
        let mut e121 = |problem: String, fix: &str| errors.push(BuildError::new("KERVAN-E121", &here, problem, fix));

        if names.contains(&relation.name) {
            e121(format!("nested: `{}` is written twice.", relation.name), "remove one of the .nested(..) calls.");
        }
        names.push(relation.name);
        if nested.body_key.is_some() && names.contains(&nested.key_in_body()) {
            e121(
                format!("nested: body key `{}` is used twice.", nested.key_in_body()),
                "give each relation its own .body_key(..).",
            );
        }
        if let Some(key) = nested.body_key {
            names.push(key);
        }
        if relation.local.table != table.name {
            e121(
                format!(
                    "nested: relation `{}` ({}) does not start at {}.",
                    relation.name,
                    relation.describe(),
                    table.name
                ),
                "use a relation whose first column is of this endpoint's table.",
            );
            continue;
        }
        if relation.kind != nested.kind {
            e121(
                format!(
                    "nested: relation `{}` is {}, but it is written with Nested::{}.",
                    relation.name,
                    kind_name(relation.kind),
                    kind_name(nested.kind)
                ),
                &format!("use Nested::{}(..).", kind_name(relation.kind)),
            );
            continue;
        }
        let related = relation.remote.table;
        if nested.view.table.name != related {
            e121(
                format!(
                    "nested: the view is for table {}, but `{}` writes {related}.",
                    nested.view.table.name, relation.name
                ),
                &format!("use a View::new(&{related}::TABLE) view."),
            );
            continue;
        }
        if parent
            .fillable_columns()
            .iter()
            .any(|c| c.name == nested.key_in_body())
        {
            e121(
                format!(
                    "nested: `{}` is also a fillable column of {}: one body key cannot be both.",
                    nested.key_in_body(),
                    table.name
                ),
                "rename the relation, or give it another .body_key(..).",
            );
        }
        let modes_ok = match nested.kind {
            RelationKind::HasOne => nested.create.is_some() || nested.link,
            RelationKind::HasMany => (nested.create.is_some() || nested.input.is_some()) && !nested.link,
            RelationKind::Through => nested.create.is_none() && nested.link,
        };
        if !modes_ok {
            let fix = match nested.kind {
                RelationKind::HasOne => "add .create([..]), .link(), or both (.create([..]).or_link()).",
                RelationKind::HasMany => {
                    "a has_many nested writes new rows only: use .create([..]) (or .input(hook)) without .link()."
                }
                RelationKind::Through => {
                    "a through nested links existing rows only: use .link() without .create([..])."
                }
            };
            e121(format!("nested: `{}` cannot be written in mode `{}`.", relation.name, nested.modes()), fix);
        }

        let here = format!("{at} · nested {}", relation.name);
        match (nested.kind, nested.max_items) {
            (RelationKind::HasOne, Some(_)) => errors.push(BuildError::new(
                "KERVAN-E122",
                &here,
                format!("nested: `{}` is has_one, so .max_items(..) means nothing.", relation.name),
                "remove .max_items(..).",
            )),
            (RelationKind::HasOne, None) => {}
            (_, None) => errors.push(BuildError::new(
                "KERVAN-E122",
                &here,
                format!("nested: `{}` takes a list, but says nothing about its size.", relation.name),
                "add .max_items(n) (1 to 1000): a body may then send at most n items.",
            )),
            (_, Some(n)) if n == 0 || n > MAX_ITEMS => errors.push(BuildError::new(
                "KERVAN-E122",
                &here,
                format!("nested: .max_items({n}) on `{}` is out of range.", relation.name),
                "use 1 to 1000.",
            )),
            _ => {}
        }

        if !nested.pivot_timestamps.is_empty() {
            match relation.pivot {
                None => errors.push(BuildError::new(
                    "KERVAN-E124",
                    &here,
                    format!("nested: .pivot_timestamps(..) on `{}`, which has no pivot table.", relation.name),
                    "remove .pivot_timestamps(..): only a through relation writes pivot rows.",
                )),
                Some(pivot) => {
                    for column in &nested.pivot_timestamps {
                        let link =
                            *column == pivot.local || *column == pivot.remote || relation.fixed.contains(*column);
                        if column.table != pivot.table() || link || column.ty != crate::schema::ColumnType::Timestamp {
                            errors.push(BuildError::new(
                                "KERVAN-E124",
                                &here,
                                format!(
                                    "nested: .pivot_timestamps(..) of `{}` lists {}, which is not a timestamp column of {} other than its two link columns and its fixed columns.",
                                    relation.name,
                                    column.qualified(),
                                    pivot.table()
                                ),
                                "list timestamp columns of the pivot table only.",
                            ));
                        }
                    }
                }
            }
        }

        row_steps(&here, nested, errors);

        let Some(columns) = &nested.create else { continue };
        let fk = match nested.kind {
            RelationKind::HasMany => Some(relation.remote),
            _ => None,
        };
        for column in columns {
            if relation.fixed.contains(*column) {
                errors.push(BuildError::new(
                    "KERVAN-E124",
                    &here,
                    format!(
                        "nested: .create([..]) of `{}` lists {}, a fixed column of the relation ({}); Kervan sets it.",
                        relation.name,
                        column.qualified(),
                        relation.describe()
                    ),
                    format!("remove {} from .create([..]): the relation decides its value.", column.name),
                ));
            }
            if Some(*column) == fk {
                errors.push(BuildError::new(
                    "KERVAN-E124",
                    &here,
                    format!(
                        "nested: .create([..]) of `{}` lists {}, the foreign key Kervan sets to the new {} row.",
                        relation.name,
                        column.qualified(),
                        table.name
                    ),
                    format!("remove {} from .create([..]): the client cannot choose the parent.", column.name),
                ));
            }
        }
        let mut form = Form::new().fillable(columns.iter().copied());
        if let Some(rules) = &nested.rules {
            form = form.validation(rules.clone());
        }
        super::checks::form(&here, nested.view.table, &form, errors);
        if let Some((created, updated)) = nested.timestamps {
            super::checks::timestamp_column(&here, nested.view.table, "timestamps", created, errors);
            super::checks::timestamp_column(&here, nested.view.table, "timestamps", updated, errors);
        }
    }
}

fn kind_name(kind: RelationKind) -> &'static str {
    match kind {
        RelationKind::HasOne => "has_one",
        RelationKind::HasMany => "has_many",
        RelationKind::Through => "through",
    }
}

/// KERVAN-E117: `.pivot(..)`, `.key(..)`, `.position(..)` and the row hooks must fit the relation.
fn row_steps<S>(here: &str, nested: &Nested<S>, errors: &mut Vec<BuildError>) {
    let name = nested.relation.name;
    let mut e117 = |problem: String, fix: String| errors.push(BuildError::new("KERVAN-E117", here, problem, fix));

    if let Some(table) = nested.pivot_table {
        match nested.relation.pivot {
            None => e117(
                format!("nested: .pivot(&{}::TABLE) on `{name}`, which has no pivot table.", table.name),
                "remove .pivot(..): only a through relation writes pivot rows.".into(),
            ),
            Some(pivot) if pivot.table() != table.name => e117(
                format!("nested: .pivot(&{}::TABLE) on `{name}`, whose pivot table is {}.", table.name, pivot.table()),
                format!("use .pivot(&{}::TABLE).", pivot.table()),
            ),
            Some(_) => {}
        }
    }
    // The table the row steps write to.
    let target = match nested.kind {
        RelationKind::Through => match nested.pivot_table {
            Some(table) => Some(table),
            None => {
                if nested.has_row_steps() {
                    e117(
                        format!(
                            "nested: `{name}` writes pivot rows, but .key / .position / its hooks need the pivot table."
                        ),
                        format!("add .pivot(&{}::TABLE).", nested.relation.pivot.map_or("<pivot>", |p| p.table())),
                    );
                }
                None
            }
        },
        RelationKind::HasOne if nested.create.is_none() => {
            if nested.has_row_steps() {
                e117(
                    format!(
                        "nested: `{name}` only links: it writes no row, so .key / .position / its hooks never run."
                    ),
                    "remove them, or add .create([..]).".into(),
                );
            }
            None
        }
        _ => Some(nested.view.table),
    };
    let Some(target) = target else { return };
    let created = nested.create.as_deref().unwrap_or(&[]);

    if let Some(key) = nested.key {
        let column = target.primary_key;
        if !key.fits(column.ty) {
            e117(
                format!("nested: .key({}) on `{name}`, but {} is {:?}.", key.describe(), column.qualified(), column.ty),
                "use a uuid or text key column, or let the database make the key.".into(),
            );
        }
        if created.contains(&column) {
            e117(
                format!("nested: .create([..]) of `{name}` lists {}, which .key(..) generates.", column.qualified()),
                format!("remove {} from .create([..]).", column.name),
            );
        }
    }
    if let Some(column) = nested.position {
        if nested.kind == RelationKind::HasOne {
            e117(
                format!("nested: .position(..) on `{name}`, a has_one: one row has no place in a list."),
                "remove .position(..).".into(),
            );
        } else if column.table != target.name || !matches!(column.ty, ColumnType::Integer | ColumnType::BigInt) {
            e117(
                format!(
                    "nested: .position({}) on `{name}` is not an integer column of {}.",
                    column.qualified(),
                    target.name
                ),
                format!("use an integer column of {}.", target.name),
            );
        }
        if created.contains(&column) {
            e117(
                format!("nested: .create([..]) of `{name}` lists {}, which .position(..) sets.", column.qualified()),
                format!("remove {} from .create([..]).", column.name),
            );
        }
    }
}

/// KERVAN-E118: `insert().key(..)` on a key the client may send, or of a type it cannot fill.
pub(crate) fn endpoint_key(at: &str, table: &Table, form: &Form, key: Key, errors: &mut Vec<BuildError>) {
    let column: Column = table.primary_key;
    if !key.fits(column.ty) {
        errors.push(BuildError::new(
            "KERVAN-E118",
            at,
            format!(".key({}) on {}, but {} is {:?}.", key.describe(), table.name, column.qualified(), column.ty),
            "use a uuid or text key column, or let the database make the key.",
        ));
    }
    let ruled = form
        .rules()
        .is_some_and(|rules| rules.columns().any(|c| c == column));
    if form.fillable_columns().contains(&column) || ruled {
        errors.push(BuildError::new(
            "KERVAN-E118",
            at,
            format!(".key(..) generates {}, but it is also fillable or validated.", column.qualified()),
            format!("remove {} from .fillable([..]) and its rules: the client never sends the key.", column.name),
        ));
    }
}

/// KERVAN-E119: on update / patch, a has_many or through relation must say what happens to the
/// stored rows. KERVAN-E120: `.sync()` updates rows by key, so only a has_many that creates.
pub(crate) fn change_modes<S>(at: &str, list: &[Nested<S>], errors: &mut Vec<BuildError>) {
    use crate::endpoints::nested::Change;
    for nested in list {
        let here = format!("{at} · nested {}", nested.relation.name);
        let name = nested.relation.name;
        match (nested.kind, nested.change) {
            (RelationKind::HasOne, Some(change)) => errors.push(BuildError::new(
                "KERVAN-E119",
                &here,
                format!("nested: .{}() on `{name}`, a has_one: it always sets the one row.", change.name()),
                "remove it.",
            )),
            (RelationKind::HasOne, None) => {}
            (_, None) => errors.push(BuildError::new(
                "KERVAN-E119",
                &here,
                format!("nested: `{name}` on an update says nothing about the rows already stored."),
                "add .replace() (the sent list takes their place), .append() (added to them) or, for a has_many, .sync() (by key).",
            )),
            (RelationKind::Through, Some(Change::Sync)) => errors.push(BuildError::new(
                "KERVAN-E120",
                &here,
                format!("nested: .sync() on `{name}`, a through relation: links have no fields to update."),
                "use .replace(): the sent keys become the links.",
            )),
            _ => {}
        }
        if nested.relation.pivot.is_some() && nested.pivot_table.is_none() && !nested.before_remove.is_empty() {
            errors.push(BuildError::new(
                "KERVAN-E117",
                &here,
                format!("nested: .before_remove(..) on `{name}` needs the pivot rows."),
                format!("add .pivot(&{}::TABLE).", nested.relation.pivot.map_or("<pivot>", |p| p.table())),
            ));
        }
    }
}
