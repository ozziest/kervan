//! Request and response values used by handlers, hooks and custom routes.

mod client_ip;
mod request;
mod response;
mod upload;
mod urlencoded;

pub use axum::http::{Method, StatusCode};
pub use client_ip::{CLOUDFLARE_RANGES, ClientIp, ClientIpSource};
pub use request::{BodyKind, Request};
pub use response::{Body, Response};
pub use upload::UploadedFile;
pub(crate) use upload::{Limits as UploadLimits, parse as parse_multipart};
pub(crate) use urlencoded::body_object as form_body;
