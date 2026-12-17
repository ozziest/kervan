//! Services the hooks reach through `ctx.state` (`AppState` in `app.rs`).
//!
//! `Mailer` is a stand-in mail service. A real project would call an SMTP or HTTP API here; this one keeps
//! an in-memory outbox so tests can see what was sent.

use std::sync::Mutex;

use kervan::Halt;

#[derive(Default)]
pub struct Mailer {
    outbox: Mutex<Vec<String>>,
    links: Mutex<Vec<(String, String)>>,
}

impl Mailer {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn send_welcome(&self, email: &str) -> Result<(), Halt> {
        tracing::info!(%email, "sending welcome email");
        self.outbox
            .lock()
            .map_err(|_| Halt::internal("mailer outbox lock poisoned"))?
            .push(email.to_string());
        Ok(())
    }

    /// A mail with a link that carries `token` (password reset, email verification). A real
    /// mailer would put the token in a link to the web app, which posts it back.
    pub async fn send_link(&self, email: &str, token: &str) -> Result<(), Halt> {
        tracing::info!(%email, "sending a link");
        self.links
            .lock()
            .map_err(|_| Halt::internal("mailer outbox lock poisoned"))?
            .push((email.to_string(), token.to_string()));
        Ok(())
    }

    /// `(address, token)` of every link mail sent.
    pub fn links(&self) -> Vec<(String, String)> {
        self.links.lock().map(|l| l.clone()).unwrap_or_default()
    }

    /// Addresses that received a welcome email.
    pub fn sent(&self) -> Vec<String> {
        self.outbox.lock().map(|o| o.clone()).unwrap_or_default()
    }
}
