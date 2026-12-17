//! `Api::mcp_auth`: OAuth 2.1 bearer tokens on the MCP endpoints (MCP specification
//! 2026-07-28, "Authorization"). Kervan neither issues nor stores tokens: an authorization server
//! you choose does, and your `verify` function says what a token is. Kervan applies the rules
//! the specification makes a server responsible for, whatever `verify` returns.

use std::future::Future;
use std::sync::Arc;

use axum::http::{HeaderMap, StatusCode};

use crate::hooks::BoxFuture;

/// What your `verify` function found out about a token.
#[derive(Clone, Debug)]
pub struct TokenInfo {
    /// Who the token belongs to, e.g. a user id. Your middlewares read it through
    /// `ctx.req.mcp_token()`.
    pub subject: String,
    /// The resources the token was issued for (`aud`). Must hold this endpoint's URL
    /// (`{public url}{prefix}/mcp/{profile}`), else `401`: a token issued for another service is
    /// never accepted.
    pub audience: Vec<String>,
    /// The scopes the token grants.
    pub scopes: Vec<String>,
    /// When the token stops being valid. A past time is `401`.
    pub expires_at: chrono::DateTime<chrono::Utc>,
}

/// Why `verify` refused a token.
#[derive(Clone, Debug)]
pub enum TokenError {
    /// Unknown, revoked, badly signed...: `401` with `error="invalid_token"`.
    Invalid,
    /// It could not be checked now (the authorization server is down): `503`. The reason is
    /// logged, not sent.
    Unavailable(String),
}

type Verify<S> = dyn Fn(String, Arc<S>) -> BoxFuture<Result<TokenInfo, TokenError>> + Send + Sync;

/// Bearer tokens on every MCP endpoint of the app.
///
/// ```ignore
/// api.mcp_auth(
///     McpAuth::new("https://api.example.com", verify_token)        // where clients reach the app
///         .authorization_server("https://auth.example.com"),      // who issues the tokens
/// );
///
/// async fn verify_token(token: String, state: Arc<AppState>) -> Result<TokenInfo, TokenError> {
///     // check a JWT, or look the token up: Kervan does not know how
/// }
/// ```
///
/// What Kervan does on every request, whatever `verify` returns:
/// - The token is read from `Authorization: Bearer ..` only; `access_token` in the query string
///   is `400`.
/// - No token, a refused one, a token whose `audience` lacks this endpoint, or an expired one:
///   `401` with `WWW-Authenticate: Bearer resource_metadata=".."`, which tells the client where
///   to log in.
/// - A tool whose scopes the token lacks: `403` with `error="insufficient_scope"` and every
///   scope the tool needs.
/// - `GET /.well-known/oauth-protected-resource{prefix}/mcp/{profile}` describes the endpoint
///   (RFC 9728): its URL, the authorization servers, the scopes.
/// - The route runs without the `Authorization` header (the token is not passed on); it reads
///   the checked token from `ctx.req.mcp_token()`. Cached endpoints skip the cache for these
///   calls, since a cache scope keyed on `authorization` would no longer tell callers apart.
pub struct McpAuth<S> {
    pub(crate) public_url: &'static str,
    pub(crate) servers: Vec<&'static str>,
    verify: Arc<Verify<S>>,
    /// Unusable JWT keys given to [`McpAuth::jwt`] (`KERVAN-E065`).
    key_problem: Option<String>,
}

impl<S: Send + Sync + 'static> McpAuth<S> {
    /// `public_url` is where clients reach the app, scheme and host only:
    /// `"https://api.example.com"` (`http://` only for `localhost`, `127.0.0.1` and `[::1]`;
    /// `KERVAN-E065`).
    pub fn new<F, Fut>(public_url: &'static str, verify: F) -> Self
    where
        F: Fn(String, Arc<S>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<TokenInfo, TokenError>> + Send + 'static,
    {
        Self {
            public_url,
            servers: Vec::new(),
            verify: Arc::new(move |token, state| Box::pin(verify(token, state))),
            key_problem: None,
        }
    }

    /// Tokens that are JWTs signed by `keys` (feature `jwt`), with this `issuer` (`iss`): the
    /// same checks as `Guard::jwt`, so one set of keys (often `JwtKeys::jwks(..)` of your
    /// authorization server) serves both. Claims read: `sub`, `aud` (a string or a list),
    /// `exp`, and the scopes from `scope` (space-separated) or `scp` (a list).
    ///
    /// ```ignore
    /// api.mcp_auth(
    ///     McpAuth::jwt("https://api.example.com", JwtKeys::jwks("https://auth.example.com/.well-known/jwks.json"), "https://auth.example.com")
    ///         .authorization_server("https://auth.example.com"),
    /// );
    /// ```
    #[cfg(feature = "jwt")]
    pub fn jwt(public_url: &'static str, keys: crate::auth::JwtKeys, issuer: &'static str) -> Self {
        let key_problem = keys.problem().map(str::to_string);
        let rules = crate::auth::jwt_rules(issuer);
        let keys = Arc::new(keys);
        let verify = move |token: String, _state: Arc<S>| {
            let (keys, rules) = (Arc::clone(&keys), rules.clone());
            async move { crate::auth::verify_for_mcp(&keys, &rules, &token).await }
        };
        let mut auth = Self::new(public_url, verify);
        auth.key_problem = key_problem;
        auth
    }

    /// An authorization server that issues tokens for this app (appends; at least one,
    /// `KERVAN-E065`). Clients find its login page from its own metadata.
    pub fn authorization_server(mut self, url: &'static str) -> Self {
        self.servers.push(url);
        self
    }
}

/// A refused request, as the specification wants it answered.
#[derive(Debug)]
pub(crate) enum Denied {
    /// `400`: a token in the query string, or a malformed `Authorization` header.
    BadRequest(&'static str),
    /// `401`; `Some` is the `error_description` of a refused token, `None` a missing one.
    Unauthorized(Option<&'static str>),
    /// `403 insufficient_scope`, with every scope the operation needs.
    Forbidden(Vec<String>),
    /// `503`: `verify` could not check the token.
    Unavailable,
}

impl Denied {
    pub(crate) fn status(&self) -> StatusCode {
        match self {
            Denied::BadRequest(_) => StatusCode::BAD_REQUEST,
            Denied::Unauthorized(_) => StatusCode::UNAUTHORIZED,
            Denied::Forbidden(_) => StatusCode::FORBIDDEN,
            Denied::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        }
    }

    pub(crate) fn message(&self) -> String {
        match self {
            Denied::BadRequest(why) => (*why).to_string(),
            Denied::Unauthorized(None) => "A bearer token is required.".into(),
            Denied::Unauthorized(Some(why)) => (*why).to_string(),
            Denied::Forbidden(scopes) => format!("The token lacks a scope this tool needs: {}.", scopes.join(" ")),
            Denied::Unavailable => "The token cannot be checked now.".into(),
        }
    }

    /// The `WWW-Authenticate` value (`None` for `503`).
    pub(crate) fn challenge(&self, metadata_url: &str, scopes: &[&str]) -> Option<String> {
        let mut parts = vec![format!("resource_metadata=\"{metadata_url}\"")];
        match self {
            Denied::Unauthorized(None) => {}
            Denied::Unauthorized(Some(why)) => {
                parts.push("error=\"invalid_token\"".into());
                parts.push(format!("error_description=\"{why}\""));
            }
            Denied::BadRequest(why) => {
                parts.push("error=\"invalid_request\"".into());
                parts.push(format!("error_description=\"{why}\""));
            }
            Denied::Forbidden(needed) => {
                parts.push("error=\"insufficient_scope\"".into());
                parts.push(format!("scope=\"{}\"", needed.join(" ")));
                return Some(format!("Bearer {}", parts.join(", ")));
            }
            Denied::Unavailable => return None,
        }
        if !scopes.is_empty() {
            parts.push(format!("scope=\"{}\"", scopes.join(" ")));
        }
        Some(format!("Bearer {}", parts.join(", ")))
    }
}

impl<S: Send + Sync + 'static> McpAuth<S> {
    /// The token of a request: the header only, never the query string.
    pub(crate) fn token<'a>(&self, headers: &'a HeaderMap, query: Option<&str>) -> Result<&'a str, Denied> {
        let in_query = query
            .unwrap_or("")
            .split('&')
            .any(|pair| pair.split('=').next() == Some("access_token"));
        if in_query {
            return Err(Denied::BadRequest("A token must not be sent in the query string."));
        }
        let mut values = headers.get_all(axum::http::header::AUTHORIZATION).iter();
        let Some(value) = values.next() else {
            return Err(Denied::Unauthorized(None));
        };
        if values.next().is_some() {
            return Err(Denied::BadRequest("More than one Authorization header."));
        }
        let value = value
            .to_str()
            .map_err(|_| Denied::BadRequest("The Authorization header is not text."))?;
        match value.split_once(' ') {
            Some((scheme, token)) if scheme.eq_ignore_ascii_case("bearer") && !token.trim().is_empty() => {
                Ok(token.trim())
            }
            _ => Err(Denied::Unauthorized(None)),
        }
    }

    /// `verify`, then the rules Kervan always applies: audience and expiry.
    pub(crate) async fn check(&self, token: &str, resource: &str, state: Arc<S>) -> Result<TokenInfo, Denied> {
        let info = match (self.verify)(token.to_string(), state).await {
            Ok(info) => info,
            Err(TokenError::Invalid) => return Err(Denied::Unauthorized(Some("The token is not valid."))),
            Err(TokenError::Unavailable(reason)) => {
                tracing::error!(target: "kervan", %reason, "mcp: the token could not be checked");
                return Err(Denied::Unavailable);
            }
        };
        if !info.audience.iter().any(|a| a == resource) {
            return Err(Denied::Unauthorized(Some("The token was not issued for this server.")));
        }
        if info.expires_at <= chrono::Utc::now() {
            return Err(Denied::Unauthorized(Some("The token has expired.")));
        }
        Ok(info)
    }

    /// `KERVAN-E065` problems.
    pub(crate) fn problems(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(problem) = &self.key_problem {
            out.push(format!("JWT keys: {problem}"));
        }
        if let Err(why) = origin_only(self.public_url) {
            out.push(format!("public url `{}`: {why}", self.public_url));
        }
        if self.servers.is_empty() {
            out.push("no authorization server: clients would not know where to log in.".into());
        }
        for server in &self.servers {
            if let Err(why) = secure_url(server) {
                out.push(format!("authorization server `{server}`: {why}"));
            }
        }
        out
    }
}

/// `https://host[:port]` (or `http://` on a loopback host), with no path, query or fragment.
fn origin_only(url: &str) -> Result<(), &'static str> {
    secure_url(url)?;
    let rest = url.split_once("://").map(|(_, rest)| rest).unwrap_or("");
    if rest.contains(['/', '?', '#']) {
        return Err("give the scheme and host only, without a path or a trailing `/`.");
    }
    Ok(())
}

fn secure_url(url: &str) -> Result<(), &'static str> {
    let Some((scheme, rest)) = url.split_once("://") else {
        return Err("not an absolute URL.");
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() || host.contains('@') {
        return Err("no host, or credentials in the URL.");
    }
    let name = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => host.split(':').next().unwrap_or(""),
    };
    match scheme {
        "https" => Ok(()),
        "http" if matches!(name, "localhost" | "127.0.0.1" | "::1") => Ok(()),
        _ => Err("use https (http only on localhost)."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        assert!(origin_only("https://api.example.com").is_ok());
        assert!(origin_only("http://localhost:3000").is_ok());
        assert!(origin_only("http://[::1]:3000").is_ok());
        assert!(origin_only("http://api.example.com").is_err());
        assert!(origin_only("https://api.example.com/").is_err());
        assert!(origin_only("https://user@api.example.com").is_err());
        assert!(origin_only("api.example.com").is_err());
        assert!(secure_url("https://auth.example.com/tenant1").is_ok());
    }

    #[test]
    fn challenges() {
        let url = "https://a.example/.well-known/oauth-protected-resource/mcp/x";
        assert_eq!(
            Denied::Unauthorized(None)
                .challenge(url, &["read"])
                .unwrap(),
            format!("Bearer resource_metadata=\"{url}\", scope=\"read\"")
        );
        let forbidden = Denied::Forbidden(vec!["a".into(), "b".into()])
            .challenge(url, &[])
            .unwrap();
        assert!(forbidden.ends_with("error=\"insufficient_scope\", scope=\"a b\""));
    }
}
