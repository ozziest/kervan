//! JSON Web Tokens (feature `jwt`): `JwtKeys` and the checks a guard runs.
//!
//! - The algorithm is fixed by the keys; a token that names another one (`none`, or HS256 signed
//!   with a public key) is refused before its signature is looked at.
//! - `exp` is required; `iss` and `aud` are required and compared when the guard names them.
//! - Kervan signs with HS256, EdDSA or ES256. RS256 keys only verify (tokens another service
//!   issued): Kervan never signs with RSA.

use std::sync::Arc;

use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation};
use serde_json::{Map, Value};

use crate::error::Halt;

/// The keys of a JWT guard.
#[derive(Clone)]
pub struct JwtKeys(pub(crate) Arc<Keys>);

pub(crate) enum Keys {
    Fixed {
        algorithm: Algorithm,
        encoding: Option<EncodingKey>,
        decoding: DecodingKey,
    },
    /// Refused at build (`KERVAN-E073`) with this reason.
    Broken(String),
    #[cfg(feature = "jwks")]
    Jwks(Arc<super::jwks::Jwks>),
}

impl std::fmt::Debug for JwtKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.describe())
    }
}

fn broken(reason: String) -> JwtKeys {
    JwtKeys(Arc::new(Keys::Broken(reason)))
}

fn fixed(algorithm: Algorithm, encoding: Option<EncodingKey>, decoding: DecodingKey) -> JwtKeys {
    JwtKeys(Arc::new(Keys::Fixed { algorithm, encoding, decoding }))
}

impl JwtKeys {
    /// One shared secret signs and verifies (HMAC-SHA256). At least 32 bytes
    /// (`openssl rand -hex 32`), else `KERVAN-E073`. Read it from the environment.
    pub fn hs256(secret: &str) -> Self {
        if secret.len() < 32 {
            return broken(format!(
                "the HS256 secret has {} bytes; it needs at least 32 (e.g. `openssl rand -hex 32`)",
                secret.len()
            ));
        }
        match (EncodingKey::from_secret(secret.as_bytes()), DecodingKey::from_secret(secret.as_bytes())) {
            (Ok(encoding), Ok(decoding)) => fixed(Algorithm::HS256, Some(encoding), decoding),
            (Err(e), _) | (_, Err(e)) => broken(format!("the HS256 secret cannot be used: {e}")),
        }
    }

    /// An Ed25519 key pair in PEM (PKCS#8 private key, SPKI public key): signs and verifies.
    /// Services that only verify get the public key.
    pub fn eddsa_pem(private_pem: &str, public_pem: &str) -> Self {
        match (EncodingKey::from_ed_pem(private_pem.as_bytes()), DecodingKey::from_ed_pem(public_pem.as_bytes())) {
            (Ok(encoding), Ok(decoding)) => fixed(Algorithm::EdDSA, Some(encoding), decoding),
            (Err(e), _) => broken(format!("the EdDSA private key PEM cannot be read: {e}")),
            (_, Err(e)) => broken(format!("the EdDSA public key PEM cannot be read: {e}")),
        }
    }

    /// A P-256 key pair in PEM (PKCS#8 private key, SPKI public key): signs and verifies (ES256).
    pub fn es256_pem(private_pem: &str, public_pem: &str) -> Self {
        match (EncodingKey::from_ec_pem(private_pem.as_bytes()), DecodingKey::from_ec_pem(public_pem.as_bytes())) {
            (Ok(encoding), Ok(decoding)) => fixed(Algorithm::ES256, Some(encoding), decoding),
            (Err(e), _) => broken(format!("the ES256 private key PEM cannot be read: {e}")),
            (_, Err(e)) => broken(format!("the ES256 public key PEM cannot be read: {e}")),
        }
    }

    /// Verifies EdDSA tokens with a public key in PEM; cannot sign.
    pub fn eddsa_public_pem(public_pem: &str) -> Self {
        match DecodingKey::from_ed_pem(public_pem.as_bytes()) {
            Ok(decoding) => fixed(Algorithm::EdDSA, None, decoding),
            Err(e) => broken(format!("the EdDSA public key PEM cannot be read: {e}")),
        }
    }

    /// Verifies ES256 tokens with a public key in PEM; cannot sign.
    pub fn es256_public_pem(public_pem: &str) -> Self {
        match DecodingKey::from_ec_pem(public_pem.as_bytes()) {
            Ok(decoding) => fixed(Algorithm::ES256, None, decoding),
            Err(e) => broken(format!("the ES256 public key PEM cannot be read: {e}")),
        }
    }

    /// Verifies RS256 tokens with a public key in PEM; cannot sign.
    pub fn rs256_public_pem(public_pem: &str) -> Self {
        match DecodingKey::from_rsa_pem(public_pem.as_bytes()) {
            Ok(decoding) => fixed(Algorithm::RS256, None, decoding),
            Err(e) => broken(format!("the RS256 public key PEM cannot be read: {e}")),
        }
    }

    /// The keys another service publishes (feature `jwks`), e.g.
    /// `"https://example.eu.auth0.com/.well-known/jwks.json"`. Fetched on first use, again every
    /// 10 minutes and when a token names a key id it does not know (at most every 30 seconds).
    /// RS256, ES256 and EdDSA keys; verifies only. `https://` only (`http://` for localhost),
    /// else `KERVAN-E073`.
    #[cfg(feature = "jwks")]
    pub fn jwks(url: &'static str) -> Self {
        match super::jwks::Jwks::new(url) {
            Ok(jwks) => JwtKeys(Arc::new(Keys::Jwks(Arc::new(jwks)))),
            Err(reason) => broken(reason),
        }
    }

    pub(crate) fn can_sign(&self) -> bool {
        matches!(&*self.0, Keys::Fixed { encoding: Some(_), .. })
    }

    pub(crate) fn problem(&self) -> Option<&str> {
        match &*self.0 {
            Keys::Broken(reason) => Some(reason),
            _ => None,
        }
    }

    pub(crate) fn describe(&self) -> String {
        match &*self.0 {
            Keys::Fixed { algorithm, encoding, .. } => {
                format!("{algorithm:?}{}", if encoding.is_some() { "" } else { ", verify only" })
            }
            Keys::Broken(_) => "unusable keys".into(),
            #[cfg(feature = "jwks")]
            Keys::Jwks(jwks) => format!("JWKS {}", jwks.url),
        }
    }
}

/// What a JWT guard checks besides the signature.
#[derive(Clone, Debug, Default)]
pub(crate) struct JwtRules {
    pub issuer: Option<String>,
    pub audience: Option<String>,
    pub leeway: u64,
}

/// Reserved claims a `.claims(..)` function may not set.
pub(crate) const RESERVED: [&str; 7] = ["sub", "exp", "iat", "nbf", "iss", "aud", "sid"];

/// Signs `claims` (the caller adds `sub`, `exp`, `iat`, `iss`, `aud`, `sid`).
pub(crate) fn sign(keys: &JwtKeys, claims: &Map<String, Value>) -> Result<String, Halt> {
    match &*keys.0 {
        Keys::Fixed { algorithm, encoding: Some(encoding), .. } => {
            jsonwebtoken::encode(&Header::new(*algorithm), claims, encoding)
                .map_err(|e| Halt::internal(format!("JWT signing failed: {e}")))
        }
        _ => Err(Halt::internal("these JWT keys cannot sign (Api::build should have refused them)")),
    }
}

/// Why a token was refused.
#[derive(Debug, PartialEq)]
pub(crate) enum Refused {
    /// Bad signature, wrong algorithm, issuer or audience, malformed.
    Invalid,
    Expired,
    /// The keys could not be fetched (JWKS).
    Unavailable(String),
}

/// The claims of a valid token. `sub` must be a string.
pub(crate) async fn verify(keys: &JwtKeys, rules: &JwtRules, token: &str) -> Result<Map<String, Value>, Refused> {
    let (algorithm, decoding) = match &*keys.0 {
        Keys::Fixed { algorithm, decoding, .. } => (*algorithm, decoding.clone()),
        Keys::Broken(_) => return Err(Refused::Unavailable("the JWT keys are unusable".into())),
        #[cfg(feature = "jwks")]
        Keys::Jwks(jwks) => {
            let header = jsonwebtoken::decode_header(token).map_err(|_| Refused::Invalid)?;
            jwks.key(header.kid.as_deref(), header.alg).await?
        }
    };
    let mut validation = Validation::new(algorithm);
    validation.leeway = rules.leeway;
    validation.validate_nbf = true;
    let mut required = vec!["exp", "sub"];
    if let Some(issuer) = &rules.issuer {
        validation.set_issuer(&[issuer]);
        required.push("iss");
    }
    match &rules.audience {
        Some(audience) => {
            validation.set_audience(&[audience]);
            required.push("aud");
        }
        // A token with an `aud` while the guard names none: nothing to compare it with.
        None => validation.validate_aud = false,
    }
    validation.set_required_spec_claims(&required);
    let data =
        jsonwebtoken::decode::<Map<String, Value>>(token, &decoding, &validation).map_err(|e| match e.kind() {
            jsonwebtoken::errors::ErrorKind::ExpiredSignature => Refused::Expired,
            _ => Refused::Invalid,
        })?;
    match data.claims.get("sub") {
        Some(Value::String(s)) if !s.is_empty() => Ok(data.claims),
        _ => Err(Refused::Invalid),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claims(sub: &str, exp_in: i64) -> Map<String, Value> {
        let now = chrono::Utc::now().timestamp();
        let mut m = Map::new();
        m.insert("sub".into(), Value::from(sub));
        m.insert("exp".into(), Value::from(now + exp_in));
        m
    }

    const SECRET: &str = "0123456789abcdef0123456789abcdef";

    #[tokio::test]
    async fn signs_and_verifies_hs256() {
        let keys = JwtKeys::hs256(SECRET);
        let token = sign(&keys, &claims("7", 60)).unwrap();
        let got = verify(&keys, &JwtRules::default(), &token).await.unwrap();
        assert_eq!(got["sub"], "7");
    }

    #[tokio::test]
    async fn refuses_expired_tampered_and_other_keys() {
        let keys = JwtKeys::hs256(SECRET);
        let old = sign(&keys, &claims("7", -120)).unwrap();
        assert_eq!(verify(&keys, &JwtRules::default(), &old).await, Err(Refused::Expired));
        let other = JwtKeys::hs256("ffffffffffffffffffffffffffffffff");
        let token = sign(&other, &claims("7", 60)).unwrap();
        assert_eq!(verify(&keys, &JwtRules::default(), &token).await, Err(Refused::Invalid));
        assert_eq!(verify(&keys, &JwtRules::default(), "not.a.token").await, Err(Refused::Invalid));
    }

    #[tokio::test]
    async fn alg_none_is_refused() {
        let keys = JwtKeys::hs256(SECRET);
        use base64::Engine;
        let b64 = |v: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v);
        let exp = chrono::Utc::now().timestamp() + 60;
        let token =
            format!("{}.{}.", b64(r#"{"alg":"none","typ":"JWT"}"#), b64(&format!(r#"{{"sub":"7","exp":{exp}}}"#)));
        assert_eq!(verify(&keys, &JwtRules::default(), &token).await, Err(Refused::Invalid));
    }

    #[tokio::test]
    async fn issuer_and_audience_are_required_when_named() {
        let keys = JwtKeys::hs256(SECRET);
        let rules = JwtRules { issuer: Some("https://api".into()), audience: Some("app".into()), leeway: 0 };
        let bare = sign(&keys, &claims("7", 60)).unwrap();
        assert_eq!(verify(&keys, &rules, &bare).await, Err(Refused::Invalid));
        let mut full = claims("7", 60);
        full.insert("iss".into(), "https://api".into());
        full.insert("aud".into(), "app".into());
        assert!(
            verify(&keys, &rules, &sign(&keys, &full).unwrap())
                .await
                .is_ok()
        );
        full.insert("aud".into(), "other".into());
        assert_eq!(verify(&keys, &rules, &sign(&keys, &full).unwrap()).await, Err(Refused::Invalid));
    }

    #[test]
    fn short_secrets_and_bad_pems_are_reported() {
        assert!(JwtKeys::hs256("short").problem().is_some());
        assert!(JwtKeys::eddsa_public_pem("nope").problem().is_some());
        assert!(JwtKeys::hs256(SECRET).can_sign());
        assert!(!JwtKeys::rs256_public_pem("nope").can_sign());
    }
}
