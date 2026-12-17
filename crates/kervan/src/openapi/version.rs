//! `Resource::version`: the `ETag` response header, `If-Match` / `If-None-Match` request headers,
//! and the `304`, `412` and `428` answers.

use serde_json::{Value, json};

use super::operation::Op;
use super::responses::Errors;
use crate::context::EndpointKind as K;

pub(crate) fn apply(op: &mut Op<'_>, errors: &Errors) {
    let Some(version) = op.info.version else { return };
    let required = version.require_if_match;
    match op.info.kind {
        K::Show => {
            op.line("The response has an `ETag`. Send it back as `If-None-Match`: an unchanged item answers `304` with no body.");
            op.params(vec![header("If-None-Match", false, "The `ETag` of the copy the client holds.")]);
            etag_on(op, "200");
            op.respond("304", json!({ "description": "Not modified: the item still has this `ETag`. No body." }));
        }
        K::Insert | K::Upsert => {
            etag_on(op, "200");
            etag_on(op, "201");
        }
        K::Update | K::Patch | K::Delete | K::ForceDelete => {
            op.line(if required {
                "Send `If-Match` with the item's `ETag` (from a read or the last write): the write happens only if \
                 nobody changed the item since (`412` otherwise). Without `If-Match` the answer is `428`."
            } else {
                "Send `If-Match` with the item's `ETag` (from a read or the last write): the write happens only if \
                 nobody changed the item since (`412` otherwise). Without it the write is not conditional."
            });
            op.params(vec![header("If-Match", required, "The `ETag` of the item as the client last read it, or `*`.")]);
            etag_on(op, "200");
            op.respond("412", errors.error("The item was changed after you read it. Read it again and retry."));
            if required {
                op.respond("428", errors.error("This request needs an If-Match header with the item's ETag."));
            }
        }
        _ => {}
    }
}

fn header(name: &str, required: bool, description: &str) -> Value {
    json!({ "name": name, "in": "header", "required": required, "description": description, "schema": { "type": "string" } })
}

/// Adds the `ETag` header to a response the operation already has.
fn etag_on(op: &mut Op<'_>, status: &str) {
    let Some(response) = op.value["responses"].get_mut(status) else { return };
    response["headers"]["ETag"] = json!({
        "description": "The item's version. Send it as `If-Match` to write, or `If-None-Match` to read.",
        "schema": { "type": "string" }
    });
}
