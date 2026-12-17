//! `Deny`: the answer of a policy rule that does not let a write through.

use crate::error::{ApiError, Halt};

/// A refusal from a policy rule. Turn it into the rule's error with `.into()`:
///
/// ```ignore
/// Err(Deny::because("post.not_owner").into())                       // 403 authorization.denied
/// Err(Deny::because("post.not_owner").note("owner is 7").into())    // the note goes to the log only
/// Err(Deny::hidden().into())                                        // 404, as if the row did not exist
/// ```
#[derive(Debug, Clone)]
pub struct Deny {
    kind: Kind,
    note: Option<String>,
}

#[derive(Debug, Clone)]
enum Kind {
    Because(&'static str),
    Hidden,
}

impl Deny {
    /// `403 authorization.denied` with `params.reason = reason`. The client reads the reason;
    /// write a stable code (`"post.not_owner"`), not a sentence. Kervan adds `params.action`
    /// (and `params.column` for a column rule).
    pub fn because(reason: &'static str) -> Self {
        Self { kind: Kind::Because(reason), note: None }
    }

    /// `404 item.not_found`, the answer of a row outside the scope: for a row whose very
    /// existence the client must not learn.
    pub fn hidden() -> Self {
        Self { kind: Kind::Hidden, note: None }
    }

    /// An explanation for you, never for the client: written to the log (`kervan::policy`, info)
    /// and shown in the inspector.
    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }
}

/// The code Kervan uses for a refusal, and the marker of a hidden one before Kervan names the table.
pub(crate) const DENIED: &str = "authorization.denied";
pub(crate) const HIDDEN: &str = "item.not_found";

impl From<Deny> for Halt {
    fn from(deny: Deny) -> Self {
        let error = match deny.kind {
            Kind::Because(reason) => {
                ApiError::forbidden("authorization.denied", "You are not allowed to do this.").param("reason", reason)
            }
            Kind::Hidden => ApiError::not_found("item.not_found", "The item is not found."),
        };
        if let Some(note) = deny.note {
            tracing::info!(target: "kervan::policy", code = error.code, note = note.as_str(), "write refused");
            crate::inspector::note_detail(&format!("policy: {note}"));
        }
        error.into()
    }
}
