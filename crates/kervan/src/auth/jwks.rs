//! `JwtKeys::jwks(url)` (feature `jwks`): the public keys another service publishes.

use std::sync::Arc;
use std::time::{Duration, Instant};

use jsonwebtoken::jwk::JwkSet;
use jsonwebtoken::{Algorithm, DecodingKey};
use tokio::sync::Mutex;

use super::jwt::Refused;

/// Fetched keys older than this are fetched again before use.
const MAX_AGE: Duration = Duration::from_secs(600);
/// An unknown key id fetches again, but not more often than this.
const MIN_INTERVAL: Duration = Duration::from_secs(30);

pub(crate) struct Jwks {
    pub url: &'static str,
    client: reqwest::Client,
    cached: Mutex<Cached>,
}

#[derive(Default)]
struct Cached {
    set: Option<JwkSet>,
    fetched: Option<Instant>,
}

fn local(url: &str) -> bool {
    ["http://localhost", "http://127.0.0.1", "http://[::1]"]
        .iter()
        .any(|start| {
            url.strip_prefix(start)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '/']))
        })
}

impl Jwks {
    pub fn new(url: &'static str) -> Result<Self, String> {
        if !url.starts_with("https://") && !local(url) {
            return Err(format!("the JWKS URL `{url}` is not https:// (http:// only for localhost)"));
        }
        // ring, the provider sqlx uses too (see the OpenSearch client).
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        let tls = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| format!("TLS setup failed: {e}"))?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let client = reqwest::Client::builder()
            .tls_backend_preconfigured(tls)
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(5))
            .build()
            .map_err(|e| format!("HTTP client setup failed: {e}"))?;
        Ok(Self { url, client, cached: Mutex::default() })
    }

    async fn fetch(&self) -> Result<JwkSet, Refused> {
        let response = self
            .client
            .get(self.url)
            .send()
            .await
            .map_err(|e| Refused::Unavailable(format!("JWKS {}: {e}", self.url)))?;
        if !response.status().is_success() {
            return Err(Refused::Unavailable(format!("JWKS {}: status {}", self.url, response.status())));
        }
        let bytes = response
            .bytes()
            .await
            .map_err(|e| Refused::Unavailable(format!("JWKS {}: {e}", self.url)))?;
        serde_json::from_slice(&bytes)
            .map_err(|e| Refused::Unavailable(format!("JWKS {} is not a key set: {e}", self.url)))
    }

    /// The key for a token's header. Only asymmetric algorithms: a published key is public, so
    /// an HMAC "key" from it would let anyone sign.
    pub async fn key(&self, kid: Option<&str>, alg: Algorithm) -> Result<(Algorithm, DecodingKey), Refused> {
        if !matches!(alg, Algorithm::RS256 | Algorithm::ES256 | Algorithm::EdDSA) {
            return Err(Refused::Invalid);
        }
        let mut cached = self.cached.lock().await;
        let stale = cached.fetched.is_none_or(|at| at.elapsed() > MAX_AGE);
        if stale {
            self.refresh(&mut cached).await?;
        }
        if let Some(key) = pick(cached.set.as_ref(), kid, alg)? {
            return Ok((alg, key));
        }
        // An unknown key id: the service may have rotated its keys.
        if cached.fetched.is_some_and(|at| at.elapsed() > MIN_INTERVAL) {
            self.refresh(&mut cached).await?;
            if let Some(key) = pick(cached.set.as_ref(), kid, alg)? {
                return Ok((alg, key));
            }
        }
        Err(Refused::Invalid)
    }

    async fn refresh(&self, cached: &mut Cached) -> Result<(), Refused> {
        match self.fetch().await {
            Ok(set) => {
                cached.set = Some(set);
                cached.fetched = Some(Instant::now());
                Ok(())
            }
            // Old keys stay usable while the service is unreachable.
            Err(e) if cached.set.is_some() => {
                tracing::warn!(target: "kervan", error = ?e, "JWKS refresh failed; using the keys fetched before");
                cached.fetched = Some(Instant::now());
                Ok(())
            }
            Err(e) => Err(e),
        }
    }
}

fn pick(set: Option<&JwkSet>, kid: Option<&str>, alg: Algorithm) -> Result<Option<DecodingKey>, Refused> {
    let Some(set) = set else { return Ok(None) };
    let jwk = match kid {
        Some(kid) => set.find(kid),
        None if set.keys.len() == 1 => set.keys.first(),
        None => None,
    };
    let Some(jwk) = jwk else { return Ok(None) };
    // A key that says its algorithm must say the token's.
    if let Some(key_alg) = jwk.common.key_algorithm
        && format!("{key_alg:?}") != format!("{alg:?}")
    {
        return Err(Refused::Invalid);
    }
    DecodingKey::from_jwk(jwk)
        .map(Some)
        .map_err(|_| Refused::Invalid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_or_localhost() {
        assert!(Jwks::new("https://example.com/.well-known/jwks.json").is_ok());
        assert!(Jwks::new("http://localhost:8080/jwks").is_ok());
        assert!(Jwks::new("http://example.com/jwks").is_err());
        assert!(Jwks::new("http://localhost.evil.com/jwks").is_err());
    }
}
