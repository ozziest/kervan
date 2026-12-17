//! Opaque tokens: 32 random bytes, base64url, behind a short prefix that says what the token is
//! (`kvs_` session, `kva_` access, `kvr_` refresh, `kvp_` password reset, `kve_` email
//! verification; API keys take the guard's prefix).
//!
//! A store keeps only the digest (BLAKE3 in key derivation mode), never the token. The tokens
//! are 256 random bits, so a leaked digest cannot be turned back into a token by guessing; no
//! secret key is needed for that, and none has to be configured.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use crate::error::Halt;

/// A new token: `prefix` + 43 characters of base64url.
pub fn generate(prefix: &str) -> Result<String, Halt> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| Halt::internal(format!("no random bytes for a token: {e}")))?;
    Ok(format!("{prefix}{}", URL_SAFE_NO_PAD.encode(bytes)))
}

/// A random id (128 bits, 32 hex characters): a login's family, a key's id.
pub fn random_id() -> Result<String, Halt> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| Halt::internal(format!("no random bytes for an id: {e}")))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// What a store keeps for `token`: 64 hex characters.
pub fn digest(token: &str) -> String {
    blake3::derive_key("kervan auth token v1", token.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A token as a client could have sent it: printable ASCII, not too long. Anything else is
/// refused before it reaches a store.
pub(crate) fn plausible(token: &str) -> bool {
    !token.is_empty() && token.len() <= 512 && token.bytes().all(|b| b.is_ascii_graphic())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_random_and_prefixed() {
        let a = generate("kvs_").unwrap();
        let b = generate("kvs_").unwrap();
        assert!(a.starts_with("kvs_"));
        assert_eq!(a.len(), 4 + 43);
        assert_ne!(a, b);
        assert_eq!(random_id().unwrap().len(), 32);
    }

    #[test]
    fn digests_are_stable_and_never_the_token() {
        let token = generate("kva_").unwrap();
        assert_eq!(digest(&token), digest(&token));
        assert_eq!(digest(&token).len(), 64);
        assert!(!digest(&token).contains(&token[4..]));
        assert_ne!(digest("a"), digest("b"));
    }

    #[test]
    fn plausible_tokens() {
        assert!(plausible("kvs_abc"));
        assert!(!plausible(""));
        assert!(!plausible("a b"));
        assert!(!plausible(&"a".repeat(513)));
    }
}
