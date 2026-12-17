//! Languages: `Api::languages(["en", "tr"], "en")` and `Api::translate(..)`.
//!
//! - The request language is chosen from `Accept-Language` (the Axe API algorithm) and is
//!   `ctx.req.language()`; every JSON response gets `Content-Language`.
//! - Every error carries a stable `code` and `params`; its `message` is English unless the app's
//!   translation hook (`Api::translate`) or a rule's own wording (`Messages`) gives one.
//! - Data is never translated.

mod catalog;
mod message;
mod negotiate;

pub use message::{Message, Messages, Render, Translate};
pub use negotiate::{Languages, negotiate};
