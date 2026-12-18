//! Accounts and sessions for the built-in login. The store keeps what it is given: hashing passwords and
//! tokens is the server's job (`tubekeep-server::login`), so no secret ever reaches this crate in the clear.

use crate::{Store, StoreError};
use rusqlite::{OptionalExtension, params};

/// One account, without its password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub name: String,
    pub admin: bool,
    pub created_at: String,
}

/// What an API token may do. Kept as text in `api_tokens.scope`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TokenScope {
    /// Everything its owner may do.
    #[default]
    Full,
    /// Add to the download queue and read the queue and the runner's state; nothing else.
    Queue,
}

impl TokenScope {
    pub const ALL: [TokenScope; 2] = [TokenScope::Full, TokenScope::Queue];

    pub fn as_str(self) -> &'static str {
        match self {
            TokenScope::Full => "full",
            TokenScope::Queue => "queue",
        }
    }

    pub fn parse(s: &str) -> Option<TokenScope> {
        TokenScope::ALL.into_iter().find(|t| t.as_str() == s)
    }
}

/// Who a token belongs to and what it may do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenOwner {
    pub user: String,
    /// `None` when no account of that name exists (normal in proxy mode, where the proxy owns the accounts).
    pub admin: Option<bool>,
    pub scope: TokenScope,
}

fn scope_of(s: String) -> Result<TokenScope, StoreError> {
    TokenScope::parse(&s).ok_or(StoreError::Corrupt { column: "api_tokens.scope", value: s })
}

impl Store {
    /// Creates an account; `false` when the name is taken.
    pub fn user_add(&self, name: &str, password_hash: &str, admin: bool, now: &str) -> Result<bool, StoreError> {
        let n = self.db.execute(
            "INSERT INTO users (name, password, admin, created_at) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(name) DO NOTHING",
            params![name, password_hash, admin, now],
        )?;
        Ok(n == 1)
    }

    /// Replaces the password and signs the account out everywhere; `false` when there is no such account.
    pub fn user_set_password(&self, name: &str, password_hash: &str) -> Result<bool, StoreError> {
        let tx = self.db.unchecked_transaction()?;
        let n = tx.execute("UPDATE users SET password = ?2 WHERE name = ?1", params![name, password_hash])?;
        tx.execute("DELETE FROM sessions WHERE user = ?1", [name])?;
        tx.commit()?;
        Ok(n == 1)
    }

    pub fn user_set_admin(&self, name: &str, admin: bool) -> Result<bool, StoreError> {
        Ok(self.db.execute("UPDATE users SET admin = ?2 WHERE name = ?1", params![name, admin])? == 1)
    }

    /// Deletes an account, its sessions and its API tokens (watch progress stays: it is keyed by name).
    pub fn user_remove(&self, name: &str) -> Result<bool, StoreError> {
        let tx = self.db.unchecked_transaction()?;
        let n = tx.execute("DELETE FROM users WHERE name = ?1", [name])?;
        tx.execute("DELETE FROM api_tokens WHERE user = ?1", [name])?;
        tx.commit()?;
        Ok(n == 1)
    }

    pub fn users(&self) -> Result<Vec<Account>, StoreError> {
        let mut st = self.db.prepare("SELECT name, admin, created_at FROM users ORDER BY name")?;
        let rows = st.query_map([], |r| Ok(Account { name: r.get(0)?, admin: r.get(1)?, created_at: r.get(2)? }))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// `(password hash, admin)` for a sign-in attempt.
    pub fn user_credentials(&self, name: &str) -> Result<Option<(String, bool)>, StoreError> {
        Ok(self.db.query_row("SELECT password, admin FROM users WHERE name = ?1", [name], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
    }

    pub fn session_add(&self, token_sha256: &str, user: &str, now: i64, expires_at: i64) -> Result<(), StoreError> {
        // Expired sessions are swept whenever a new one starts: no timer needed.
        self.db.execute("DELETE FROM sessions WHERE expires_at <= ?1", [now])?;
        self.db.execute(
            "INSERT INTO sessions (token_sha256, user, created_at, expires_at) VALUES (?1, ?2, ?3, ?4)",
            params![token_sha256, user, now, expires_at],
        )?;
        Ok(())
    }

    /// The account behind a live session: `(name, admin)`.
    pub fn session_user(&self, token_sha256: &str, now: i64) -> Result<Option<(String, bool)>, StoreError> {
        Ok(self
            .db
            .query_row(
                "SELECT u.name, u.admin FROM sessions s JOIN users u ON u.name = s.user WHERE s.token_sha256 = ?1 AND s.expires_at > ?2",
                params![token_sha256, now],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    pub fn session_remove(&self, token_sha256: &str) -> Result<(), StoreError> {
        self.db.execute("DELETE FROM sessions WHERE token_sha256 = ?1", [token_sha256])?;
        Ok(())
    }

    /// Stores a new API token for `user`; returns its id.
    pub fn token_add(&self, token_sha256: &str, user: &str, label: &str, scope: TokenScope, now: i64) -> Result<i64, StoreError> {
        self.db.execute(
            "INSERT INTO api_tokens (token_sha256, user, label, created_at, scope) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![token_sha256, user, label, now, scope.as_str()],
        )?;
        Ok(self.db.last_insert_rowid())
    }

    /// The tokens of `user`, or everyone's with `None`; oldest first.
    pub fn tokens(&self, user: Option<&str>) -> Result<Vec<ApiToken>, StoreError> {
        let mut st = self
            .db
            .prepare("SELECT id, user, label, created_at, last_used_at, scope FROM api_tokens WHERE ?1 IS NULL OR user = ?1 ORDER BY id")?;
        let rows = st.query_map([user], |r| {
            Ok((
                ApiToken {
                    id: r.get(0)?,
                    user: r.get(1)?,
                    label: r.get(2)?,
                    created_at: r.get(3)?,
                    last_used_at: r.get(4)?,
                    scope: TokenScope::Full,
                },
                r.get::<_, String>(5)?,
            ))
        })?;
        rows.map(|r| {
            let (t, scope) = r?;
            Ok(ApiToken { scope: scope_of(scope)?, ..t })
        })
        .collect()
    }

    /// Revokes a token; with `Some(user)` only if it is theirs. `false` when nothing matched.
    pub fn token_remove(&self, id: i64, user: Option<&str>) -> Result<bool, StoreError> {
        Ok(self.db.execute("DELETE FROM api_tokens WHERE id = ?1 AND (?2 IS NULL OR user = ?2)", params![id, user])? == 1)
    }

    /// Who a token belongs to and what it may do. Notes the use, at most once a minute.
    pub fn token_user(&self, token_sha256: &str, now: i64) -> Result<Option<TokenOwner>, StoreError> {
        let found = self
            .db
            .query_row(
                "SELECT t.user, u.admin, t.scope FROM api_tokens t LEFT JOIN users u ON u.name = t.user WHERE t.token_sha256 = ?1",
                [token_sha256],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<bool>>(1)?, r.get::<_, String>(2)?)),
            )
            .optional()?;
        let found = match found {
            Some((user, admin, scope)) => Some(TokenOwner { user, admin, scope: scope_of(scope)? }),
            None => None,
        };
        if found.is_some() {
            self.db.execute(
                "UPDATE api_tokens SET last_used_at = ?2 WHERE token_sha256 = ?1 AND (last_used_at IS NULL OR last_used_at < ?2 - 60)",
                params![token_sha256, now],
            )?;
        }
        Ok(found)
    }
}

/// An API token as listed: never the secret itself, which is shown once at creation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiToken {
    pub id: i64,
    pub user: String,
    pub label: String,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
    pub scope: TokenScope,
}

#[cfg(test)]
mod tests {
    use crate::{Store, TokenOwner, TokenScope};

    #[test]
    fn accounts_and_sessions() {
        let s = Store::open_in_memory().expect("open");
        assert!(s.user_add("alex", "h1", true, "2026-12-08T00:00:00Z").expect("add"));
        assert!(!s.user_add("alex", "h2", false, "x").expect("again"), "names are unique");
        assert_eq!(s.user_credentials("alex").expect("creds"), Some(("h1".into(), true)));

        s.session_add("t1", "alex", 100, 200).expect("session");
        assert_eq!(s.session_user("t1", 150).expect("live"), Some(("alex".into(), true)));
        assert_eq!(s.session_user("t1", 200).expect("expired"), None, "expiry is exclusive");
        s.session_add("t2", "alex", 300, 400).expect("sweeps t1");
        assert_eq!(s.session_user("t1", 150).expect("swept"), None);

        assert!(s.user_set_password("alex", "h3").expect("pw"));
        assert_eq!(s.session_user("t2", 350).expect("signed out"), None, "a new password ends every session");
        s.session_add("t3", "alex", 300, 400).expect("session");
        assert!(s.user_set_admin("alex", false).expect("demote"));
        assert_eq!(s.session_user("t3", 350).expect("live"), Some(("alex".into(), false)), "admin is read live");
        assert!(s.user_remove("alex").expect("rm"));
        assert_eq!(s.session_user("t3", 350).expect("gone"), None, "sessions go with the account");
        assert!(s.users().expect("ls").is_empty());
    }

    #[test]
    fn api_tokens() {
        let s = Store::open_in_memory().expect("open");
        assert!(s.user_add("alex", "h", true, "x").expect("add"));
        s.token_add("d1", "alex", "firefox", TokenScope::Full, 100).expect("token");
        let b = s.token_add("d2", "proxyuser", "laptop", TokenScope::Queue, 100).expect("token");
        let owner = |user: &str, admin, scope| Some(TokenOwner { user: user.into(), admin, scope });
        assert_eq!(s.token_user("d1", 150).expect("who"), owner("alex", Some(true), TokenScope::Full));
        assert_eq!(s.token_user("d2", 150).expect("who"), owner("proxyuser", None, TokenScope::Queue), "no account: proxy mode");
        assert_eq!(s.tokens(Some("proxyuser")).expect("ls")[0].scope, TokenScope::Queue);
        assert_eq!(s.token_user("nope", 150).expect("who"), None);
        s.token_user("d1", 170).expect("within a minute");
        assert_eq!(s.tokens(Some("alex")).expect("ls")[0].last_used_at, Some(150), "use noted at most once a minute");
        assert_eq!(s.tokens(None).expect("ls").len(), 2);
        assert!(!s.token_remove(b, Some("alex")).expect("rm"), "not alex's");
        assert!(s.token_remove(b, None).expect("rm"));
        assert!(s.user_set_password("alex", "h2").expect("pw"));
        assert!(s.token_user("d1", 200).expect("who").is_some(), "a new password keeps tokens (revoked one by one)");
        assert!(s.user_remove("alex").expect("rm"));
        assert_eq!(s.token_user("d1", 200).expect("who"), None, "tokens go with the account");
    }
}
