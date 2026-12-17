use crate::context::RequestCtx;
use crate::endpoints::{
    BulkDelete, BulkInsert, BulkPatch, CursorPaginate, Delete, EndpointDef, ForceDelete, Insert, Link, LinkAction,
    ListAll, Nested, Paginate, Patch, Search, Show, Update, Upsert, bulk_delete, bulk_insert, bulk_patch,
    cursor_paginate, delete, force_delete, insert, link, list_all, paginate, patch, search, show, update, upsert,
};
use crate::hooks::{Hook, Slot};
use crate::parents::Parent;
use crate::query::PerPage;
use crate::route::CustomRoute;
use crate::schema::{Column, Relation, Table};
use crate::search::SearchIndex;
use crate::view::View;

/// Publishes one table at one path. It creates no route by itself; each endpoint statement adds
/// one:
///
/// ```ignore
/// let users = api.resource("users", &TABLE);
/// users.insert().fillable([EMAIL, NAME]);
/// users.paginate(PAGINATE_DEFAULTS);
/// users.show();
/// ```
///
/// Each endpoint method returns the endpoint so its settings can be chained. Calling the same
/// endpoint method twice adds two endpoints on the same route: `KERVAN-E030` at startup.
pub struct Resource<S> {
    pub(crate) path: &'static str,
    pub(crate) table: &'static Table,
    pub(crate) id_param: Option<&'static str>,
    pub(crate) soft_delete: Option<Column>,
    /// `.version(column)`: optimistic locking with ETag / If-Match.
    pub(crate) version: Option<Column>,
    /// `.require_if_match()`
    pub(crate) require_if_match: bool,
    /// `.through(relation)`: the rows linked to the parent over a pivot table.
    pub(crate) through: Option<Relation>,
    pub(crate) parents: Vec<Parent>,
    pub(crate) view: Option<View>,
    pub(crate) middleware: Slot<RequestCtx<S>>,
    pub(crate) endpoints: Vec<EndpointDef<S>>,
}

/// Pushes an endpoint and hands back a `&mut` to it.
macro_rules! push_endpoint {
    ($self:ident, $variant:ident, $value:expr) => {{
        $self.endpoints.push(EndpointDef::$variant($value));
        match $self.endpoints.last_mut() {
            Some(EndpointDef::$variant(endpoint)) => endpoint,
            _ => unreachable!("the endpoint was pushed just above"),
        }
    }};
}

impl<S: Send + Sync + 'static> Resource<S> {
    /// `path` is the URL segment, written as is (no pluralizing or case changes).
    pub(crate) fn new(path: &'static str, table: &'static Table) -> Self {
        Self {
            path,
            table,
            id_param: None,
            soft_delete: None,
            version: None,
            require_if_match: false,
            through: None,
            parents: Vec::new(),
            view: None,
            middleware: Slot::new("middleware"),
            endpoints: Vec::new(),
        }
    }

    /// Name of the item path parameter. Default: the primary key column name.
    pub fn id_param(&mut self, name: &'static str) -> &mut Self {
        self.id_param = Some(name);
        self
    }

    /// Nests the resource under a parent: `/users/{user_id}/posts`. Call it once per level,
    /// outermost first. Every endpoint then checks the parent (404), filters on the link column,
    /// and insert sets the link column from the URL. The link column must not be fillable
    /// (`KERVAN-E019`): the URL decides it.
    ///
    /// ```ignore
    /// let user_posts = api.resource("posts", &posts::TABLE);
    /// user_posts.under(Parent::new("users", users::ID).param("user_id").link(posts::USER_ID));
    /// ```
    pub fn under(&mut self, parent: Parent) -> &mut Self {
        self.parents.push(parent);
        self
    }

    /// The rows of this resource are the ones linked to the parent over a pivot table:
    ///
    /// ```ignore
    /// // /students/{student_id}/courses: the courses of one student
    /// let courses = api.resource("courses", &courses::TABLE);
    /// courses.under(Parent::new("students", students::ID).param("student_id").link(enrollments::STUDENT_ID));
    /// courses.through(STUDENT_COURSES);
    /// courses.paginate(PAGINATE_DEFAULTS);   // GET    the student's courses
    /// courses.attach();                      // POST   {"ids": [12]}     link courses
    /// courses.detach();                      // DELETE /{id}             remove one link
    /// courses.sync();                        // PUT    {"ids": [10, 12]} exactly these
    /// ```
    ///
    /// The relation must end at this table and start at the last parent, whose `.link(..)` is the
    /// pivot column that holds the parent's key (`KERVAN-E091`). Reads (`paginate`,
    /// `cursor_paginate`, `list_all`, `show`) join the pivot table; a resource like this has no
    /// insert, upsert, update, patch, delete, force_delete, bulk_* or search: it writes links, not rows.
    pub fn through(&mut self, relation: Relation) -> &mut Self {
        self.through = Some(relation);
        self
    }

    /// The default output shape of every endpoint that returns rows. An endpoint's own
    /// `.view(..)` replaces it.
    pub fn view(&mut self, view: View) -> &mut Self {
        self.view = Some(view);
        self
    }

    /// Soft delete for the whole resource, written once. `column` must be a nullable timestamp
    /// (`KERVAN-E017`).
    ///
    /// - `delete` sets `column = now()` instead of deleting the row.
    /// - paginate, list_all and show skip rows where `column` is set.
    /// - update, patch and delete do not find them (404).
    /// - includes of this table (from any resource) skip deleted related rows.
    /// - `force_delete` and `.with_trashed()` need it (`KERVAN-E013`).
    pub fn soft_delete(&mut self, column: Column) -> &mut Self {
        self.soft_delete = Some(column);
        self
    }

    /// Optimistic locking for the whole resource: `column` is the row's version (`KERVAN-E103`).
    ///
    /// - `show`, `insert`, `upsert`, `update` and `patch` answer with an `ETag` header: a keyed
    ///   hash of the table, the id and the version (`Api::etag_secret`, `KERVAN-E106`).
    /// - `GET` with `If-None-Match` that matches → `304`, no body.
    /// - `update`, `patch`, `delete` and `force_delete` with `If-Match`: the write happens only if
    ///   the row still has that version (`UPDATE .. WHERE pk = {id} AND version = ..`); otherwise
    ///   `412 precondition.failed`. `If-Match: *` only needs the row to exist.
    /// - Without `If-Match` the write is not conditional, unless `.require_if_match()` (`428`).
    ///
    /// Who changes the column (`KERVAN-E104`):
    /// - a `Timestamp` column: every `update` and `patch` says `.touch(column)`, every `upsert`
    ///   `.timestamps(_, column)`;
    /// - an `Integer` / `BigInt` column: Kervan writes `column = column + 1` on every update and
    ///   patch; it is fillable nowhere, and the resource has no `upsert`.
    ///
    /// ```ignore
    /// let posts = api.resource("posts", &posts::TABLE);
    /// posts.version(posts::UPDATED_AT).require_if_match();
    /// posts.show();
    /// posts.patch().fillable([posts::TITLE]).touch(posts::UPDATED_AT);
    /// ```
    pub fn version(&mut self, column: Column) -> &mut Self {
        self.version = Some(column);
        self
    }

    /// A write (`update`, `patch`, `delete`, `force_delete`) without an `If-Match` header is a
    /// `428 precondition.required`. Needs `.version(..)` (`KERVAN-E105`).
    pub fn require_if_match(&mut self) -> &mut Self {
        self.require_if_match = true;
        self
    }

    /// Runs `middleware` first on every endpoint of this resource, before the endpoint's own
    /// middlewares. `async fn(ctx: RequestCtx) -> HookResult<RequestCtx>`; `Err` stops the
    /// request. Appends; an endpoint can add more but cannot remove these.
    pub fn middleware(&mut self, middleware: impl Hook<RequestCtx<S>>) -> &mut Self {
        self.middleware.push_hook(middleware);
        self
    }

    /// `POST /{path}` → `201` + the created row.
    pub fn insert(&mut self) -> &mut Insert<S> {
        push_endpoint!(self, Insert, insert())
    }

    /// `PUT /{path}` → `201` + the created row, or `200` + the updated row. The row is found by
    /// `.conflict_on([..])` (required). Not on a soft-deleted or nested resource (`KERVAN-E037`).
    pub fn upsert(&mut self) -> &mut Upsert<S> {
        push_endpoint!(self, Upsert, upsert())
    }

    /// `POST /{path}/bulk` `{"items": [{..}, ..]}` → `201` + `{"data": [..]}`: many inserts in one
    /// transaction, all or none. Needs `.max_items(n)` or `.unlimited("why")` (`KERVAN-E107`).
    pub fn bulk_insert(&mut self) -> &mut BulkInsert<S> {
        push_endpoint!(self, BulkInsert, bulk_insert())
    }

    /// `PATCH /{path}/bulk` `{"ids": [..], "set": {..}}` → `200` + `{"data": [..]}`: the same fields
    /// on many rows, in one transaction, all or none. Needs `.max_items(n)` or `.unlimited("why")`.
    pub fn bulk_patch(&mut self) -> &mut BulkPatch<S> {
        push_endpoint!(self, BulkPatch, bulk_patch())
    }

    /// `DELETE /{path}/bulk` `{"ids": [..]}` → `200` + `{"deleted": n}`: many deletes (soft deletes
    /// with `.soft_delete(..)`), in one transaction, all or none. Needs `.max_items(n)` or
    /// `.unlimited("why")`.
    pub fn bulk_delete(&mut self) -> &mut BulkDelete<S> {
        push_endpoint!(self, BulkDelete, bulk_delete(false))
    }

    /// `DELETE /{path}/bulk/force` `{"ids": [..]}` → `200` + `{"deleted": n}`: deletes many rows for
    /// real, soft-deleted or not, in one transaction, all or none. Needs `.soft_delete(..)`
    /// (`KERVAN-E013`) and `.max_items(n)` or `.unlimited("why")`.
    pub fn bulk_force_delete(&mut self) -> &mut BulkDelete<S> {
        push_endpoint!(self, BulkForceDelete, bulk_delete(true))
    }

    /// `PATCH /{path}?q=..` `{..}` → `200` + `{"data": [..]}`: the same fields on every row the
    /// filter matches, in one transaction, all or none. The client picks rows with the filters
    /// the endpoint opens (`FilteredEndpoint`). Needs `.require_filter()` or a `.where_eq(..)`
    /// (`KERVAN-E116`), and `.max_items(n)` or `.unlimited("why")`: more matching rows than `n`
    /// is a `400 bulk.too_many` and nothing is written.
    pub fn patch_where(&mut self) -> &mut BulkPatch<S> {
        push_endpoint!(self, PatchWhere, bulk_patch())
    }

    /// `DELETE /{path}?q=..` → `200` + `{"deleted": n}`: deletes every row the filter matches
    /// (soft deletes with `.soft_delete(..)`), in one transaction, all or none. Same rules as
    /// `patch_where`.
    pub fn delete_where(&mut self) -> &mut BulkDelete<S> {
        push_endpoint!(self, DeleteWhere, bulk_delete(false))
    }

    /// `GET /{path}` → `200` + `{ data, pagination }`. `per_page` is required: the page size
    /// rules are always visible here (`PerPage { default, min, max }`, usually a shared const).
    pub fn paginate(&mut self, per_page: PerPage) -> &mut Paginate<S> {
        push_endpoint!(self, Paginate, paginate(per_page))
    }

    /// `GET /{path}` → `200` + `{ data, pagination: { perPage, next, previous, hasNext, hasPrevious } }`,
    /// keyset pages: `?after=`, `?before=`, `?last=true`. Needs `.order([..])` (`KERVAN-E080`)
    /// and `Api::cursor_secret(..)` (`KERVAN-E081`). Same path as `paginate`: a resource has one
    /// of the two.
    pub fn cursor_paginate(&mut self, per_page: PerPage) -> &mut CursorPaginate<S> {
        push_endpoint!(self, CursorPaginate, cursor_paginate(per_page))
    }

    /// `GET /{path}/search?text=..` → `200` + `{ data, pagination }`, the rows `index` finds, best
    /// first. Needs `Api::search_engine` (`KERVAN-E045`); a nested resource or `where_eq` needs
    /// the column in the index's `keys` (`KERVAN-E048`).
    pub fn search(&mut self, index: &SearchIndex, per_page: PerPage) -> &mut Search<S> {
        push_endpoint!(self, Search, search(*index, per_page))
    }

    /// `GET /{path}` → `200` + every row, no paging.
    pub fn list_all(&mut self) -> &mut ListAll<S> {
        push_endpoint!(self, ListAll, list_all())
    }

    /// `GET /{path}/{id}` → `200` + the row.
    pub fn show(&mut self) -> &mut Show<S> {
        push_endpoint!(self, Show, show())
    }

    /// `PUT /{path}/{id}` → `200` + the updated row.
    pub fn update(&mut self) -> &mut Update<S> {
        push_endpoint!(self, Update, update())
    }

    /// `PUT /{path}/{id}/<body key>` `{"<body key>": ..}` → `200` + the row and the relation:
    /// one relation of the row, written on its own route (`PUT /tasks/{id}/residents`). The same
    /// flow as `update()` with no fillable columns: the item is found (scope, soft delete,
    /// If-Match), then the relation is written as `.nested(..)` writes it on an update, with its
    /// mode, policies and hooks. The returned endpoint takes hooks and middleware like any other.
    ///
    /// ```ignore
    /// tasks.put_nested(residents().replace()); // PUT /tasks/{id}/residents {"residents": [1, 2]}
    /// ```
    pub fn put_nested(&mut self, nested: Nested<S>) -> &mut Update<S> {
        let endpoint = push_endpoint!(self, Update, update());
        endpoint.suffix = Some(nested.key_in_body());
        endpoint.nested.push(nested);
        endpoint
    }

    /// `PATCH /{path}/{id}` → `200` + the updated row.
    pub fn patch(&mut self) -> &mut Patch<S> {
        push_endpoint!(self, Patch, patch())
    }

    /// `DELETE /{path}/{id}` → `204`. A soft delete when the resource has `.soft_delete(..)`.
    pub fn delete(&mut self) -> &mut Delete<S> {
        push_endpoint!(self, Delete, delete())
    }

    /// `DELETE /{path}/{id}/force` → `204`, deletes for real. Needs `.soft_delete(..)`.
    pub fn force_delete(&mut self) -> &mut ForceDelete<S> {
        push_endpoint!(self, ForceDelete, force_delete())
    }

    /// `POST /{path}` `{"ids": [..]}` → `200` `{"attached": [..]}`: links these rows to the parent
    /// (rows already linked are skipped, not an error). Needs `.through(..)` (`KERVAN-E091`).
    pub fn attach(&mut self) -> &mut Link<S> {
        push_endpoint!(self, Link, link(LinkAction::Attach))
    }

    /// `DELETE /{path}/{id}` → `204`: removes the link to this row; the row itself stays. A row
    /// that is not linked is a 404. Needs `.through(..)`.
    pub fn detach(&mut self) -> &mut Link<S> {
        push_endpoint!(self, Link, link(LinkAction::Detach))
    }

    /// `PUT /{path}` `{"ids": [..]}` → `200` `{"attached": [..], "detached": [..]}`: the parent's
    /// links become exactly these rows, in one transaction. Needs `.through(..)`.
    pub fn sync(&mut self) -> &mut Link<S> {
        push_endpoint!(self, Link, link(LinkAction::Sync))
    }

    /// A custom route under the resource path: `users.route(route::get("/stats")).handler(stats);`
    /// serves `{prefix}/users/stats`. `route::post("/")` is the resource path itself
    /// (`{prefix}/users`, no trailing `/`); next to `.insert()` it is `KERVAN-E030`.
    pub fn route(&mut self, route: CustomRoute<S>) -> &mut CustomRoute<S> {
        push_endpoint!(self, Custom, route)
    }
}
