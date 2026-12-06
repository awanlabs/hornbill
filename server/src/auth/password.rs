//! Password hashing with Argon2id (the `argon2` crate's defaults:
//! Argon2id v19, OWASP-aligned memory/time cost, random salt, PHC string).
//!
//! CPU-heavy (tens of ms): call from `tokio::task::spawn_blocking`, never
//! directly on the async runtime.

use std::sync::OnceLock;

use argon2::Argon2;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};

pub const MIN_PASSWORD_CHARS: usize = 8;
/// Upper bound so a huge "password" can't be used to burn CPU.
pub const MAX_PASSWORD_CHARS: usize = 512;

/// Why a new password was rejected (shown to the user).
pub fn validate_new_password(password: &str) -> Result<(), String> {
    let chars = password.chars().count();
    if chars < MIN_PASSWORD_CHARS {
        return Err(format!("must be at least {MIN_PASSWORD_CHARS} characters"));
    }
    if chars > MAX_PASSWORD_CHARS {
        return Err(format!("must be at most {MAX_PASSWORD_CHARS} characters"));
    }
    Ok(())
}

/// Hash a password to a PHC string (`$argon2id$v=19$…`).
pub fn hash_password(password: &str) -> Result<String, String> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|hash| hash.to_string())
        .map_err(|err| err.to_string())
}

/// Check a password against a stored PHC string. A malformed hash is a
/// mismatch, never a panic.
#[must_use]
pub fn verify_password(password: &str, phc: &str) -> bool {
    PasswordHash::new(phc).is_ok_and(|hash| {
        Argon2::default()
            .verify_password(password.as_bytes(), &hash)
            .is_ok()
    })
}

/// Spend the same time as a real verification, for unknown emails, so
/// response timing doesn't reveal which accounts exist. Always `false`.
#[must_use]
pub fn verify_dummy(password: &str) -> bool {
    static DUMMY: OnceLock<Option<String>> = OnceLock::new();
    let dummy = DUMMY.get_or_init(|| hash_password("hornbill-timing-equaliser").ok());
    if let Some(dummy) = dummy {
        let _ = verify_password(password, dummy);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_verify_and_differ_by_salt() {
        let first = hash_password("correct horse battery").unwrap();
        let second = hash_password("correct horse battery").unwrap();
        assert!(first.starts_with("$argon2id$v=19$"), "{first}");
        assert_ne!(first, second, "random salt per hash");
        assert!(verify_password("correct horse battery", &first));
        assert!(!verify_password("correct horse batterY", &first));
        assert!(!verify_password("anything", "not a phc string"));
        assert!(!verify_dummy("anything"));
    }

    #[test]
    fn validates_length() {
        assert!(validate_new_password("short").is_err());
        assert!(validate_new_password("12345678").is_ok());
        assert!(validate_new_password(&"x".repeat(MAX_PASSWORD_CHARS + 1)).is_err());
        // Counted in characters, not bytes.
        assert!(validate_new_password("ééééééé").is_err());
        assert!(validate_new_password("éééééééé").is_ok());
    }
}
