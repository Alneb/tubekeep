//! The built-in login (`--auth login`), for setups without an authenticating proxy, like TubeArchivist's own.
//!
//! - Passwords: argon2id with the crate's defaults (OWASP's 19 MiB / 2 passes), stored as PHC strings.
//! - Sessions: a random 256-bit token in an `HttpOnly; SameSite=Lax` cookie; the index stores only its SHA-256.
//!   30 days, then sign in again. A new password ends every session of the account.
//! - Guessing: after 5 wrong passwords for a name, that name is locked for 1 minute, doubling per further
//!   failure up to 1 hour (kept in memory: a restart forgets it, which only helps the owner). An unknown name
//!   costs the same hashing time as a known one, so timing does not reveal which names exist.

use argon2::Argon2;
use argon2::password_hash::rand_core::{OsRng, RngCore};
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Mutex;

pub const COOKIE: &str = "tubekeep_session";
pub const SESSION_SECONDS: i64 = 30 * 24 * 3600;
const FREE_FAILURES: u32 = 5;
const MAX_LOCK_SECONDS: i64 = 3600;

/// Shortest password accepted (NIST 800-63B's minimum for user-chosen secrets).
pub const MIN_PASSWORD_CHARS: usize = 8;

pub fn hash_password(password: &str) -> Result<String, String> {
    if password.chars().count() < MIN_PASSWORD_CHARS {
        return Err(format!("a password needs at least {MIN_PASSWORD_CHARS} characters"));
    }
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default().hash_password(password.as_bytes(), &salt).map(|h| h.to_string()).map_err(|e| format!("hashing: {e}"))
}

/// `hash` = `None` for an unknown user: a dummy is verified so the answer takes as long either way.
pub fn verify_password(password: &str, hash: Option<&str>) -> bool {
    static DUMMY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let dummy = DUMMY.get_or_init(|| hash_password("not-a-real-password").unwrap_or_default());
    let known = hash.is_some();
    let Ok(parsed) = PasswordHash::new(hash.unwrap_or(dummy)) else { return false };
    Argon2::default().verify_password(password.as_bytes(), &parsed).is_ok() && known
}

/// A fresh session token (hex) and the digest the index keeps.
pub fn new_token() -> (String, String) {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    let token = hex(&bytes);
    let digest = token_digest(&token);
    (token, digest)
}

pub fn token_digest(token: &str) -> String {
    hex(&Sha256::digest(token.as_bytes()))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The session token from a `Cookie` header, if any.
pub fn token_from_cookies(header: &str) -> Option<&str> {
    header.split(';').filter_map(|kv| kv.trim().split_once('=')).find(|(k, _)| *k == COOKIE).map(|(_, v)| v)
}

/// `Set-Cookie` for a new session (`token`) or a sign-out (`None`). `secure` when the client speaks HTTPS.
pub fn set_cookie(token: Option<&str>, secure: bool) -> String {
    let (value, age) = match token {
        Some(t) => (t, SESSION_SECONDS),
        None => ("", 0),
    };
    format!("{COOKIE}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={age}{}", if secure { "; Secure" } else { "" })
}

/// Failed sign-ins per name.
#[derive(Default)]
pub struct Throttle {
    failures: Mutex<HashMap<String, (u32, i64)>>,
}

impl Throttle {
    /// `Some(seconds)` while `name` is locked.
    pub fn locked(&self, name: &str, now: i64) -> Option<i64> {
        let f = self.failures.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        f.get(name).map(|(_, until)| until - now).filter(|s| *s > 0)
    }

    pub fn failed(&self, name: &str, now: i64) {
        let mut f = self.failures.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let e = f.entry(name.to_owned()).or_insert((0, 0));
        e.0 += 1;
        if e.0 >= FREE_FAILURES {
            let doublings = (e.0 - FREE_FAILURES).min(6);
            e.1 = now + (60_i64 << doublings).min(MAX_LOCK_SECONDS);
        }
    }

    pub fn succeeded(&self, name: &str) {
        self.failures.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords() {
        let h = hash_password("correct horse").expect("hash");
        assert!(h.starts_with("$argon2id$"));
        assert!(verify_password("correct horse", Some(&h)));
        assert!(!verify_password("wrong horse!", Some(&h)));
        assert!(!verify_password("correct horse", None), "an unknown user never signs in");
        assert!(hash_password("short").is_err());
    }

    #[test]
    fn tokens_and_cookies() {
        let (t, d) = new_token();
        assert_eq!((t.len(), d.len()), (64, 64));
        assert_ne!(t, d, "the index never sees the token");
        assert_eq!(token_from_cookies(&format!("a=1; {COOKIE}={t}; b=2")), Some(t.as_str()));
        assert_eq!(token_from_cookies("a=1"), None);
        assert!(set_cookie(Some("x"), true).ends_with("Max-Age=2592000; Secure"));
        assert!(set_cookie(None, false).contains("=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0"));
    }

    #[test]
    fn throttle_doubles() {
        let t = Throttle::default();
        for _ in 0..4 {
            t.failed("a", 0);
        }
        assert_eq!(t.locked("a", 0), None, "four mistakes are free");
        t.failed("a", 0);
        assert_eq!(t.locked("a", 0), Some(60));
        t.failed("a", 0);
        assert_eq!(t.locked("a", 0), Some(120));
        assert_eq!(t.locked("b", 0), None, "per name");
        t.succeeded("a");
        assert_eq!(t.locked("a", 0), None);
    }
}
