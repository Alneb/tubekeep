//! The search box's language, TubeArchivist's syntax kept so habits carry over (read in TA's
//! `backend/common/src/searching.py`, `SearchParser`):
//!
//! - an optional **scope** as the first word: `video:`, `channel:`, `playlist:`, `full:` (subtitles), glued to
//!   its first term (`channel:linus`) or alone (`channel: linus`); none = search everything;
//! - **keys** `key:value` that the scope allows. As in TA, a key is *sticky*: the words after it belong to it
//!   until the next key (`video: rust channel:linus tech tips` = term "rust", channel "linus tech tips").
//!
//! Differences from TA, all deliberate: case is kept (FTS5 folds it anyway); a word with a colon that is not a
//! key of the scope stays a plain term (TA splits on every `:` and crashes on two); keys tubekeep cannot
//! evaluate yet are reported in [`Query::ignored`], never silently dropped.

use crate::Availability;

/// Which kind of thing a search returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// No prefix: videos, channels and playlists.
    All,
    Video,
    Channel,
    Playlist,
    /// Subtitle text, each hit with the second it was said.
    Full,
}

impl Scope {
    fn parse(s: &str) -> Option<Scope> {
        match s {
            "video" => Some(Scope::Video),
            "channel" => Some(Scope::Channel),
            "playlist" => Some(Scope::Playlist),
            "full" => Some(Scope::Full),
            _ => None,
        }
    }

    /// The keys this scope accepts (TA's map; `fuzzy` everywhere).
    fn keys(self) -> &'static [Key] {
        match self {
            Scope::All => &[Key::Fuzzy],
            Scope::Video => &[Key::Channel, Key::Active, Key::Fuzzy],
            Scope::Channel | Scope::Playlist => &[Key::Active, Key::Subscribed, Key::Fuzzy],
            Scope::Full => &[Key::Lang, Key::Source, Key::Channel, Key::Fuzzy],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Key {
    Channel,
    Active,
    Subscribed,
    Lang,
    Source,
    Fuzzy,
}

impl Key {
    fn parse(s: &str) -> Option<Key> {
        match s {
            "channel" => Some(Key::Channel),
            "active" => Some(Key::Active),
            "subscribed" => Some(Key::Subscribed),
            "lang" => Some(Key::Lang),
            "source" => Some(Key::Source),
            "fuzzy" => Some(Key::Fuzzy),
            _ => None,
        }
    }
}

/// Where a subtitle came from (`source:manual` / `source:auto`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SubtitleFilter {
    Manual,
    Auto,
}

/// A parsed search. Empty `terms` with filters is valid ("every gone video of this channel").
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Query {
    pub scope: Option<Scope>,
    pub terms: Vec<String>,
    /// Words of a channel name; each must appear in it.
    pub channel: Vec<String>,
    /// `active:yes` = still served by YouTube, `active:no` = gone.
    pub active: Option<bool>,
    pub subscribed: Option<bool>,
    pub lang: Option<String>,
    pub source: Option<SubtitleFilter>,
    /// What was understood but cannot be used (yet), for the UI to show.
    pub ignored: Vec<String>,
}

impl Query {
    pub fn scope(&self) -> Scope {
        self.scope.unwrap_or(Scope::All)
    }

    pub fn parse(input: &str) -> Query {
        let mut q = Query::default();
        let mut words: Vec<&str> = input.split_whitespace().collect();
        if let Some((head, rest)) = words.first().and_then(|w| w.split_once(':'))
            && let Some(scope) = Scope::parse(&head.to_lowercase())
        {
            q.scope = Some(scope);
            if rest.is_empty() {
                words.remove(0);
            } else {
                words[0] = rest;
            }
        }
        let scope = q.scope();
        let mut into: Option<Key> = None;
        let mut values: Vec<(Key, String)> = Vec::new();
        for word in words {
            if let Some((k, v)) = word.split_once(':')
                && let Some(key) = Key::parse(&k.to_lowercase()).filter(|k| scope.keys().contains(k))
            {
                into = Some(key);
                if !v.is_empty() {
                    values.push((key, v.to_owned()));
                }
                continue;
            }
            match into {
                Some(key) => values.push((key, word.to_owned())),
                None => q.terms.push(word.to_owned()),
            }
        }
        for (key, v) in values {
            q.set(key, v);
        }
        q
    }

    fn set(&mut self, key: Key, v: String) {
        let yes_no = |v: &str| match v.to_lowercase().as_str() {
            "yes" | "true" | "1" => Some(true),
            "no" | "false" | "0" => Some(false),
            _ => None,
        };
        match key {
            Key::Channel => self.channel.push(v),
            Key::Active => match yes_no(&v) {
                Some(b) => self.active = Some(b),
                None => self.ignored.push(format!("active:{v} (yes or no)")),
            },
            Key::Subscribed => match yes_no(&v) {
                Some(b) => self.subscribed = Some(b),
                None => self.ignored.push(format!("subscribed:{v} (yes or no)")),
            },
            Key::Lang => self.lang = Some(v),
            Key::Source => match v.to_lowercase().as_str() {
                "manual" | "user" => self.source = Some(SubtitleFilter::Manual),
                "auto" => self.source = Some(SubtitleFilter::Auto),
                _ => self.ignored.push(format!("source:{v} (manual or auto)")),
            },
            // tubekeep's search is word-exact (FTS5); nothing to switch.
            Key::Fuzzy => self.ignored.push(format!("fuzzy:{v} (search is exact)")),
        }
    }
}

impl Availability {
    /// YouTube no longer shows it to the public: what the archive is for. Age and region gates are not
    /// "gone" (the video still exists); members-only is (it left the public).
    pub fn is_gone(self) -> bool {
        matches!(self, Availability::Private | Availability::Deleted | Availability::MembersOnly)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(s: &str) -> Query {
        Query::parse(s)
    }

    #[test]
    fn plain_words_search_everything() {
        let r = q("  rust  borrow checker ");
        assert_eq!((r.scope(), r.terms), (Scope::All, vec!["rust".into(), "borrow".into(), "checker".into()]));
    }

    #[test]
    fn scope_glued_or_alone() {
        assert_eq!(q("channel:linus").scope, Some(Scope::Channel));
        assert_eq!(q("channel:linus").terms, vec!["linus"]);
        assert_eq!(q("channel: linus").terms, vec!["linus"]);
        assert_eq!(q("Video:x").scope, Some(Scope::Video), "scope is case-insensitive");
        assert_eq!(q("tag:x").terms, vec!["tag:x"], "an unknown prefix is a term");
    }

    #[test]
    fn keys_are_sticky_like_ta() {
        let r = q("video: rust channel:linus tech tips active:no");
        assert_eq!(r.terms, vec!["rust"]);
        assert_eq!(r.channel, vec!["linus", "tech", "tips"]);
        assert_eq!(r.active, Some(false));
        let r = q("video: channel: linus");
        assert_eq!((r.terms.len(), r.channel), (0, vec!["linus".to_owned()]), "a key alone takes the next words");
    }

    #[test]
    fn keys_only_where_the_scope_allows_them() {
        assert_eq!(q("rust channel:linus").terms, vec!["rust", "channel:linus"], "no scope: no channel key");
        assert_eq!(q("channel: linus lang:de").terms, vec!["linus", "lang:de"]);
        let r = q("full: hello lang:de source:auto channel:me");
        assert_eq!((r.lang.as_deref(), r.source, r.channel), (Some("de"), Some(SubtitleFilter::Auto), vec!["me".to_owned()]));
    }

    #[test]
    fn what_cannot_be_used_is_reported() {
        assert_eq!(q("video: x active:maybe").ignored, vec!["active:maybe (yes or no)"]);
        assert_eq!(q("x fuzzy:no").ignored, vec!["fuzzy:no (search is exact)"]);
        assert_eq!(q("a:b:c").terms, vec!["a:b:c"], "two colons do not crash (they do in TA)");
    }

    #[test]
    fn gone_means_left_the_public() {
        assert!(Availability::Deleted.is_gone() && Availability::Private.is_gone() && Availability::MembersOnly.is_gone());
        assert!(!Availability::AgeRestricted.is_gone() && !Availability::Unknown.is_gone());
    }
}
