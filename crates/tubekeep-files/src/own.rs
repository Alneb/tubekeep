//! Changes to the user's own videos and channels (docs/MANUAL.md). For these there is no YouTube to say what is true:
//! `info.json` is rewritten with what the user says, and the sidecars made from it follow. File names stay as they
//! were; only another channel means another folder.

use crate::history::{read_zst_json, stamp};
use crate::{Entry, FilesError, Library, Notes, io_err, names, nfo, now_rfc3339, write_atomic, write_zst};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use tubekeep_core::ChannelId;
use tubekeep_ytdlp::VideoInfo;

/// What to change; `None` leaves it as it is.
#[derive(Debug, Clone, Default)]
pub struct Edit {
    pub title: Option<String>,
    /// `YYYYMMDD`, as `info.json` has it.
    pub upload_date: Option<String>,
    pub description: Option<String>,
    /// A picture and its ending (`jpg`, `png`, `webp`).
    pub picture: Option<(Vec<u8>, String)>,
}

impl Library {
    pub fn edit_own(&self, entry: &Entry, edit: Edit) -> Result<(Entry, Notes), FilesError> {
        let mut notes = Notes::new();
        let dir = self.root.join(&entry.channel_dir);
        if let Some((bytes, ext)) = &edit.picture {
            self.swap_thumbnail(entry, &format!(".was-{}", stamp(&now_rfc3339())), bytes, ext, &mut notes)?;
        }
        rewrite(&dir, &entry.stem, |o| {
            for (k, v) in [("title", edit.title), ("upload_date", edit.upload_date), ("description", edit.description)] {
                if let Some(v) = v {
                    o.insert(k.into(), json!(v));
                }
            }
        })?;
        let (entry, more) = self.read_one(&entry.channel_dir, &entry.stem)?;
        notes.extend(more);
        Ok((entry, notes))
    }

    /// Moves a video with everything of it to another channel's folder. Nothing there is overwritten; when a file
    /// cannot be moved, those moved before it go back.
    pub fn move_to_channel(&self, entry: &Entry, id: &ChannelId, name: &str) -> Result<Entry, FilesError> {
        let to_name = self.channel_dir_for(id, name)?;
        if to_name == entry.channel_dir {
            return Ok(entry.clone());
        }
        let (from, to) = (self.root.join(&entry.channel_dir), self.root.join(&to_name));
        fs::create_dir_all(&to).map_err(io_err(&to))?;
        let mut mine = self.files_of(&entry.channel_dir, &entry.stem)?;
        // The video last, as when it came in.
        mine.sort_by_key(|n| Some(n.as_str()) == entry.media_ext.as_ref().map(|e| format!("{}.{e}", entry.stem)).as_deref());
        if let Some(taken) = mine.iter().map(|n| to.join(n)).find(|p| fs::symlink_metadata(p).is_ok()) {
            return Err(FilesError::Exists(taken));
        }
        let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
        for n in &mine {
            let (a, b) = (from.join(n), to.join(n));
            if let Err(e) = fs::rename(&a, &b) {
                for (a, b) in moved.iter().rev() {
                    let _ = fs::rename(b, a);
                }
                return Err(FilesError::Io { path: a, source: e });
            }
            moved.push((a, b));
        }
        name_in(&to, &entry.stem, id, name)?;
        let show = to.join("tvshow.nfo");
        if !show.exists() {
            write_atomic(&show, nfo::show(name, id, "").as_bytes())?;
        }
        Ok(self.read_one(&to_name, &entry.stem)?.0)
    }

    /// Gives an own channel another name, in every video's metadata. The folder keeps its name. Returns the videos as
    /// they are now, for the index.
    pub fn name_channel(&self, channel_dir: &str, id: &ChannelId, name: &str) -> Result<Vec<Entry>, FilesError> {
        let dir = self.root.join(channel_dir);
        let mut out = Vec::new();
        for e in fs::read_dir(&dir).map_err(io_err(&dir))?.flatten() {
            let file = e.file_name().to_string_lossy().into_owned();
            let Some(stem) = file.strip_suffix(".info.json.zst").filter(|s| names::video_id_of_stem(s).is_some()) else { continue };
            name_in(&dir, stem, id, name)?;
            out.push(self.read_one(channel_dir, stem)?.0);
        }
        write_atomic(&dir.join("tvshow.nfo"), nfo::show(name, id, "").as_bytes())?;
        Ok(out)
    }
}

fn name_in(dir: &Path, stem: &str, id: &ChannelId, name: &str) -> Result<(), FilesError> {
    rewrite(dir, stem, |o| {
        o.insert("channel_id".into(), json!(id));
        o.insert("channel".into(), json!(name));
        o.insert("uploader".into(), json!(name));
    })
}

/// Changes a video's `info.json`, then what is made from it.
fn rewrite(dir: &Path, stem: &str, change: impl FnOnce(&mut serde_json::Map<String, Value>)) -> Result<(), FilesError> {
    let at = |suffix: &str| dir.join(format!("{stem}{suffix}"));
    let path = at(".info.json.zst");
    let mut json = read_zst_json(&path)?;
    if let Some(o) = json.as_object_mut() {
        change(o);
    }
    let info = VideoInfo::from_json(&json).map_err(|source| FilesError::Info { path: path.clone(), source })?;
    write_zst(&path, &serde_json::to_vec(&json).unwrap_or_default())?;
    write_atomic(&at(".description"), info.description.as_bytes())?;
    write_atomic(&at(".nfo"), nfo::episode(&info).as_bytes())
}
