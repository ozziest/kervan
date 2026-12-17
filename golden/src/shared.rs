//! What several tables use: the page size rules, the public view of a user, and presets.
//! Something only one table uses stays in that table's file; two tables never import each
//! other.

use kervan::prelude::*;

use crate::app::{Api, AppState};
use crate::middlewares;
use crate::schema::users;

// docs:start paginate_defaults
/// The page size rules of every list: 10 per page by default, the client may ask for 1 to 100.
/// An endpoint changes one of them with `.per_page(n)` or `.max_per_page(n)`.
pub const PAGINATE_DEFAULTS: PerPage = PerPage { default: 10, min: 1, max: 100 };
// docs:end paginate_defaults

// ---- views -----------------------------------------------------------------------------------

/// What anyone may see of a user, in a list or as a post's author: no email. A view hides
/// columns and reshapes rows on the response only; hooks still see the full row. Hidden columns
/// are removed after every map, so a map cannot leak one.
// docs:start public_user
pub fn public_user() -> View {
    View::new(&users::TABLE)
        .hide([users::EMAIL])
        .map(add_display_name)
        .document_field("display_name", ColumnType::Text) // the map's field, for the OpenAPI document
}

/// `"Ada (36)"`, or just `"Ada"` without an age.
fn add_display_name(mut record: Record, _req: &Request) -> Result<Record, Halt> {
    let name = record.require_str(users::NAME)?.to_string();
    let display = match record.opt_i64(users::AGE)? {
        Some(age) => format!("{name} ({age})"),
        None => name,
    };
    record.set_extra("display_name", display);
    Ok(record)
}
// docs:end public_user

// ---- presets ---------------------------------------------------------------------------------
// Plain functions that set what several endpoints share, used with `.with(..)`. Read the body
// to see what a preset sets; a later line on the endpoint can still change it.

// docs:start write
/// Every write endpoint of a table that wants it (insert, update, patch): one transaction, and
/// an unknown body key is a 400. `WriteEndpoint` is what lets one function take all three.
pub fn write(endpoint: &mut impl WriteEndpoint) {
    endpoint.transaction().reject_unknown();
}
// docs:end write

// docs:start admin_only
/// Works on every endpoint type (`impl Endpoint`): only admins may call it.
pub fn admin_only(endpoint: &mut impl Endpoint<State = AppState>) {
    endpoint.middleware(middlewares::admin());
}
// docs:end admin_only

// docs:start crud
/// A whole resource in one call: insert, list, show, update, patch and an admin-only delete,
/// with one form. It returns the resource, so a table can add more endpoints. Plain code: copy
/// and change it when a table needs something else.
pub fn crud<'a>(
    api: &'a mut Api,
    path: &'static str,
    table: &'static Table,
    form: Form,
) -> &'a mut kervan::Resource<AppState> {
    let resource = api.resource(path, table);
    resource.insert().form(form.clone());
    resource.paginate(PAGINATE_DEFAULTS);
    resource.show();
    resource.update().form(form.clone());
    resource.patch().form(form);
    resource.delete().with(admin_only);
    resource
}
// docs:end crud
