//! Replacing a kept video's media file with a new download of it (a lower resolution, another codec): the media
//! file changes, nothing else does. The sidecars (info.json, subtitles, comments, history, thumbnail, what the
//! user decided) stay as they are, so the video's archive is the same video with a smaller file.

use std::fs;
use std::path::Path;

use crate::{Entry, FilesError, Library, MEDIA_EXTS, io_err, move_file};

impl Library {
    /// Moves the media file yt-dlp left in `work` over `entry`'s. Same extension: renamed over it (never a moment
    /// without a file). Another one: the new file is put next to the old one first, then the old one goes.
    /// Returns the video read back from its files.
    pub fn replace_media(&self, entry: &Entry, work: &Path) -> Result<Entry, FilesError> {
        let id = entry.info.id.as_str();
        let new = fs::read_dir(work)
            .map_err(io_err(work))?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .find(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .and_then(|n| n.strip_prefix(&format!("{id}.")))
                    .is_some_and(|r| MEDIA_EXTS.contains(&r))
            })
            .ok_or_else(|| FilesError::NoMedia(entry.info.id.clone()))?;
        let ext = new.extension().and_then(|e| e.to_str()).unwrap_or_default().to_owned();
        let dir = self.root.join(&entry.channel_dir);
        let target = dir.join(format!("{}.{ext}", entry.stem));
        // Into the library's folder first (a copy when the work folder is on another disk), then one rename.
        let staged = dir.join(format!("{}.{ext}.replacing", entry.stem));
        move_file(&new, &staged)?;
        let old = entry.media_ext.as_deref().map(|e| dir.join(format!("{}.{e}", entry.stem)));
        if old.as_deref() != Some(target.as_path()) && target.exists() {
            let _ = fs::remove_file(&staged);
            return Err(FilesError::Exists(target));
        }
        fs::rename(&staged, &target).map_err(io_err(&target))?;
        if let Some(old) = old.filter(|o| *o != target) {
            fs::remove_file(&old).map_err(io_err(&old))?;
        }
        Ok(self.read_one(&entry.channel_dir, &entry.stem)?.0)
    }
}
