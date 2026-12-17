/// Application settings. A plain struct; change fields with struct update syntax:
///
/// ```
/// let config = kervan::AppConfig { port: 8080, ..kervan::AppConfig::default() };
/// ```
#[derive(Debug, Clone)]
pub struct AppConfig {
    pub host: String,
    pub port: u16,
    /// Adds `x-powered-by: Kervan`.
    pub powered_by_header: bool,
    /// Maximum request body size in bytes (larger → 413).
    pub request_body_limit: usize,
    /// Development aid: adds an `x-kervan-steps` header (JSON array of the steps that ran).
    /// Keep it off in production.
    pub steps_header: bool,
    /// `multipart/form-data`: the most files one request may carry (more → 400).
    pub upload_max_files: usize,
    /// `multipart/form-data`: the largest single part (file or text) in bytes (larger → 413). The whole body is
    /// still capped by `request_body_limit`; raise that too for large uploads.
    pub upload_max_file_size: usize,
    /// Which address is the client (`Request::client_ip`): the TCP peer (default), or a header
    /// set by a proxy you trust. Behind a proxy or Cloudflare, set this, or every client shares
    /// the proxy's address.
    pub client_ip: crate::http::ClientIp,
    /// On SIGTERM or Ctrl-C, how long `serve` waits for running requests, events and search
    /// syncs before it stops anyway (30 s). Keep it under your platform's kill timeout.
    pub shutdown_timeout: std::time::Duration,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            host: "localhost".into(),
            port: 3000,
            powered_by_header: true,
            request_body_limit: 2 * 1024 * 1024,
            steps_header: false,
            upload_max_files: 10,
            upload_max_file_size: 10 * 1024 * 1024,
            client_ip: crate::http::ClientIp::direct(),
            shutdown_timeout: std::time::Duration::from_secs(30),
        }
    }
}
