//! Validation rules. Rules are values (functions), not strings, so typos do not compile.
//!
//! ```ignore
//! Rules::new()
//!     .field(EMAIL, [required(), email(), max(255)])
//!     .field(NAME, [required(), min(3), max(50)])
//! ```
//!
//! Every field and every rule runs; the client gets all errors at once:
//! `400`, code `validation`, `"errors": { "email": [{ "code": "required", .. }] }`.
//! Except `required`, rules skip a missing or `null` value.

mod builtin;
mod compare;
pub(crate) mod doc;
mod format;
mod more;
mod presence;
mod rule;
mod set;

pub use builtin::{between, boolean, custom, email, in_list, integer, max, min, numeric, required, string};
pub use compare::{
    after, after_field, after_or_equal, after_or_equal_field, before, before_field, before_or_equal,
    before_or_equal_field, gt, gte, lt, lte,
};
pub use format::{
    array, ascii, date_format, decimal, digits, digits_between, distinct, doesnt_contain, ends_with, hex, ip, ipv4,
    ipv6, json, lowercase, mac_address, multiple_of, size, starts_with, ulid, uppercase,
};
pub use more::{alpha, alpha_dash, alpha_num, date, different, not_in, nullable, regex, same, url, uuid};
pub use presence::{
    accepted, confirmed, declined, filled, present, prohibited, prohibited_if, prohibited_unless, required_if,
    required_unless, required_with, required_with_all, required_without, required_without_all,
};
pub use rule::Rule;
pub use set::Rules;
