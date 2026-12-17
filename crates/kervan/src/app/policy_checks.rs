//! Build checks of `Api::actor(..)` and `Api::policy(..)` (KERVAN-E109 to E114), and handing the
//! policies to every endpoint.

use std::any::TypeId;

use super::route::Route;
use crate::endpoints::EndpointDef;
use crate::error::BuildError;
use crate::policy::{PendingActor, PendingPolicy, Policies};

/// Before the routes: one actor loader (E112), its type matches every policy's (E112), one
/// policy per table (E113), column rules on the policy's own table (E110).
pub(crate) fn setup<S>(actors: &[PendingActor<S>], policies: &[PendingPolicy<S>]) -> Vec<BuildError> {
    let mut errors = Vec::new();
    if actors.len() > 1 {
        errors.push(BuildError::new(
            "KERVAN-E112",
            "actor",
            format!("api.actor(..) is called {} times: {}", actors.len(), names(actors.iter().map(|a| a.name))),
            "keep one api.actor(..): a request has one actor.",
        ));
    }
    let actor = actors.first();
    for (i, policy) in policies.iter().enumerate() {
        let at = format!("policy {}", policy.table.name);
        if policies[..i]
            .iter()
            .any(|p| p.table.name == policy.table.name)
        {
            errors.push(BuildError::new(
                "KERVAN-E113",
                at.clone(),
                format!("table `{}` has two policies", policy.table.name),
                "keep one `api.policy(..)` per table; put every rule in one `Policy::new(..)`.",
            ));
        }
        let (type_id, type_name) = policy.actor;
        if type_id != TypeId::of::<()>() {
            match actor {
                None => errors.push(BuildError::new(
                    "KERVAN-E112",
                    at.clone(),
                    format!(
                        "the policy of `{}` reads the actor `{type_name}`, but the app has no api.actor(..)",
                        policy.table.name
                    ),
                    "add `api.actor(load)` with a function that returns this type, or use `Policy<AppState, ()>`.",
                )),
                Some(actor) if actor.type_id != type_id => errors.push(BuildError::new(
                    "KERVAN-E112",
                    at.clone(),
                    format!(
                        "the policy of `{}` reads the actor `{type_name}`, but api.actor(..) returns `{}`",
                        policy.table.name, actor.type_name
                    ),
                    "use the same actor type in every Policy<_, A> and in api.actor(..).",
                )),
                _ => {}
            }
        }
        for (column, _) in &policy.names.columns {
            if column.table != policy.table.name {
                errors.push(BuildError::new(
                    "KERVAN-E110",
                    at.clone(),
                    format!(
                        "write_column({}.{}) in the policy of `{}`: the column is of another table",
                        column.table, column.name, policy.table.name
                    ),
                    "a policy guards the columns of its own table; move the rule to the policy of that table.",
                ));
            }
        }
    }
    errors
}

/// Gives every endpoint the policies (none with `.skip_policy`), and checks that each write on a
/// table with a policy is covered (E109), that no column rule is dead (E111), that
/// `.skip_policy(..)` is meaningful (E113) and that `.can(..)` has rules to ask (E114).
pub(crate) fn routes<S>(routes: &mut [Route<S>], policies: &Policies) -> Vec<BuildError> {
    let mut errors = Vec::new();
    let mut fillable: Vec<(&'static str, &'static str)> = Vec::new();
    for route in routes.iter_mut() {
        let Some(info) = route.info else { continue };
        let at = format!("{} {}", route.method, route.path);
        let table = route.endpoint.table_written(&info);
        let action = route.endpoint.policy_action();
        let kind = route.endpoint.kind();
        let writes = action.is_some() || matches!(route.endpoint, EndpointDef::Upsert(_) | EndpointDef::Link(_));
        fillable.extend(route.endpoint.fillable().iter().map(|c| (c.table, c.name)));
        let policy = policies.get(table);
        let Some((slot, skip, can)) = route.endpoint.policy_mut() else { continue };

        match (skip, writes, policy.is_some()) {
            (Some(_), false, _) => errors.push(BuildError::new(
                "KERVAN-E113",
                at.clone(),
                format!("`.skip_policy(..)` on a {kind:?} endpoint, which writes nothing"),
                "remove `.skip_policy(..)`: policies run on writes only.",
            )),
            (Some(_), true, false) => errors.push(BuildError::new(
                "KERVAN-E113",
                at.clone(),
                format!("`.skip_policy(..)` on `{table}`, which has no policy"),
                "remove `.skip_policy(..)`.",
            )),
            (Some(why), true, true) if why.trim().is_empty() => errors.push(BuildError::new(
                "KERVAN-E113",
                at.clone(),
                "`.skip_policy(\"\")` without a reason",
                "write why this endpoint may write without the policy.",
            )),
            (None, true, true) => {
                let names = policy.map(|p| p.names.clone()).unwrap_or_default();
                match action {
                    Some(action) if names.of(action).is_empty() => errors.push(BuildError::new(
                        "KERVAN-E109",
                        at.clone(),
                        format!("the policy of `{table}` has no {} rule, so this endpoint has nothing to ask", action.as_str()),
                        format!(
                            "add `.{}(f)` to the policy (`Policy::allow` lets everyone through), or `.skip_policy(\"why\")` here.",
                            action.as_str()
                        ),
                    )),
                    Some(_) => {}
                    None => errors.push(BuildError::new(
                        "KERVAN-E109",
                        at.clone(),
                        format!("{kind:?} on `{table}`, which has a policy: this endpoint does not run policies yet"),
                        "guard it in its hooks (before_upsert / before_link) or a middleware, then say so: `.skip_policy(\"why\")`.",
                    )),
                }
            }
            _ => {}
        }

        if !can.is_empty() {
            match policy {
                None => errors.push(BuildError::new(
                    "KERVAN-E114",
                    at.clone(),
                    format!("`.can(..)` on `{table}`, which has no policy"),
                    "add `api.policy(..)` for the table, or remove `.can(..)`.",
                )),
                Some(p) => {
                    for action in can.iter().filter(|a| p.names.of(**a).is_empty()) {
                        errors.push(BuildError::new(
                            "KERVAN-E114",
                            at.clone(),
                            format!(
                                "`.can(..)` asks `{}`, but the policy of `{table}` has no {0} rule",
                                action.as_str()
                            ),
                            format!(
                                "add `.{}(f)` to the policy, or leave the action out of `.can(..)`.",
                                action.as_str()
                            ),
                        ));
                    }
                }
            }
        }

        if skip.is_none() {
            *slot = policies.clone();
        }
        match &mut route.endpoint {
            EndpointDef::Insert(e) => {
                errors.extend(nested(&at, &e.nested, policies, false));
                e.nested_policies = policies.clone();
            }
            EndpointDef::Update(e) => {
                errors.extend(nested(&at, &e.nested, policies, true));
                e.nested_policies = policies.clone();
            }
            EndpointDef::Patch(e) => {
                errors.extend(nested(&at, &e.nested, policies, true));
                e.nested_policies = policies.clone();
            }
            _ => {}
        }
    }

    for table in policies.tables() {
        for (column, name) in &table.names.columns {
            if column.table == table.table.name && !fillable.contains(&(column.table, column.name)) {
                errors.push(BuildError::new(
                    "KERVAN-E111",
                    format!("policy {}", table.table.name),
                    format!(
                        "write_column({}, {}) never runs: no endpoint has `{}` in its fillable columns",
                        column.name,
                        name.rsplit("::").next().unwrap_or(name),
                        column.name
                    ),
                    "remove the rule, or make the column fillable on the endpoint that should write it.",
                ));
            }
        }
    }
    errors
}

/// A nested relation writes rows of other tables: their policies run (E109 when one has no rule
/// to ask). A through relation writes pivot rows, which no policy can guard yet.
fn nested<S>(at: &str, list: &[crate::endpoints::Nested<S>], policies: &Policies, change: bool) -> Vec<BuildError> {
    use crate::endpoints::nested::Change;
    let mut errors = Vec::new();
    for nested in list {
        let here = format!("{at} · nested {}", nested.name());
        // On update: `.replace()` / `.sync()` remove has_many rows (delete rule), `.sync()`
        // updates them (update rule).
        if change && nested.relation.pivot.is_none() && nested.kind != crate::schema::RelationKind::HasOne {
            let table = nested.view.table.name;
            let mut needs = Vec::new();
            if matches!(nested.change, Some(Change::Replace | Change::Sync)) {
                needs.push(crate::policy::Action::Delete);
            }
            if nested.change == Some(Change::Sync) {
                needs.push(crate::policy::Action::Update);
            }
            if let Some(policy) = policies.get(table) {
                for action in needs.into_iter().filter(|a| policy.names.of(*a).is_empty()) {
                    errors.push(BuildError::new(
                        "KERVAN-E109",
                        here.clone(),
                        format!(
                            "`{}` .{}() {}s rows of `{table}`, whose policy has no {} rule",
                            nested.name(),
                            nested.change.map_or("", Change::name),
                            action.as_str(),
                            action.as_str()
                        ),
                        format!(
                            "add `.{}(f)` to that policy (`Policy::allow` lets everyone through).",
                            action.as_str()
                        ),
                    ));
                }
            }
        }
        if nested.creates() {
            let table = nested.view.table.name;
            if let Some(policy) = policies.get(table)
                && policy.names.of(crate::policy::Action::Create).is_empty()
            {
                errors.push(BuildError::new(
                    "KERVAN-E109",
                    here.clone(),
                    format!("`{}` creates rows of `{table}`, whose policy has no create rule", nested.name()),
                    "add `.create(f)` to that policy (`Policy::allow` lets everyone through).",
                ));
            }
        }
        if let Some(pivot) = nested.relation.pivot
            && policies.get(pivot.table()).is_some()
        {
            errors.push(BuildError::new(
                "KERVAN-E109",
                here,
                format!(
                    "`{}` writes rows of `{}`, which has a policy: nested links do not run policies yet",
                    nested.name(),
                    pivot.table()
                ),
                "write the links with a link endpoint (`.through(..)`) instead, guarded by its hooks.",
            ));
        }
    }
    errors
}

fn names<'a>(names: impl Iterator<Item = &'a str>) -> String {
    names.collect::<Vec<_>>().join(", ")
}
