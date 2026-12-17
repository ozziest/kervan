use crate::endpoints::Nested;

/// `--explain` detail of one relation's write.
pub(crate) fn describe<S: 'static>(nested: &Nested<S>) -> String {
    let relation = nested.relation;
    let target = relation.pivot.map_or(nested.view.table.name, |p| p.table());
    let mut detail = format!("INSERT INTO {target} · {} · {}", nested.modes(), relation.describe());
    if let Some(columns) = &nested.create {
        let names: Vec<&str> = columns.iter().map(|c| c.name).collect();
        detail.push_str(&format!(" · create [{}]", names.join(", ")));
    }
    if let Some(max) = nested.max_items {
        detail.push_str(&format!(" · at most {max}"));
    }
    if let Some(change) = nested.change {
        detail.push_str(&format!(" · on update: {}", change.name()));
    }
    if let Some(key) = nested.key {
        detail.push_str(&format!(" · key {}", key.describe()));
    }
    if let Some(column) = nested.position {
        detail.push_str(&format!(" · position {}", column.name));
    }
    detail
}

/// The steps of one relation's write, as `--explain` lists them: `nested.<name>`, then its row
/// hooks (`before_each` once, though it runs for every row).
pub(crate) fn write_steps<S: Send + Sync + 'static>(
    nested: &Nested<S>,
    action: crate::policy::Action,
    policies: &crate::policy::Policies,
) -> Vec<crate::handlers::shared::Step> {
    let mut steps = vec![crate::handlers::shared::Step::new(format!("nested.{}", nested.name()), describe(nested))];
    // `before_remove` runs on update / patch when `.replace()` / `.sync()` removes stored rows.
    let removes = action == crate::policy::Action::Update
        && matches!(
            nested.change,
            Some(crate::endpoints::nested::Change::Replace | crate::endpoints::nested::Change::Sync)
        );
    let has_many = nested.relation.pivot.is_none();
    if removes {
        steps.extend(crate::handlers::shared::slot_steps(&nested.before_remove));
        if has_many {
            steps.extend(policies.steps(nested.view.table.name, crate::policy::Action::Delete));
        }
    }
    steps.extend(crate::handlers::shared::slot_steps(&nested.before_each));
    steps.extend(crate::handlers::shared::slot_steps(&nested.before_write));
    // `.sync()`: a row that names a stored row is updated after its update policy.
    if action == crate::policy::Action::Update
        && nested.change == Some(crate::endpoints::nested::Change::Sync)
        && nested.kind == crate::schema::RelationKind::HasMany
    {
        steps.extend(policies.steps(nested.view.table.name, crate::policy::Action::Update));
    }
    steps.extend(crate::handlers::shared::slot_steps(&nested.after_write));
    steps
}

/// The `.input(hook)` step of each relation that has one.
pub(crate) fn input_steps<S>(list: &[Nested<S>]) -> Vec<crate::handlers::shared::Step> {
    list.iter()
        .filter_map(|n| {
            n.input.as_ref().map(|input| {
                crate::handlers::shared::Step::new(
                    format!("nested.{}.input", n.name()),
                    format!("body `{}` → its type → ▸ {}", n.key_in_body(), input.hook),
                )
            })
        })
        .collect()
}
