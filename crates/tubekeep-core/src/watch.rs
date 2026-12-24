//! Watching: when does a video count as watched, and what does a SponsorBlock segment do.

use serde::{Deserialize, Serialize};

/// Whether a playback position counts as "watched" — TubeArchivist's rule, kept so a migrated library behaves
/// the same: under a minute → half of it; over 15 minutes → up to 3 minutes before the end (end cards, credits);
/// otherwise → 90 %. A video of unknown length is never auto-marked.
pub fn is_watched(position_s: f64, duration_s: Option<f64>) -> bool {
    let Some(d) = duration_s.filter(|d| *d > 0.0) else { return false };
    let threshold = if d < 60.0 {
        d * 0.5
    } else if d > 900.0 {
        d - 180.0
    } else {
        d * 0.9
    };
    position_s >= threshold
}

/// Positions under this are not saved as progress (a video opened and closed again is not "started").
pub const MIN_SAVED_POSITION_S: f64 = 5.0;

/// SponsorBlock's categories. The names are SponsorBlock's API values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum SbCategory {
    Sponsor,
    Selfpromo,
    Interaction,
    Intro,
    Outro,
    Preview,
    MusicOfftopic,
    PoiHighlight,
    Filler,
}

impl SbCategory {
    pub const ALL: [SbCategory; 9] = [
        SbCategory::Sponsor,
        SbCategory::Selfpromo,
        SbCategory::Interaction,
        SbCategory::Intro,
        SbCategory::Outro,
        SbCategory::Preview,
        SbCategory::MusicOfftopic,
        SbCategory::PoiHighlight,
        SbCategory::Filler,
    ];

    pub fn api_name(self) -> &'static str {
        match self {
            SbCategory::Sponsor => "sponsor",
            SbCategory::Selfpromo => "selfpromo",
            SbCategory::Interaction => "interaction",
            SbCategory::Intro => "intro",
            SbCategory::Outro => "outro",
            SbCategory::Preview => "preview",
            SbCategory::MusicOfftopic => "music_offtopic",
            SbCategory::PoiHighlight => "poi_highlight",
            SbCategory::Filler => "filler",
        }
    }

    pub fn from_api(s: &str) -> Option<SbCategory> {
        SbCategory::ALL.into_iter().find(|c| c.api_name() == s)
    }

    /// The default action: paid promotion, self-promotion and "subscribe!" reminders are skipped;
    /// everything else is only shown on the seek bar. TA skipped only `sponsor`.
    pub fn default_action(self) -> SbAction {
        match self {
            SbCategory::Sponsor | SbCategory::Selfpromo | SbCategory::Interaction => SbAction::Skip,
            _ => SbAction::Show,
        }
    }
}

/// What the player does when the playhead enters a segment of a category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SbAction {
    Skip,
    Mute,
    /// Drawn on the seek bar only.
    Show,
    /// Offer a "skip" button while inside it.
    Ask,
}

/// Where a video stands in the download queue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum QueueState {
    /// Waiting; `priority` items go first (TA's "download now" / auto-start).
    Pending { priority: bool },
    /// Never download (also how a deleted watch-later video is remembered, so a rescan does not re-add it).
    Ignored,
    /// The last attempt failed; skipped by the worker until retried. `message` is the typed error's text.
    Failed { message: String },
}

impl QueueState {
    /// Short code for the store: `pending`, `priority`, `ignored`, `failed`.
    pub fn code(&self) -> &'static str {
        match self {
            QueueState::Pending { priority: false } => "pending",
            QueueState::Pending { priority: true } => "priority",
            QueueState::Ignored => "ignored",
            QueueState::Failed { .. } => "failed",
        }
    }

    /// Rebuilds a state from its code and the stored message.
    pub fn from_code(code: &str, message: Option<String>) -> Option<QueueState> {
        Some(match code {
            "pending" => QueueState::Pending { priority: false },
            "priority" => QueueState::Pending { priority: true },
            "ignored" => QueueState::Ignored,
            "failed" => QueueState::Failed { message: message.unwrap_or_default() },
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watched_rule() {
        assert!(!is_watched(9.0, Some(19.0)) && is_watched(9.5, Some(19.0)), "short: half");
        assert!(!is_watched(539.0, Some(600.0)) && is_watched(540.0, Some(600.0)), "medium: 90 %");
        assert!(!is_watched(3419.0, Some(3600.0)) && is_watched(3420.0, Some(3600.0)), "long: 3 min before the end");
        assert!(!is_watched(10_000.0, None), "unknown length: never");
    }

    #[test]
    fn sponsorblock_names_round_trip() {
        for c in SbCategory::ALL {
            assert_eq!(SbCategory::from_api(c.api_name()), Some(c));
        }
        assert_eq!(SbCategory::Sponsor.default_action(), SbAction::Skip);
        assert_eq!(SbCategory::Intro.default_action(), SbAction::Show);
    }
}
