use super::{
    BulkDelete, BulkInsert, BulkPatch, CursorPaginate, Delete, ForceDelete, Insert, Link, LinkAction, ListAll,
    Paginate, Patch, Search, Show, Update, Upsert,
};
use crate::context::{EndpointKind, RequestCtx};
use crate::hooks::Slot;
use crate::route::CustomRoute;

/// Any endpoint, as stored in a `Resource`.
pub enum EndpointDef<S> {
    Insert(Insert<S>),
    Upsert(Upsert<S>),
    /// `POST /{path}/bulk`
    BulkInsert(BulkInsert<S>),
    /// `PATCH /{path}/bulk`
    BulkPatch(BulkPatch<S>),
    /// `DELETE /{path}/bulk`
    BulkDelete(BulkDelete<S>),
    /// `DELETE /{path}/bulk/force`: many real deletes on a soft delete resource.
    BulkForceDelete(BulkDelete<S>),
    /// `PATCH /{path}?q=..`: the same fields on every row the filter matches.
    PatchWhere(BulkPatch<S>),
    /// `DELETE /{path}?q=..`: deletes every row the filter matches.
    DeleteWhere(BulkDelete<S>),
    Paginate(Paginate<S>),
    /// `GET /{path}` with keyset pages (`?after=`, `?before=`, `?last=`).
    CursorPaginate(CursorPaginate<S>),
    /// `GET /{path}/search?text=..`
    Search(Search<S>),
    ListAll(ListAll<S>),
    Show(Show<S>),
    Update(Update<S>),
    Patch(Patch<S>),
    Delete(Delete<S>),
    ForceDelete(ForceDelete<S>),
    /// `attach`, `detach` or `sync` of a `through` resource.
    Link(Link<S>),
    /// `users.route(route::get("/stats")).handler(f);`
    Custom(CustomRoute<S>),
}

impl<S> EndpointDef<S> {
    pub fn kind(&self) -> EndpointKind {
        match self {
            EndpointDef::Insert(_) => EndpointKind::Insert,
            EndpointDef::Upsert(_) => EndpointKind::Upsert,
            EndpointDef::BulkInsert(_) => EndpointKind::BulkInsert,
            EndpointDef::BulkPatch(_) => EndpointKind::BulkPatch,
            EndpointDef::PatchWhere(_) => EndpointKind::PatchWhere,
            EndpointDef::BulkDelete(_) => EndpointKind::BulkDelete,
            EndpointDef::DeleteWhere(_) => EndpointKind::DeleteWhere,
            EndpointDef::BulkForceDelete(_) => EndpointKind::BulkForceDelete,
            EndpointDef::Paginate(_) => EndpointKind::Paginate,
            EndpointDef::CursorPaginate(_) => EndpointKind::CursorPaginate,
            EndpointDef::Search(_) => EndpointKind::Search,
            EndpointDef::ListAll(_) => EndpointKind::ListAll,
            EndpointDef::Show(_) => EndpointKind::Show,
            EndpointDef::Update(_) => EndpointKind::Update,
            EndpointDef::Patch(_) => EndpointKind::Patch,
            EndpointDef::Delete(_) => EndpointKind::Delete,
            EndpointDef::ForceDelete(_) => EndpointKind::ForceDelete,
            EndpointDef::Link(e) => match e.action {
                LinkAction::Attach => EndpointKind::Attach,
                LinkAction::Detach => EndpointKind::Detach,
                LinkAction::Sync => EndpointKind::Sync,
            },
            EndpointDef::Custom(_) => EndpointKind::Custom,
        }
    }

    pub fn transaction(&self) -> bool {
        match self {
            EndpointDef::Insert(e) => e.common.transaction || !e.nested.is_empty(),
            EndpointDef::Upsert(e) => e.common.transaction,
            EndpointDef::BulkInsert(e) => e.common.transaction,
            EndpointDef::BulkPatch(e) | EndpointDef::PatchWhere(e) => e.common.transaction,
            EndpointDef::BulkDelete(e) | EndpointDef::DeleteWhere(e) => e.common.transaction,
            EndpointDef::BulkForceDelete(e) => e.common.transaction,
            EndpointDef::Paginate(e) => e.common.transaction,
            EndpointDef::CursorPaginate(e) => e.common.transaction,
            EndpointDef::Search(e) => e.common.transaction,
            EndpointDef::ListAll(e) => e.common.transaction,
            EndpointDef::Show(e) => e.common.transaction,
            EndpointDef::Update(e) => e.common.transaction || !e.nested.is_empty(),
            EndpointDef::Patch(e) => e.common.transaction || !e.nested.is_empty(),
            EndpointDef::Delete(e) => e.common.transaction,
            EndpointDef::ForceDelete(e) => e.common.transaction,
            EndpointDef::Link(e) => e.common.transaction,
            EndpointDef::Custom(r) => r.transaction,
        }
    }

    /// Gives the endpoint its resource's parents (called by `Api::build()`).
    /// A path segment after `/{id}` that replaces the kind's own (`Resource::put_nested`).
    pub(crate) fn path_suffix(&self) -> Option<&'static str> {
        match self {
            EndpointDef::Update(e) => e.suffix,
            _ => None,
        }
    }

    pub(crate) fn set_parents(&mut self, parents: &[crate::parents::Parent]) {
        let target = match self {
            EndpointDef::Insert(e) => &mut e.common.parents,
            EndpointDef::Upsert(e) => &mut e.common.parents,
            EndpointDef::BulkInsert(e) => &mut e.common.parents,
            EndpointDef::BulkPatch(e) | EndpointDef::PatchWhere(e) => &mut e.common.parents,
            EndpointDef::BulkDelete(e) | EndpointDef::DeleteWhere(e) => &mut e.common.parents,
            EndpointDef::BulkForceDelete(e) => &mut e.common.parents,
            EndpointDef::Paginate(e) => &mut e.common.parents,
            EndpointDef::CursorPaginate(e) => &mut e.common.parents,
            EndpointDef::Search(e) => &mut e.common.parents,
            EndpointDef::ListAll(e) => &mut e.common.parents,
            EndpointDef::Show(e) => &mut e.common.parents,
            EndpointDef::Update(e) => &mut e.common.parents,
            EndpointDef::Patch(e) => &mut e.common.parents,
            EndpointDef::Delete(e) => &mut e.common.parents,
            EndpointDef::ForceDelete(e) => &mut e.common.parents,
            EndpointDef::Link(e) => &mut e.common.parents,
            // A custom handler runs no built-in step, the parent check included.
            EndpointDef::Custom(_) => return,
        };
        *target = parents.to_vec();
    }

    /// Gives the endpoint (and its includes) the app's row scopes (called by `Api::build()`).
    pub(crate) fn set_row_scopes(&mut self, scopes: &crate::scope::Scopes) {
        let target = match self {
            EndpointDef::Insert(e) => &mut e.common.row_scopes,
            EndpointDef::Upsert(e) => &mut e.common.row_scopes,
            EndpointDef::BulkInsert(e) => &mut e.common.row_scopes,
            EndpointDef::BulkPatch(e) | EndpointDef::PatchWhere(e) => &mut e.common.row_scopes,
            EndpointDef::BulkDelete(e) | EndpointDef::DeleteWhere(e) => &mut e.common.row_scopes,
            EndpointDef::BulkForceDelete(e) => &mut e.common.row_scopes,
            EndpointDef::Paginate(e) => &mut e.common.row_scopes,
            EndpointDef::CursorPaginate(e) => &mut e.common.row_scopes,
            EndpointDef::Search(e) => &mut e.common.row_scopes,
            EndpointDef::ListAll(e) => &mut e.common.row_scopes,
            EndpointDef::Show(e) => &mut e.common.row_scopes,
            EndpointDef::Update(e) => &mut e.common.row_scopes,
            EndpointDef::Patch(e) => &mut e.common.row_scopes,
            EndpointDef::Delete(e) => &mut e.common.row_scopes,
            EndpointDef::ForceDelete(e) => &mut e.common.row_scopes,
            EndpointDef::Link(e) => &mut e.common.row_scopes,
            EndpointDef::Custom(_) => return,
        };
        *target = scopes.clone();
        if let Some(rules) = self.query_rules_mut() {
            crate::include::set_row_scopes(&mut rules.includes, scopes);
        }
    }

    /// The policy settings of a built-in endpoint: the set `Api::build()` fills, `.skip_policy`
    /// and `.can`. `None` on custom routes, which run no built-in step.
    pub(crate) fn policy_mut(
        &mut self,
    ) -> Option<(&mut crate::policy::Policies, Option<&'static str>, &[crate::policy::Action])> {
        macro_rules! parts {
            ($e:expr) => {{
                let c = &mut $e.common;
                Some((&mut c.policies, c.policy_skip, &c.can[..]))
            }};
        }
        match self {
            EndpointDef::Insert(e) => parts!(e),
            EndpointDef::Upsert(e) => parts!(e),
            EndpointDef::BulkInsert(e) => parts!(e),
            EndpointDef::BulkPatch(e) | EndpointDef::PatchWhere(e) => parts!(e),
            EndpointDef::BulkDelete(e) | EndpointDef::DeleteWhere(e) => parts!(e),
            EndpointDef::BulkForceDelete(e) => parts!(e),
            EndpointDef::Paginate(e) => parts!(e),
            EndpointDef::CursorPaginate(e) => parts!(e),
            EndpointDef::Search(e) => parts!(e),
            EndpointDef::ListAll(e) => parts!(e),
            EndpointDef::Show(e) => parts!(e),
            EndpointDef::Update(e) => parts!(e),
            EndpointDef::Patch(e) => parts!(e),
            EndpointDef::Delete(e) => parts!(e),
            EndpointDef::ForceDelete(e) => parts!(e),
            EndpointDef::Link(e) => parts!(e),
            EndpointDef::Custom(_) => None,
        }
    }

    /// The fillable columns of a writing endpoint (empty for the others).
    pub(crate) fn fillable(&self) -> &[crate::schema::Column] {
        match self {
            EndpointDef::Insert(e) => &e.form.fillable,
            EndpointDef::Upsert(e) => &e.form.fillable,
            EndpointDef::BulkInsert(e) => &e.form.fillable,
            EndpointDef::BulkPatch(e) | EndpointDef::PatchWhere(e) => &e.form.fillable,
            EndpointDef::Update(e) => &e.form.fillable,
            EndpointDef::Patch(e) => &e.form.fillable,
            _ => &[],
        }
    }

    /// The policies this endpoint runs (empty before `Api::build()` and with `.skip_policy`) and
    /// its `.can(..)` actions.
    pub(crate) fn policy_parts(&self) -> Option<(&crate::policy::Policies, &[crate::policy::Action])> {
        macro_rules! parts {
            ($e:expr) => {
                Some((&$e.common.policies, &$e.common.can[..]))
            };
        }
        match self {
            EndpointDef::Insert(e) => parts!(e),
            EndpointDef::Upsert(e) => parts!(e),
            EndpointDef::BulkInsert(e) => parts!(e),
            EndpointDef::BulkPatch(e) | EndpointDef::PatchWhere(e) => parts!(e),
            EndpointDef::BulkDelete(e) | EndpointDef::DeleteWhere(e) => parts!(e),
            EndpointDef::BulkForceDelete(e) => parts!(e),
            EndpointDef::Paginate(e) => parts!(e),
            EndpointDef::CursorPaginate(e) => parts!(e),
            EndpointDef::Search(e) => parts!(e),
            EndpointDef::ListAll(e) => parts!(e),
            EndpointDef::Show(e) => parts!(e),
            EndpointDef::Update(e) => parts!(e),
            EndpointDef::Patch(e) => parts!(e),
            EndpointDef::Delete(e) => parts!(e),
            EndpointDef::ForceDelete(e) => parts!(e),
            EndpointDef::Link(e) => parts!(e),
            EndpointDef::Custom(_) => None,
        }
    }

    /// The policy action of a writing endpoint (`None` for reads, links, upserts and custom routes).
    pub(crate) fn policy_action(&self) -> Option<crate::policy::Action> {
        use crate::policy::Action;
        match self {
            EndpointDef::Insert(_) | EndpointDef::BulkInsert(_) => Some(Action::Create),
            EndpointDef::Update(_) | EndpointDef::Patch(_) | EndpointDef::BulkPatch(_) | EndpointDef::PatchWhere(_) => {
                Some(Action::Update)
            }
            EndpointDef::Delete(_)
            | EndpointDef::ForceDelete(_)
            | EndpointDef::BulkDelete(_)
            | EndpointDef::DeleteWhere(_)
            | EndpointDef::BulkForceDelete(_) => Some(Action::Delete),
            _ => None,
        }
    }

    /// `.where_eq(..)` conditions (empty on insert and custom routes).
    pub(crate) fn scope(&self) -> &[(crate::schema::Column, serde_json::Value)] {
        match self {
            EndpointDef::Insert(_) | EndpointDef::Upsert(_) | EndpointDef::BulkInsert(_) | EndpointDef::Custom(_) => {
                &[]
            }
            EndpointDef::BulkPatch(e) | EndpointDef::PatchWhere(e) => &e.common.scope,
            EndpointDef::BulkDelete(e) | EndpointDef::DeleteWhere(e) => &e.common.scope,
            EndpointDef::BulkForceDelete(e) => &e.common.scope,
            EndpointDef::Paginate(e) => &e.common.scope,
            EndpointDef::CursorPaginate(e) => &e.common.scope,
            EndpointDef::Search(e) => &e.common.scope,
            EndpointDef::ListAll(e) => &e.common.scope,
            EndpointDef::Show(e) => &e.common.scope,
            EndpointDef::Update(e) => &e.common.scope,
            EndpointDef::Patch(e) => &e.common.scope,
            EndpointDef::Delete(e) => &e.common.scope,
            EndpointDef::ForceDelete(e) => &e.common.scope,
            EndpointDef::Link(e) => &e.common.scope,
        }
    }

    /// True when the endpoint opened `?fields=`.
    /// `.cache(..)`: only the read endpoints can set it.
    /// `.mcp(..)` / `.no_mcp()`.
    pub(crate) fn mcp(&self) -> &crate::mcp::McpSetting {
        match self {
            EndpointDef::Insert(e) => &e.common.mcp,
            EndpointDef::Upsert(e) => &e.common.mcp,
            EndpointDef::BulkInsert(e) => &e.common.mcp,
            EndpointDef::BulkPatch(e) | EndpointDef::PatchWhere(e) => &e.common.mcp,
            EndpointDef::BulkDelete(e) | EndpointDef::DeleteWhere(e) => &e.common.mcp,
            EndpointDef::BulkForceDelete(e) => &e.common.mcp,
            EndpointDef::Paginate(e) => &e.common.mcp,
            EndpointDef::CursorPaginate(e) => &e.common.mcp,
            EndpointDef::Search(e) => &e.common.mcp,
            EndpointDef::ListAll(e) => &e.common.mcp,
            EndpointDef::Show(e) => &e.common.mcp,
            EndpointDef::Update(e) => &e.common.mcp,
            EndpointDef::Patch(e) => &e.common.mcp,
            EndpointDef::Delete(e) => &e.common.mcp,
            EndpointDef::ForceDelete(e) => &e.common.mcp,
            EndpointDef::Link(e) => &e.common.mcp,
            EndpointDef::Custom(r) => &r.mcp,
        }
    }

    pub(crate) fn cache(&self) -> Option<&crate::cache::Cache> {
        match self {
            EndpointDef::Paginate(e) => e.common.cache.as_ref(),
            EndpointDef::CursorPaginate(e) => e.common.cache.as_ref(),
            EndpointDef::Search(e) => e.common.cache.as_ref(),
            EndpointDef::ListAll(e) => e.common.cache.as_ref(),
            EndpointDef::Show(e) => e.common.cache.as_ref(),
            _ => None,
        }
    }

    pub(crate) fn cache_mut(&mut self) -> Option<&mut crate::cache::Cache> {
        match self {
            EndpointDef::Paginate(e) => e.common.cache.as_mut(),
            EndpointDef::CursorPaginate(e) => e.common.cache.as_mut(),
            EndpointDef::Search(e) => e.common.cache.as_mut(),
            EndpointDef::ListAll(e) => e.common.cache.as_mut(),
            EndpointDef::Show(e) => e.common.cache.as_mut(),
            _ => None,
        }
    }

    /// The table a writing endpoint writes to: its own, or the pivot table for attach, detach
    /// and sync.
    pub(crate) fn table_written(&self, info: &crate::context::EndpointInfo) -> &'static str {
        match (self, info.through.and_then(|r| r.pivot)) {
            (EndpointDef::Link(_), Some(pivot)) => pivot.table(),
            _ => info.table.name,
        }
    }

    /// The cache setting of a writing endpoint; `None` for the read and custom ones.
    pub(crate) fn invalidation(&self) -> Option<&super::Invalidation> {
        match self {
            EndpointDef::Insert(e) => Some(&e.common.invalidation),
            EndpointDef::Upsert(e) => Some(&e.common.invalidation),
            EndpointDef::BulkInsert(e) => Some(&e.common.invalidation),
            EndpointDef::BulkPatch(e) | EndpointDef::PatchWhere(e) => Some(&e.common.invalidation),
            EndpointDef::BulkDelete(e) | EndpointDef::DeleteWhere(e) => Some(&e.common.invalidation),
            EndpointDef::BulkForceDelete(e) => Some(&e.common.invalidation),
            EndpointDef::Update(e) => Some(&e.common.invalidation),
            EndpointDef::Patch(e) => Some(&e.common.invalidation),
            EndpointDef::Delete(e) => Some(&e.common.invalidation),
            EndpointDef::ForceDelete(e) => Some(&e.common.invalidation),
            EndpointDef::Link(e) => Some(&e.common.invalidation),
            _ => None,
        }
    }

    /// `.sync_search(..)` indexes of a writing endpoint (empty for the others).
    pub(crate) fn search_sync(&self) -> &[crate::search::SearchIndex] {
        match self {
            EndpointDef::Insert(e) => &e.common.search_sync,
            EndpointDef::Upsert(e) => &e.common.search_sync,
            EndpointDef::BulkInsert(e) => &e.common.search_sync,
            EndpointDef::BulkPatch(e) | EndpointDef::PatchWhere(e) => &e.common.search_sync,
            EndpointDef::BulkDelete(e) | EndpointDef::DeleteWhere(e) => &e.common.search_sync,
            EndpointDef::BulkForceDelete(e) => &e.common.search_sync,
            EndpointDef::Update(e) => &e.common.search_sync,
            EndpointDef::Patch(e) => &e.common.search_sync,
            EndpointDef::Delete(e) => &e.common.search_sync,
            EndpointDef::ForceDelete(e) => &e.common.search_sync,
            EndpointDef::Link(e) => &e.common.search_sync,
            _ => &[],
        }
    }

    /// `.skip_search_sync(why)` of a writing endpoint.
    pub(crate) fn search_skip(&self) -> Option<&'static str> {
        match self {
            EndpointDef::Insert(e) => e.common.search_skip,
            EndpointDef::Upsert(e) => e.common.search_skip,
            EndpointDef::BulkInsert(e) => e.common.search_skip,
            EndpointDef::BulkPatch(e) | EndpointDef::PatchWhere(e) => e.common.search_skip,
            EndpointDef::BulkDelete(e) | EndpointDef::DeleteWhere(e) => e.common.search_skip,
            EndpointDef::BulkForceDelete(e) => e.common.search_skip,
            EndpointDef::Update(e) => e.common.search_skip,
            EndpointDef::Patch(e) => e.common.search_skip,
            EndpointDef::Delete(e) => e.common.search_skip,
            EndpointDef::ForceDelete(e) => e.common.search_skip,
            EndpointDef::Link(e) => e.common.search_skip,
            _ => None,
        }
    }

    /// The tables a cached read answer depends on: its own, every table an include or a related
    /// filter can read (pivot tables too), and the parents' tables (a deleted parent turns the answer into a 404).
    pub(crate) fn tables_read(&self, info: &crate::context::EndpointInfo) -> Vec<&'static str> {
        let table = info.table.name;
        fn walk(includes: &[crate::include::Include], out: &mut Vec<&'static str>) {
            for include in includes {
                out.push(include.relation.remote.table);
                out.extend(include.relation.pivot.map(|p| p.table()));
                walk(&include.children, out);
            }
        }
        let mut out = vec![table];
        // A `through` resource reads the pivot table too.
        out.extend(info.through.and_then(|r| r.pivot).map(|p| p.table()));
        if let Some(rules) = self.query_rules() {
            walk(&rules.includes, &mut out);
            if let Some(filters) = &rules.filters {
                for (relation, _, _) in &filters.related {
                    out.push(relation.remote.table);
                    out.extend(relation.pivot.map(|p| p.table()));
                }
            }
        }
        out.extend(self.parents().iter().map(|p| p.key.table));
        out.sort_unstable();
        out.dedup();
        out
    }

    pub(crate) fn opens_fields(&self) -> bool {
        self.query_rules()
            .is_some_and(|r| r.fields != crate::query::FieldsRule::Closed)
    }

    /// The query rules of an endpoint that reads (paginate, list_all, show).
    pub(crate) fn query_rules(&self) -> Option<&crate::query::QueryRules> {
        match self {
            EndpointDef::PatchWhere(e) => Some(&e.select.query),
            EndpointDef::DeleteWhere(e) => Some(&e.select.query),
            EndpointDef::Paginate(e) => Some(&e.query),
            EndpointDef::CursorPaginate(e) => Some(&e.query),
            EndpointDef::Search(e) => Some(&e.query),
            EndpointDef::ListAll(e) => Some(&e.query),
            EndpointDef::Show(e) => Some(&e.query),
            _ => None,
        }
    }

    /// Mutable query rules (to resolve include presenters at build time).
    pub(crate) fn query_rules_mut(&mut self) -> Option<&mut crate::query::QueryRules> {
        match self {
            EndpointDef::PatchWhere(e) => Some(&mut e.select.query),
            EndpointDef::DeleteWhere(e) => Some(&mut e.select.query),
            EndpointDef::Paginate(e) => Some(&mut e.query),
            EndpointDef::CursorPaginate(e) => Some(&mut e.query),
            EndpointDef::Search(e) => Some(&mut e.query),
            EndpointDef::ListAll(e) => Some(&mut e.query),
            EndpointDef::Show(e) => Some(&mut e.query),
            _ => None,
        }
    }

    /// The resolved output step of an endpoint that returns rows.
    pub(crate) fn presenter(&self) -> Option<&crate::view::Presenter> {
        match self {
            EndpointDef::Insert(e) => Some(&e.common.presenter),
            EndpointDef::Upsert(e) => Some(&e.common.presenter),
            EndpointDef::BulkInsert(e) => Some(&e.common.presenter),
            EndpointDef::BulkPatch(e) | EndpointDef::PatchWhere(e) => Some(&e.common.presenter),
            EndpointDef::Paginate(e) => Some(&e.common.presenter),
            EndpointDef::CursorPaginate(e) => Some(&e.common.presenter),
            EndpointDef::Search(e) => Some(&e.common.presenter),
            EndpointDef::ListAll(e) => Some(&e.common.presenter),
            EndpointDef::Show(e) => Some(&e.common.presenter),
            EndpointDef::Update(e) => Some(&e.common.presenter),
            EndpointDef::Patch(e) => Some(&e.common.presenter),
            EndpointDef::Delete(_)
            | EndpointDef::ForceDelete(_)
            | EndpointDef::BulkDelete(_)
            | EndpointDef::DeleteWhere(_)
            | EndpointDef::BulkForceDelete(_)
            | EndpointDef::Link(_)
            | EndpointDef::Custom(_) => None,
        }
    }

    /// The parents of a nested resource, outermost first (empty on custom routes).
    pub(crate) fn parents(&self) -> &[crate::parents::Parent] {
        match self {
            EndpointDef::Insert(e) => &e.common.parents,
            EndpointDef::Upsert(e) => &e.common.parents,
            EndpointDef::BulkInsert(e) => &e.common.parents,
            EndpointDef::BulkPatch(e) | EndpointDef::PatchWhere(e) => &e.common.parents,
            EndpointDef::BulkDelete(e) | EndpointDef::DeleteWhere(e) => &e.common.parents,
            EndpointDef::BulkForceDelete(e) => &e.common.parents,
            EndpointDef::Paginate(e) => &e.common.parents,
            EndpointDef::CursorPaginate(e) => &e.common.parents,
            EndpointDef::Search(e) => &e.common.parents,
            EndpointDef::ListAll(e) => &e.common.parents,
            EndpointDef::Show(e) => &e.common.parents,
            EndpointDef::Update(e) => &e.common.parents,
            EndpointDef::Patch(e) => &e.common.parents,
            EndpointDef::Delete(e) => &e.common.parents,
            EndpointDef::ForceDelete(e) => &e.common.parents,
            EndpointDef::Link(e) => &e.common.parents,
            EndpointDef::Custom(_) => &[],
        }
    }

    /// True when a hook runs on the rows after Kervan built them (`after_query`, `after_insert`,
    /// `after_update`, `after_patch`): it may add or remove keys, so the document cannot promise
    /// every column.
    pub(crate) fn hooks_reshape_rows(&self) -> bool {
        match self {
            EndpointDef::Insert(e) => e.after_insert.has_hooks(),
            EndpointDef::Upsert(e) => e.after_upsert.has_hooks(),
            EndpointDef::BulkInsert(e) => e.after_insert.has_hooks(),
            EndpointDef::BulkPatch(e) | EndpointDef::PatchWhere(e) => e.after_patch.has_hooks(),
            EndpointDef::Paginate(e) => e.after_query.has_hooks(),
            EndpointDef::CursorPaginate(e) => e.after_query.has_hooks(),
            EndpointDef::Search(e) => e.after_query.has_hooks(),
            EndpointDef::ListAll(e) => e.after_query.has_hooks(),
            EndpointDef::Show(e) => e.after_query.has_hooks(),
            EndpointDef::Update(e) => e.after_update.has_hooks(),
            EndpointDef::Patch(e) => e.after_patch.has_hooks(),
            EndpointDef::Delete(_)
            | EndpointDef::ForceDelete(_)
            | EndpointDef::BulkDelete(_)
            | EndpointDef::DeleteWhere(_)
            | EndpointDef::BulkForceDelete(_)
            | EndpointDef::Link(_)
            | EndpointDef::Custom(_) => false,
        }
    }

    /// `.view(..)` of an endpoint that returns rows.
    pub(crate) fn view(&self) -> Option<&crate::view::View> {
        match self {
            EndpointDef::Insert(e) => e.common.view.as_ref(),
            EndpointDef::Upsert(e) => e.common.view.as_ref(),
            EndpointDef::BulkInsert(e) => e.common.view.as_ref(),
            EndpointDef::BulkPatch(e) | EndpointDef::PatchWhere(e) => e.common.view.as_ref(),
            EndpointDef::Paginate(e) => e.common.view.as_ref(),
            EndpointDef::CursorPaginate(e) => e.common.view.as_ref(),
            EndpointDef::Search(e) => e.common.view.as_ref(),
            EndpointDef::ListAll(e) => e.common.view.as_ref(),
            EndpointDef::Show(e) => e.common.view.as_ref(),
            EndpointDef::Update(e) => e.common.view.as_ref(),
            EndpointDef::Patch(e) => e.common.view.as_ref(),
            EndpointDef::Delete(_)
            | EndpointDef::ForceDelete(_)
            | EndpointDef::BulkDelete(_)
            | EndpointDef::DeleteWhere(_)
            | EndpointDef::BulkForceDelete(_)
            | EndpointDef::Link(_)
            | EndpointDef::Custom(_) => None,
        }
    }

    /// Sets the resolved output step (called by `Api::build()`). No-op on endpoints without rows.
    pub(crate) fn set_presenter(&mut self, presenter: crate::view::Presenter) {
        match self {
            EndpointDef::Insert(e) => e.common.presenter = presenter,
            EndpointDef::Upsert(e) => e.common.presenter = presenter,
            EndpointDef::BulkInsert(e) => e.common.presenter = presenter,
            EndpointDef::BulkPatch(e) | EndpointDef::PatchWhere(e) => e.common.presenter = presenter,
            EndpointDef::Paginate(e) => e.common.presenter = presenter,
            EndpointDef::CursorPaginate(e) => e.common.presenter = presenter,
            EndpointDef::Search(e) => e.common.presenter = presenter,
            EndpointDef::ListAll(e) => e.common.presenter = presenter,
            EndpointDef::Show(e) => e.common.presenter = presenter,
            EndpointDef::Update(e) => e.common.presenter = presenter,
            EndpointDef::Patch(e) => e.common.presenter = presenter,
            EndpointDef::Delete(_)
            | EndpointDef::ForceDelete(_)
            | EndpointDef::BulkDelete(_)
            | EndpointDef::DeleteWhere(_)
            | EndpointDef::BulkForceDelete(_)
            | EndpointDef::Link(_)
            | EndpointDef::Custom(_) => {}
        }
    }

    /// The endpoint's own middlewares (the resource's run before these).
    pub fn middleware(&self) -> &Slot<RequestCtx<S>> {
        match self {
            EndpointDef::Insert(e) => &e.common.middleware,
            EndpointDef::Upsert(e) => &e.common.middleware,
            EndpointDef::BulkInsert(e) => &e.common.middleware,
            EndpointDef::BulkPatch(e) | EndpointDef::PatchWhere(e) => &e.common.middleware,
            EndpointDef::BulkDelete(e) | EndpointDef::DeleteWhere(e) => &e.common.middleware,
            EndpointDef::BulkForceDelete(e) => &e.common.middleware,
            EndpointDef::Paginate(e) => &e.common.middleware,
            EndpointDef::CursorPaginate(e) => &e.common.middleware,
            EndpointDef::Search(e) => &e.common.middleware,
            EndpointDef::ListAll(e) => &e.common.middleware,
            EndpointDef::Show(e) => &e.common.middleware,
            EndpointDef::Update(e) => &e.common.middleware,
            EndpointDef::Patch(e) => &e.common.middleware,
            EndpointDef::Delete(e) => &e.common.middleware,
            EndpointDef::ForceDelete(e) => &e.common.middleware,
            EndpointDef::Link(e) => &e.common.middleware,
            EndpointDef::Custom(r) => &r.middleware,
        }
    }
}

impl<S> From<Insert<S>> for EndpointDef<S> {
    fn from(e: Insert<S>) -> Self {
        EndpointDef::Insert(e)
    }
}

impl<S> From<Paginate<S>> for EndpointDef<S> {
    fn from(e: Paginate<S>) -> Self {
        EndpointDef::Paginate(e)
    }
}

impl<S> From<CursorPaginate<S>> for EndpointDef<S> {
    fn from(e: CursorPaginate<S>) -> Self {
        EndpointDef::CursorPaginate(e)
    }
}

impl<S> From<ListAll<S>> for EndpointDef<S> {
    fn from(e: ListAll<S>) -> Self {
        EndpointDef::ListAll(e)
    }
}

impl<S> From<Show<S>> for EndpointDef<S> {
    fn from(e: Show<S>) -> Self {
        EndpointDef::Show(e)
    }
}

impl<S> From<Update<S>> for EndpointDef<S> {
    fn from(e: Update<S>) -> Self {
        EndpointDef::Update(e)
    }
}

impl<S> From<Patch<S>> for EndpointDef<S> {
    fn from(e: Patch<S>) -> Self {
        EndpointDef::Patch(e)
    }
}

impl<S> From<Delete<S>> for EndpointDef<S> {
    fn from(e: Delete<S>) -> Self {
        EndpointDef::Delete(e)
    }
}

impl<S> From<ForceDelete<S>> for EndpointDef<S> {
    fn from(e: ForceDelete<S>) -> Self {
        EndpointDef::ForceDelete(e)
    }
}

impl<S> From<CustomRoute<S>> for EndpointDef<S> {
    fn from(route: CustomRoute<S>) -> Self {
        EndpointDef::Custom(route)
    }
}

impl<S> From<Upsert<S>> for EndpointDef<S> {
    fn from(e: Upsert<S>) -> Self {
        EndpointDef::Upsert(e)
    }
}

impl<S> From<Search<S>> for EndpointDef<S> {
    fn from(e: Search<S>) -> Self {
        EndpointDef::Search(e)
    }
}

impl<S> From<BulkInsert<S>> for EndpointDef<S> {
    fn from(e: BulkInsert<S>) -> Self {
        EndpointDef::BulkInsert(e)
    }
}

impl<S> From<BulkPatch<S>> for EndpointDef<S> {
    fn from(e: BulkPatch<S>) -> Self {
        EndpointDef::BulkPatch(e)
    }
}

impl<S> From<BulkDelete<S>> for EndpointDef<S> {
    fn from(e: BulkDelete<S>) -> Self {
        EndpointDef::BulkDelete(e)
    }
}
