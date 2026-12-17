//! Requests per client IP in fixed windows: over the limit, 429 with Retry-After.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::http::{HeaderName, HeaderValue, StatusCode};

use super::error::ApiError;
use super::request::Req;

pub struct RateLimit {
    max: u32,
    window: Duration,
    counters: Mutex<HashMap<Option<IpAddr>, (Instant, u32)>>,
}

impl RateLimit {
    pub fn new(max: u32, window: Duration) -> Self {
        Self { max, window, counters: Mutex::default() }
    }

    pub fn check(&self, req: &Req) -> Result<(), ApiError> {
        let now = Instant::now();
        let mut counters = self.counters.lock().unwrap_or_else(|p| p.into_inner());
        let (start, count) = counters.entry(req.ip.map(|a| a.ip())).or_insert((now, 0));
        if now.duration_since(*start) >= self.window {
            (*start, *count) = (now, 0);
        }
        *count += 1;
        if *count <= self.max {
            return Ok(());
        }
        let retry = (self.window - now.duration_since(*start)).as_secs().max(1);
        let header = |name: &'static str, value: String| {
            (HeaderName::from_static(name), HeaderValue::from_str(&value).expect("digits are a valid header"))
        };
        Err(ApiError::Status(
            StatusCode::TOO_MANY_REQUESTS,
            "Rate limit exceeded.".into(),
            vec![
                header("retry-after", retry.to_string()),
                header("x-ratelimit-limit", self.max.to_string()),
                header("x-ratelimit-remaining", "0".into()),
            ],
        ))
    }
}
