//! Session tokens and API keys: 32 random bytes from the OS RNG. Only their
//! sha256 is stored, so a database leak doesn't hand out live credentials.
//! Lookup is by hash (an index lookup), so there is no timing side channel.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use sha2::{Digest, Sha256};

/// Prefix that makes API keys recognisable (e.g. in secret scanners).
pub const API_KEY_PREFIX: &str = "hbk_";
/// Characters of an API key kept in clear text so users can tell keys apart.
const SHOWN_PREFIX_CHARS: usize = 12;

fn random_secret() -> Result<String, getrandom::Error> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes)?;
    Ok(B64.encode(bytes))
}

/// A new browser session token (goes in the cookie).
pub fn new_session_token() -> Result<String, getrandom::Error> {
    random_secret()
}

/// A new API key and the short prefix to display for it.
pub fn new_api_key() -> Result<(String, String), getrandom::Error> {
    let key = format!("{API_KEY_PREFIX}{}", random_secret()?);
    let shown = key.chars().take(SHOWN_PREFIX_CHARS).collect();
    Ok((key, shown))
}

/// What is stored and looked up for a token or key.
#[must_use]
pub fn hash_secret(secret: &str) -> Vec<u8> {
    Sha256::digest(secret.as_bytes()).to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_random_url_safe_and_long() {
        let a = new_session_token().unwrap();
        let b = new_session_token().unwrap();
        assert_ne!(a, b);
        assert_eq!(a.len(), 43, "32 bytes, unpadded base64url");
        assert!(
            a.bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        );
    }

    #[test]
    fn api_keys_have_a_recognisable_prefix() {
        let (key, shown) = new_api_key().unwrap();
        assert!(key.starts_with("hbk_"));
        assert_eq!(shown.len(), 12);
        assert!(key.starts_with(&shown));
    }

    #[test]
    fn hashing_is_stable_and_distinct() {
        assert_eq!(hash_secret("abc"), hash_secret("abc"));
        assert_ne!(hash_secret("abc"), hash_secret("abd"));
        assert_eq!(hash_secret("abc").len(), 32);
    }
}
