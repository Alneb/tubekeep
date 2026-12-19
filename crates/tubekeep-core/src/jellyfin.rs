//! Jellyfin settings: where it is and whose watching state is kept the same on both sides. The API key is not
//! a setting (settings.json is readable by every administrator and goes into backups): it comes from the
//! environment, `TUBEKEEP_JELLYFIN_TOKEN`.

use serde::{Deserialize, Serialize};

/// The environment variable that holds the Jellyfin API key.
pub const TOKEN_ENV: &str = "TUBEKEEP_JELLYFIN_TOKEN";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct JellyfinSettings {
    /// Jellyfin's address, e.g. `http://jellyfin:8096`; empty = no sync.
    pub url: String,
    /// Only items in this Jellyfin library (its name, as in Jellyfin's dashboard); empty = every library.
    pub library: String,
    /// Which tubekeep user is which Jellyfin user. Several Jellyfin users may share one tubekeep user, and one
    /// Jellyfin user may serve several tubekeep users (one person signing in two ways): each pair keeps its own
    /// agreed states, so what one of them watches reaches the others through Jellyfin, one sync later.
    pub users: Vec<UserPair>,
    /// Minutes between syncs; 0 = only when asked.
    pub every_minutes: u32,
    /// After a download run that brought videos, ask Jellyfin to scan (that library, or all of them).
    pub scan_after_downloads: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserPair {
    pub tubekeep: String,
    pub jellyfin: String,
}

impl Default for JellyfinSettings {
    fn default() -> Self {
        JellyfinSettings { url: String::new(), library: String::new(), users: Vec::new(), every_minutes: 15, scan_after_downloads: true }
    }
}

impl JellyfinSettings {
    /// Set up enough to sync (the key aside).
    pub fn configured(&self) -> bool {
        !self.url.is_empty() && !self.users.is_empty()
    }

    pub fn check(&self) -> Result<(), String> {
        if !self.url.is_empty() && !(self.url.starts_with("http://") || self.url.starts_with("https://")) {
            return Err(format!("jellyfin.url: {:?} must start with http:// or https://", self.url));
        }
        if self.every_minutes > 24 * 60 {
            return Err("jellyfin.every_minutes is at most 1440 (a day)".into());
        }
        let mut seen = std::collections::HashSet::new();
        for p in &self.users {
            if p.tubekeep.trim().is_empty() || p.jellyfin.trim().is_empty() {
                return Err("jellyfin.users: every pair names a tubekeep user and a Jellyfin user".into());
            }
            if !seen.insert((p.tubekeep.to_lowercase(), p.jellyfin.to_lowercase())) {
                return Err(format!("jellyfin.users: the pair {:?} ↔ {:?} is listed twice", p.tubekeep, p.jellyfin));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks() {
        assert!(JellyfinSettings::default().check().is_ok());
        assert!(!JellyfinSettings::default().configured());
        let pair = |t: &str, j: &str| UserPair { tubekeep: t.into(), jellyfin: j.into() };
        let s = JellyfinSettings { url: "http://jf:8096".into(), users: vec![pair("ana", "ana"), pair("ana", "tv")], ..Default::default() };
        assert!(s.check().is_ok() && s.configured());
        assert!(JellyfinSettings { url: "jf:8096".into(), ..s.clone() }.check().is_err());
        assert!(
            JellyfinSettings { users: vec![pair("a", "x"), pair("b", "X")], ..s.clone() }.check().is_ok(),
            "one Jellyfin user for two tubekeep users (one person, two sign-ins)"
        );
        assert!(JellyfinSettings { users: vec![pair("a", "x"), pair("A", "X")], ..s.clone() }.check().is_err(), "a pair twice");
        assert!(JellyfinSettings { users: vec![pair("", "x")], ..s }.check().is_err());
    }
}
