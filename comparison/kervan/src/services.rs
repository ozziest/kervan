//! Services the hooks reach through `ctx.state` (`AppState` in `app.rs`).
//!
//! `Mailer` is a stand-in mail service. A real project would call an SMTP or HTTP API here; this one keeps
//! an in-memory outbox so tests can see what was sent.

use std::sync::Mutex;

use kervan::Halt;

#[derive(Default)]
pub struct Mailer {
    outbox: Mutex<Vec<String>>,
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

    /// Addresses that received a welcome email.
    pub fn sent(&self) -> Vec<String> {
        self.outbox.lock().map(|o| o.clone()).unwrap_or_default()
    }
}
