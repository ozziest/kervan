use std::sync::Arc;

use crate::http::Request;

type KeyFn = dyn Fn(&Request) -> Option<String> + Send + Sync;

/// Whose requests a limit counts together.
#[derive(Clone)]
pub enum KeyBy {
    /// The client address, `Request::client_ip` (default): the TCP peer, or behind a proxy or
    /// Cloudflare the address `AppConfig::client_ip` finds. In-process tests without a peer share
    /// one bucket.
    Ip,
    /// Same as `Ip`. It used to read the first address in `X-Forwarded-For`, which a client can
    /// forge to get past the limit.
    #[deprecated(note = "use KeyBy::Ip and set AppConfig::client_ip (ClientIp::forwarded_for or ClientIp::cloudflare)")]
    ForwardedFor,
    /// The value of a header, e.g. `KeyBy::Header("x-api-key")`. A request without it shares
    /// one bucket with the others that lack it.
    Header(&'static str),
    /// Your own key: `KeyBy::custom(|req| req.extension::<AuthUser>().map(|u| u.id.to_string()))`.
    Custom(Arc<KeyFn>),
}

impl KeyBy {
    pub fn custom(f: impl Fn(&Request) -> Option<String> + Send + Sync + 'static) -> Self {
        KeyBy::Custom(Arc::new(f))
    }

    /// The bucket of `req`; `"-"` when the request has no key.
    pub(crate) fn of(&self, req: &Request) -> String {
        let key = match self {
            #[allow(deprecated)]
            KeyBy::Ip | KeyBy::ForwardedFor => req.client_ip().map(|ip| ip.to_string()),
            KeyBy::Header(name) => req.header(name).map(str::to_string),
            KeyBy::Custom(f) => f(req),
        };
        key.filter(|k| !k.is_empty())
            .unwrap_or_else(|| "-".to_string())
    }
}

impl std::fmt::Debug for KeyBy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            KeyBy::Ip => f.write_str("ip"),
            #[allow(deprecated)]
            KeyBy::ForwardedFor => f.write_str("ip (was x-forwarded-for)"),
            KeyBy::Header(name) => write!(f, "header {name}"),
            KeyBy::Custom(_) => f.write_str("custom"),
        }
    }
}
