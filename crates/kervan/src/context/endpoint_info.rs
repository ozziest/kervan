use crate::schema::{Column, Relation, Table};

/// The kind of a built-in endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndpointKind {
    Insert,
    /// `PUT /{path}`: insert, or update the row with the same conflict columns.
    Upsert,
    /// `POST /{path}/bulk` `{"items": [..]}`: many inserts, all or none.
    BulkInsert,
    /// `PATCH /{path}/bulk` `{"ids": [..], "set": {..}}`: the same fields on many rows, all or none.
    BulkPatch,
    /// `DELETE /{path}/bulk` `{"ids": [..]}`: many deletes (soft when the resource has it), all or none.
    BulkDelete,
    /// `DELETE /{path}/bulk/force` `{"ids": [..]}`: many real deletes, soft-deleted rows included, all or none.
    BulkForceDelete,
    /// `PATCH /{path}?q=..` `{..}`: the same fields on every row the filter matches, all or none.
    PatchWhere,
    /// `DELETE /{path}?q=..`: deletes every row the filter matches, all or none.
    DeleteWhere,
    Paginate,
    CursorPaginate,
    /// `GET /{path}/search?text=..`: rows found by the search engine.
    Search,
    ListAll,
    Show,
    Update,
    Patch,
    Delete,
    ForceDelete,
    /// `POST /{path}` of a `through` resource: links rows to the parent.
    Attach,
    /// `DELETE /{path}/{id}` of a `through` resource: removes one link.
    Detach,
    /// `PUT /{path}` of a `through` resource: the parent's links become exactly the given rows.
    Sync,
    /// A custom route (`kervan::route`).
    Custom,
}

impl EndpointKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            EndpointKind::Insert => "insert",
            EndpointKind::Upsert => "upsert",
            EndpointKind::BulkInsert => "bulk_insert",
            EndpointKind::BulkPatch => "bulk_patch",
            EndpointKind::BulkDelete => "bulk_delete",
            EndpointKind::BulkForceDelete => "bulk_force_delete",
            EndpointKind::PatchWhere => "patch_where",
            EndpointKind::DeleteWhere => "delete_where",
            EndpointKind::Paginate => "paginate",
            EndpointKind::CursorPaginate => "cursor_paginate",
            EndpointKind::Search => "search",
            EndpointKind::ListAll => "list_all",
            EndpointKind::Show => "show",
            EndpointKind::Update => "update",
            EndpointKind::Patch => "patch",
            EndpointKind::Delete => "delete",
            EndpointKind::ForceDelete => "force_delete",
            EndpointKind::Attach => "attach",
            EndpointKind::Detach => "detach",
            EndpointKind::Sync => "sync",
            EndpointKind::Custom => "custom",
        }
    }
}

/// Where a context comes from: `ctx.endpoint.resource`, `.kind`, `.table`.
#[derive(Debug, Clone, Copy)]
pub struct EndpointInfo {
    pub resource: &'static str,
    pub kind: EndpointKind,
    pub table: &'static Table,
    /// The name of the item path parameter (`{id}`); defaults to the primary key column name.
    pub id_param: &'static str,
    /// The resource's `.soft_delete(column)`, if any.
    pub soft_delete: Option<Column>,
    /// The resource's `.through(relation)`: its rows are the ones linked to the parent over the
    /// relation's pivot table.
    pub through: Option<Relation>,
    /// The resource's `.version(column)`, if any.
    pub version: Option<crate::etag::Version>,
}

impl EndpointInfo {
    /// For unit tests of hooks: `EndpointInfo::test(&users::TABLE, EndpointKind::Insert)`.
    pub fn test(table: &'static Table, kind: EndpointKind) -> Self {
        Self {
            resource: table.name,
            kind,
            table,
            id_param: table.primary_key.name,
            soft_delete: None,
            through: None,
            version: None,
        }
    }
}
