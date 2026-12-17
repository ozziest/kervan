//! Build checks of `insert().nested(..)` (KERVAN-E121, E122, E124), plus the usual form checks
//! (E004, E010, E011) on each relation's `.create([..])` and `.validation(..)`.

use crate::endpoints::Nested;
use crate::error::BuildError;
use crate::form::Form;
use crate::schema::{RelationKind, Table};

const MAX_ITEMS: usize = 1000;

pub(crate) fn nested(at: &str, table: &Table, parent: &Form, list: &[Nested], errors: &mut Vec<BuildError>) {
    let mut names: Vec<&str> = Vec::new();
    for nested in list {
        let relation = nested.relation;
        let here = format!("{at} · nested {}", relation.name);
        let mut e121 = |problem: String, fix: &str| errors.push(BuildError::new("KERVAN-E121", &here, problem, fix));

        if names.contains(&relation.name) {
            e121(format!("nested: `{}` is written twice.", relation.name), "remove one of the .nested(..) calls.");
        }
        names.push(relation.name);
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
            .any(|c| c.name == relation.name)
        {
            e121(
                format!(
                    "nested: `{}` is also a fillable column of {}: one body key cannot be both.",
                    relation.name, table.name
                ),
                "rename the relation.",
            );
        }
        let modes_ok = match nested.kind {
            RelationKind::HasOne => nested.create.is_some() || nested.link,
            RelationKind::HasMany => nested.create.is_some() && !nested.link,
            RelationKind::Through => nested.create.is_none() && nested.link,
        };
        if !modes_ok {
            let fix = match nested.kind {
                RelationKind::HasOne => "add .create([..]), .link(), or both (.create([..]).or_link()).",
                RelationKind::HasMany => "a has_many nested writes new rows only: use .create([..]) without .link().",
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
