//! From a folder's listing to what will be made of it: which files are videos, what belongs to each, which picture is
//! the channel's, what stays behind and why. Names and sizes only; nothing is opened here, so the browser's form, the
//! folder in the library and the command line all get the same answer.

use crate::guess;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use tubekeep_core::YtVideoId;
use tubekeep_files::{AUDIO_EXTS, MEDIA_EXTS, THUMB_EXTS};

/// One file, by its path inside the folder (`/` between folders).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Found {
    pub name: String,
    pub size: u64,
    /// Unix seconds of its last change, when known.
    #[serde(default)]
    pub modified: Option<i64>,
}

/// A subtitle file and its language (`und` when the name does not say).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Subtitle {
    pub file: String,
    pub lang: String,
}

/// One video to be, with everything that lies beside it. `title` and `date` are guesses from the name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Planned {
    pub file: String,
    pub size: u64,
    pub title: String,
    /// `YYYY-MM-DD` from the name.
    pub date: Option<String>,
    /// The name holds a YouTube id: taken as that video.
    pub youtube: Option<YtVideoId>,
    pub picture: Option<String>,
    pub subtitles: Vec<Subtitle>,
    pub info_json: Option<String>,
    pub nfo: Option<String>,
    pub description: Option<String>,
}

impl Planned {
    /// Every file that belongs to the video, the video last.
    pub fn files(&self) -> Vec<&str> {
        let beside = [&self.picture, &self.info_json, &self.nfo, &self.description].into_iter().flatten();
        beside.chain(self.subtitles.iter().map(|s| &s.file)).map(String::as_str).chain([self.file.as_str()]).collect()
    }
}

/// A file that is not taken, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Left {
    pub file: String,
    pub why: String,
}

impl Left {
    pub fn new(file: impl Into<String>, why: impl Into<String>) -> Left {
        Left { file: file.into(), why: why.into() }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Plan {
    pub videos: Vec<Planned>,
    pub channel_picture: Option<String>,
    pub left: Vec<Left>,
}

const SUB_EXTS: &[&str] = &["srt", "vtt", "ass"];
/// Names a channel's picture goes by in other programs.
const CHANNEL_PICTURES: &[&str] = &["poster", "cover", "folder", "avatar", "channel", "logo"];
/// Where the language is unknown (ISO 639-2 "undetermined").
pub const UNKNOWN_LANG: &str = "und";

/// The ending, lower case.
pub fn ext(name: &str) -> String {
    base(name).rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
}

/// The last part of a path.
pub fn base(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// The path without its ending.
fn stem(name: &str) -> &str {
    let cut = name.len() - base(name).len();
    match base(name).rfind('.') {
        Some(dot) if dot > 0 => &name[..cut + dot],
        _ => name,
    }
}

/// Files operating systems leave behind, and hidden ones: not worth a word.
pub fn is_noise(name: &str) -> bool {
    name.split('/').any(|p| p.is_empty() || p.starts_with('.') || p == "__MACOSX" || p == "@eaDir")
        || matches!(base(name).to_ascii_lowercase().as_str(), "thumbs.db" | "desktop.ini")
}

pub fn plan(files: &[Found]) -> Plan {
    let mut plan = Plan::default();
    let files: Vec<&Found> = files.iter().filter(|f| !is_noise(&f.name)).collect();
    // By path in lower case: `Clip.MP4` and `clip.srt` belong together.
    let mut used: BTreeSet<&str> = BTreeSet::new();
    let by_stem: BTreeMap<String, Vec<&Found>> = files.iter().fold(BTreeMap::new(), |mut m, f| {
        m.entry(stem(&f.name).to_lowercase()).or_insert_with(Vec::new).push(f);
        m
    });
    // The longest stem first when companions are given out: `Trip 1` must not take `Trip 1.5.srt` from `Trip 1.5`.
    let mut videos: Vec<&Found> = files.iter().copied().filter(|f| MEDIA_EXTS.contains(&ext(&f.name).as_str())).collect();
    videos.sort_by_key(|f| std::cmp::Reverse(f.name.len()));

    for v in videos {
        used.insert(&v.name);
        if v.size == 0 {
            plan.left.push(Left::new(&v.name, "the file is empty"));
            continue;
        }
        let own = stem(&v.name).to_lowercase();
        let named = guess::name(base(stem(&v.name)));
        let mut p = Planned {
            file: v.name.clone(),
            size: v.size,
            title: named.title,
            date: named.date,
            youtube: named.youtube,
            picture: None,
            subtitles: Vec::new(),
            info_json: None,
            nfo: None,
            description: None,
        };
        // Same name; `name.info.json`, `name.es.srt`, `name-thumb.jpg`.
        let beside = by_stem.range(own.clone()..).take_while(|(s, _)| s.starts_with(&own));
        for (s, group) in beside {
            let rest = &s[own.len()..];
            for f in group.iter().filter(|f| !f.name.ends_with('/')) {
                if used.contains(f.name.as_str()) {
                    continue;
                }
                let e = ext(&f.name);
                let slot = match (rest, e.as_str()) {
                    ("" | "-thumb" | "-poster" | ".thumb", e) if THUMB_EXTS.contains(&e) => &mut p.picture,
                    (".info", "json") => &mut p.info_json,
                    ("", "nfo") => &mut p.nfo,
                    ("", "description" | "txt") => &mut p.description,
                    (rest, e) if SUB_EXTS.contains(&e) && (rest.is_empty() || rest.starts_with('.')) => {
                        let lang = language(rest);
                        if p.subtitles.iter().all(|t| t.lang != lang) {
                            used.insert(&f.name);
                            p.subtitles.push(Subtitle { file: f.name.clone(), lang });
                        }
                        continue;
                    }
                    _ => continue,
                };
                if slot.is_none() {
                    used.insert(&f.name);
                    *slot = Some(f.name.clone());
                }
            }
        }
        plan.videos.push(p);
    }
    plan.videos.sort_by(|a, b| a.file.cmp(&b.file));

    if !plan.videos.is_empty() {
        let loose: Vec<&&Found> =
            files.iter().filter(|f| !used.contains(f.name.as_str()) && THUMB_EXTS.contains(&ext(&f.name).as_str())).collect();
        let named = CHANNEL_PICTURES.iter().find_map(|n| loose.iter().find(|f| base(stem(&f.name)).eq_ignore_ascii_case(n)));
        let picture = named.or(if let [only] = loose.as_slice() { Some(only) } else { None });
        if let Some(f) = picture {
            used.insert(&f.name);
            plan.channel_picture = Some(f.name.clone());
        }
    }
    for f in &files {
        if !used.contains(f.name.as_str()) {
            plan.left.push(Left::new(&f.name, unused(&ext(&f.name))));
        }
    }
    plan
}

/// Why a file no video claimed is left alone.
fn unused(ext: &str) -> &'static str {
    match ext {
        e if THUMB_EXTS.contains(&e) => "a picture that belongs to no video (give it the video's name)",
        e if SUB_EXTS.contains(&e) => "subtitles that belong to no video, or a second file in the same language",
        "part" | "ytdl" | "crdownload" | "tmp" => "an unfinished download",
        _ => "not a video tubekeep knows",
    }
}

/// `.es` → `es`, `.en.forced` → `en`; `und` when it is no language code.
fn language(rest: &str) -> String {
    let code = |w: &&str| {
        let (l, region) = w.split_once(['-', '_']).unwrap_or((w, "xx"));
        (2..=3).contains(&l.len())
            && l.bytes().all(|b| b.is_ascii_lowercase())
            && (2..=4).contains(&region.len())
            && region.bytes().all(|b| b.is_ascii_alphanumeric())
    };
    rest.split('.').find(|w| code(w)).map_or_else(|| UNKNOWN_LANG.to_owned(), |w| w.replace('_', "-"))
}

/// Only sound: no frame to take a thumbnail from.
pub fn is_audio(name: &str) -> bool {
    AUDIO_EXTS.contains(&ext(name).as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(names: &[&str]) -> Vec<Found> {
        names.iter().map(|n| Found { name: (*n).into(), size: 10, modified: None }).collect()
    }

    #[test]
    fn companions_go_to_their_video_and_the_loose_picture_to_the_channel() {
        let p = plan(&files(&[
            "The lake [40318].mp4",
            "The lake [40318].es.srt",
            "The lake [40318].srt",
            "The lake [40318].JPG",
            "The lake [40318].info.json",
            "Trip 1.mkv",
            "Trip 1.5.mkv",
            "Trip 1.5.en.vtt",
            "fondo.jpg",
            "notes.pdf",
            ".DS_Store",
            "Thumbs.db",
        ]));
        assert_eq!(p.videos.iter().map(|v| v.title.as_str()).collect::<Vec<_>>(), ["The lake", "Trip 1.5", "Trip 1"]);
        let lake = &p.videos[0];
        assert_eq!(lake.picture.as_deref(), Some("The lake [40318].JPG"));
        assert_eq!(lake.info_json.as_deref(), Some("The lake [40318].info.json"));
        let langs: Vec<&str> = lake.subtitles.iter().map(|s| s.lang.as_str()).collect();
        assert_eq!(langs, ["und", "es"]);
        assert_eq!(p.videos[1].subtitles.len(), 1, "Trip 1.5 keeps its own subtitles");
        assert!(p.videos[2].subtitles.is_empty());
        assert_eq!(p.channel_picture.as_deref(), Some("fondo.jpg"));
        assert_eq!(p.left.iter().map(|l| l.file.as_str()).collect::<Vec<_>>(), ["notes.pdf"]);
        assert_eq!(lake.files().last(), Some(&"The lake [40318].mp4"));
    }

    #[test]
    fn two_loose_pictures_need_a_name_and_an_empty_file_is_no_video() {
        let p = plan(&files(&["a.mp4", "x.jpg", "y.png"]));
        assert_eq!((p.channel_picture, p.left.len()), (None, 2));
        let p = plan(&files(&["a.mp4", "x.jpg", "Folder.png"]));
        assert_eq!(p.channel_picture.as_deref(), Some("Folder.png"));
        let p = plan(&[Found { name: "a.mp4".into(), size: 0, modified: None }]);
        assert_eq!((p.videos.len(), p.left[0].why.as_str()), (0, "the file is empty"));
        assert_eq!(plan(&files(&["x.jpg"])).channel_picture, None, "pictures alone make no channel");
    }

    #[test]
    fn the_same_name_in_two_folders_stays_apart() {
        let p = plan(&files(&["S1/one.mp4", "S1/one.srt", "S2/one.mp4", "sub.dir/noext"]));
        assert_eq!(p.videos.iter().map(|v| v.subtitles.len()).collect::<Vec<_>>(), [1, 0]);
        assert_eq!(p.left[0].file, "sub.dir/noext");
    }
}
