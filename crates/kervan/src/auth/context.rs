//! What the hooks and senders of an auth's routes get.
//!
//! | Route | Slot | Context |
//! |---|---|---|
//! | login | `before_login` (after the password matched, before anything is handed out) | `AuthCtx` |
//! | login | `after_login_event` | `AuthCtx` |
//! | register | `before_register` (the form, before the row is written) | `RegisterCtx` |
//! | register | `after_register` (the new row, in the transaction) | `AuthCtx` |
//! | register | `after_register_event` | `AuthCtx` |
//! | refresh | `before_refresh` (the user of the refresh token) | `AuthCtx` |
//! | password_forgot, send_verification_email | `send_with` | `TokenMail` |

use std::sync::Arc;

use crate::db::Db;
use crate::hooks::Detach;
use crate::http::Request;
use crate::record::Record;

/// The request and the user it is about.
pub struct AuthCtx<S> {
    pub req: Request,
    pub db: Db,
    pub state: Arc<S>,
    /// The user row (the password hash included: hooks may need it; responses never show it).
    pub user: Record,
}

impl<S: Send + Sync + 'static> Detach for AuthCtx<S> {
    fn detach(&self) -> Self {
        Self { req: self.req.clone(), db: self.db.detached(), state: Arc::clone(&self.state), user: self.user.clone() }
    }
}

/// A sign-up before its row is written: `form` holds the fillable fields, the login and the
/// password hash. Hooks may change it.
pub struct RegisterCtx<S> {
    pub req: Request,
    pub db: Db,
    pub state: Arc<S>,
    pub form: Record,
}

impl<S: Send + Sync + 'static> Detach for RegisterCtx<S> {
    fn detach(&self) -> Self {
        Self { req: self.req.clone(), db: self.db.detached(), state: Arc::clone(&self.state), form: self.form.clone() }
    }
}

/// A token to mail: a password reset or an email verification. The sender builds the link
/// (`https://app.example.com/reset?token=..`) and sends it; Kervan sends nothing itself.
pub struct TokenMail<S> {
    pub req: Request,
    pub state: Arc<S>,
    /// The user row.
    pub user: Record,
    /// The token, as the user must send it back. Never logged by Kervan.
    pub token: String,
    /// Seconds until it expires.
    pub expires_in: u64,
}
