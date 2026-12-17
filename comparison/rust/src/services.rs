//! A stand-in mail service: keeps an outbox so tests can see what was sent.

use std::sync::Mutex;

#[derive(Default)]
pub struct Mailer {
    outbox: Mutex<Vec<String>>,
}

impl Mailer {
    pub async fn send_welcome(&self, email: &str) {
        tracing::info!(%email, "sending welcome email");
        self.outbox
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(email.to_string());
    }

    /// Addresses that received a welcome email.
    pub fn sent(&self) -> Vec<String> {
        self.outbox.lock().map(|o| o.clone()).unwrap_or_default()
    }
}
