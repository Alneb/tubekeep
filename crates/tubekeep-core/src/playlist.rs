//! A YouTube playlist as tubekeep keeps it: YouTube's order, and every entry, including the ones the
//! archive does not hold (so a playlist shows its gaps instead of quietly shrinking).

use serde::{Deserialize, Serialize};

/// `<library>/.tubekeep/playlists/<id>.json` (docs/LAYOUT.md). Rebuilt into the index by `rebuild`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Playlist {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_name: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// In YouTube's order.
    pub entries: Vec<PlaylistEntry>,
    /// When the entries were last read from YouTube (RFC 3339).
    pub fetched_at: String,
    /// Where it came from: `youtube`, or `tubearchivist` at import.
    #[serde(default = "youtube")]
    pub source: String,
}

fn youtube() -> String {
    "youtube".into()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaylistEntry {
    /// The 11-character video id.
    pub id: String,
    /// The title the playlist listed (shown for entries the archive does not hold).
    #[serde(default)]
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel_name: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_playlist_file_round_trips_and_old_files_default_their_source() {
        let p = Playlist {
            id: "PLbpi6ZahtOH6Blw3RGYpWkSByi_T7Rygb".into(),
            title: "T".into(),
            channel_id: None,
            channel_name: Some("C".into()),
            description: String::new(),
            entries: vec![PlaylistEntry { id: "jNQXAC9IVRw".into(), title: "Me at the zoo".into(), channel_name: None }],
            fetched_at: "2026-12-18T00:00:00Z".into(),
            source: "youtube".into(),
        };
        let back: Playlist = serde_json::from_str(&serde_json::to_string(&p).expect("json")).expect("parse");
        assert_eq!(back, p);
        let old: Playlist = serde_json::from_str(r#"{"id":"PLx","title":"t","entries":[],"fetched_at":"t"}"#).expect("parse");
        assert_eq!(old.source, "youtube");
    }
}
