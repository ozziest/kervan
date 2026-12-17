//! Password hashes: argon2id with the OWASP parameters (19 MiB, 2 passes, 1 lane), stored as a
//! PHC string (`$argon2id$v=19$m=19456,t=2,p=1$<salt>$<hash>`).
//!
//! Hashing takes tens of milliseconds of CPU, so it runs on Tokio's blocking pool and never
//! stalls other requests.

use std::sync::OnceLock;

use argon2::password_hash::phc::PasswordHash;
use argon2::{Algorithm, Argon2, Params, PasswordHasher, PasswordVerifier, Version};

use crate::error::Halt;

/// The hasher with the parameters Kervan writes today.
fn hasher() -> Argon2<'static> {
    Argon2::new(Algorithm::Argon2id, Version::V0x13, Params::default())
}

fn hash_now(password: &str) -> Result<String, Halt> {
    let mut salt = [0u8; 16];
    getrandom::fill(&mut salt).map_err(|e| Halt::internal(format!("no random bytes for a password salt: {e}")))?;
    let hash = hasher()
        .hash_password_with_salt(password.as_bytes(), &salt)
        .map_err(|e| Halt::internal(format!("password hash failed: {e}")))?;
    Ok(hash.to_string())
}

/// The PHC string to store for `password`.
///
/// ```
/// # tokio_test_block(async {
/// let stored = kervan::auth::password::hash("correct horse").await?;
/// assert!(kervan::auth::password::verify("correct horse", &stored).await?);
/// # Ok::<(), kervan::Halt>(()) });
/// # fn tokio_test_block<F: std::future::Future<Output = Result<(), kervan::Halt>>>(f: F) {
/// #     tokio::runtime::Runtime::new().unwrap().block_on(f).unwrap();
/// # }
/// ```
pub async fn hash(password: &str) -> Result<String, Halt> {
    let password = password.to_string();
    tokio::task::spawn_blocking(move || hash_now(&password))
        .await
        .map_err(|e| Halt::internal(format!("password hash task failed: {e}")))?
}

/// True when `password` matches the stored PHC string. A string that is not an argon2 hash is a
/// 500 (the column holds something Kervan did not write), never a silent `false`.
pub async fn verify(password: &str, stored: &str) -> Result<bool, Halt> {
    let (password, stored) = (password.to_string(), stored.to_string());
    tokio::task::spawn_blocking(move || verify_now(&password, &stored))
        .await
        .map_err(|e| Halt::internal(format!("password check task failed: {e}")))?
}

fn verify_now(password: &str, stored: &str) -> Result<bool, Halt> {
    let parsed = PasswordHash::new(stored)
        .map_err(|e| Halt::internal(format!("the stored password hash is not a PHC string: {e}")))?;
    // The hash says its own parameters; the hasher only runs them.
    match Argon2::default().verify_password(password.as_bytes(), &parsed) {
        Ok(()) => Ok(true),
        Err(argon2::password_hash::Error::PasswordInvalid) => Ok(false),
        Err(e) => Err(Halt::internal(format!("the stored password hash cannot be checked: {e}"))),
    }
}

/// Runs a full check against a fixed hash and returns `false`. Login calls it when no user has
/// the login, so "no such user" takes as long as "wrong password".
pub async fn verify_dummy(password: &str) -> Result<bool, Halt> {
    static DUMMY: OnceLock<String> = OnceLock::new();
    let stored = match DUMMY.get() {
        Some(hash) => hash.clone(),
        None => {
            let made = hash("kervan dummy password").await?;
            DUMMY.get_or_init(|| made).clone()
        }
    };
    verify(password, &stored).await?;
    Ok(false)
}

/// True when the stored hash was made with other parameters (or another algorithm) than Kervan
/// writes today. Login then stores a new hash of the password it just checked.
pub fn needs_rehash(stored: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(stored) else { return true };
    if parsed.algorithm.as_str() != "argon2id" {
        return true;
    }
    let current = Params::default();
    let get = |name: &str| parsed.params.get_decimal(name);
    get("m") != Some(current.m_cost()) || get("t") != Some(current.t_cost()) || get("p") != Some(current.p_cost())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn hashes_and_verifies() {
        let stored = hash("s3cret!").await.unwrap();
        assert!(stored.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"), "{stored}");
        assert!(verify("s3cret!", &stored).await.unwrap());
        assert!(!verify("S3cret!", &stored).await.unwrap());
        assert!(!needs_rehash(&stored));
        // Two hashes of one password differ (random salt).
        assert_ne!(stored, hash("s3cret!").await.unwrap());
    }

    #[tokio::test]
    async fn old_parameters_need_a_rehash() {
        let weak = Argon2::new(Algorithm::Argon2id, Version::V0x13, Params::new(8192, 1, 1, None).unwrap())
            .hash_password_with_salt(b"pw", b"saltsaltsalt")
            .unwrap()
            .to_string();
        assert!(needs_rehash(&weak));
        assert!(verify("pw", &weak).await.unwrap());
        assert!(needs_rehash("not a hash"));
    }

    #[tokio::test]
    async fn a_column_that_is_not_a_hash_is_an_error() {
        assert!(verify("pw", "plain text").await.is_err());
        assert!(!verify_dummy("anything").await.unwrap());
    }
}
