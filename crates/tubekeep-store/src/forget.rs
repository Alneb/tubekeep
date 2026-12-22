//! Deleting a video from the index, like TubeArchivist's "delete" and "delete and ignore". The files are the
//! caller's job (`tubekeep_files::Library::delete_video`), done first: if they cannot all be removed, the index
//! still describes what is on disk.

use crate::{QueueItem, Store, StoreError};
use tubekeep_core::VideoId;

impl Store {
    /// Forgets a video everywhere: the index (with its subtitles, history and search entry), SponsorBlock,
    /// votes, the refresh schedule, every user's progress and its queue item. With `ignore`, that item is put
    /// back as ignored, so adding the video again is refused until someone retries it. `false` when the
    /// video was not in the library (nothing is changed then).
    pub fn video_delete(&self, id: &VideoId, ignore: Option<&QueueItem>) -> Result<bool, StoreError> {
        let tx = self.write_tx()?;
        let n = tx.execute("DELETE FROM videos WHERE id = ?1", [id.as_str()])?;
        if n == 0 {
            return Ok(false);
        }
        tx.execute("DELETE FROM video_fts WHERE rowid = (SELECT n FROM video_rows WHERE id = ?1)", [id.as_str()])?;
        for table in [
            "video_rows WHERE id",
            "sponsorblock WHERE video_id",
            "votes WHERE video_id",
            "refresh WHERE video_id",
            "user_video WHERE video_id",
            "later WHERE video_id",
            "jellyfin_sync WHERE video_id",
            "queue WHERE video_id",
            "media_info WHERE video_id",
            "file_conform WHERE video_id",
            "wanted_missing WHERE video_id",
            "refresh_asked WHERE video_id",
        ] {
            tx.execute(&format!("DELETE FROM {table} = ?1"), [id.as_str()])?;
        }
        crate::transcripts::drop_video(&tx, id.as_str())?;
        tx.commit()?;
        if let Some(item) = ignore {
            self.queue_put(item, true)?;
        }
        Ok(true)
    }
}
