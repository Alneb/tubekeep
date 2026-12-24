//! Own videos and channels changed after they were added: the files first, then the index.

use crate::media;
use crate::take::{Channel, compact_date};
use serde::Deserialize;
use tubekeep_core::{ChannelId, VideoId};
use tubekeep_files::{ChannelArt, Library};
use tubekeep_store::{Store, StoreError, VideoDetail};

/// A picture somebody chose.
pub enum Picture {
    Bytes(Vec<u8>),
    /// The frame at this second of the video.
    Frame(f64),
}

/// `None`: unchanged.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Change {
    pub title: Option<String>,
    /// `YYYY-MM-DD`.
    pub date: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum EditError {
    #[error("not in the library")]
    NotFound,
    /// Somebody else describes it: YouTube.
    #[error("only your own videos and channels can be changed; this one is YouTube's")]
    NotOwn,
    #[error("{0}")]
    Bad(String),
    #[error("{0}")]
    Failed(String),
}

impl From<StoreError> for EditError {
    fn from(e: StoreError) -> EditError {
        EditError::Failed(e.to_string())
    }
}

impl From<tubekeep_files::FilesError> for EditError {
    fn from(e: tubekeep_files::FilesError) -> EditError {
        EditError::Failed(e.to_string())
    }
}

const MAX_TITLE: usize = 300;
const MAX_DESCRIPTION: usize = 100_000;

fn own(store: &Store, id: &VideoId) -> Result<VideoDetail, EditError> {
    let d = store.video(id)?.ok_or(EditError::NotFound)?;
    if id.is_own() { Ok(d) } else { Err(EditError::NotOwn) }
}

fn title_of(t: &str) -> Result<String, EditError> {
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() || t.chars().count() > MAX_TITLE {
        return Err(EditError::Bad(format!("a name of 1 to {MAX_TITLE} characters is needed")));
    }
    Ok(t)
}

pub fn video(library: &Library, store: &Store, id: &VideoId, change: &Change) -> Result<(), EditError> {
    let d = own(store, id)?;
    let upload_date = match change.date.as_deref() {
        None => None,
        Some(t) => Some(compact_date(Some(t)).ok_or_else(|| EditError::Bad("the date is written YYYY-MM-DD".into()))?),
    };
    if change.description.as_ref().is_some_and(|t| t.chars().count() > MAX_DESCRIPTION) {
        return Err(EditError::Bad(format!("the description is at most {MAX_DESCRIPTION} characters")));
    }
    let edit = tubekeep_files::Edit {
        title: change.title.as_deref().map(title_of).transpose()?,
        upload_date,
        description: change.description.clone(),
        picture: None,
    };
    write(library, store, &d, edit)
}

pub fn video_picture(library: &Library, store: &Store, id: &VideoId, picture: Picture) -> Result<(), EditError> {
    let d = own(store, id)?;
    let bytes = match picture {
        Picture::Bytes(b) => b,
        Picture::Frame(at) => {
            let rel = d.row.media.as_ref().ok_or_else(|| EditError::Bad("the video has no file to take a picture from".into()))?;
            media::frame_at(&library.root.join(rel), at.max(0.0))
                .ok_or_else(|| EditError::Bad("the video has no picture at that moment".into()))?
        }
    };
    let ext = media::picture_ext(&bytes).ok_or_else(not_a_picture)?;
    write(library, store, &d, tubekeep_files::Edit { picture: Some((bytes, ext.into())), ..Default::default() })?;
    forget_small(library, &format!("{id}-"));
    Ok(())
}

fn not_a_picture() -> EditError {
    EditError::Bad("not a JPEG, PNG or WebP picture".into())
}

fn write(library: &Library, store: &Store, d: &VideoDetail, edit: tubekeep_files::Edit) -> Result<(), EditError> {
    let (entry, _) = library.read_one(&d.channel_dir, &d.stem)?;
    let (entry, notes) = library.edit_own(&entry, edit)?;
    for n in notes {
        eprintln!("[own] {}: {n}", entry.stem);
    }
    Ok(store.upsert(&entry)?)
}

/// Puts the video in another channel.
pub fn move_video(library: &Library, store: &Store, id: &VideoId, to: &Channel) -> Result<(), EditError> {
    let d = own(store, id)?;
    let (entry, _) = library.read_one(&d.channel_dir, &d.stem)?;
    let entry = library.move_to_channel(&entry, &to.id, &to.name)?;
    Ok(store.upsert(&entry)?)
}

fn own_channel(store: &Store, id: &ChannelId) -> Result<String, EditError> {
    let dir = store.channel_dir(id)?.ok_or(EditError::NotFound)?;
    if id.is_own() { Ok(dir) } else { Err(EditError::NotOwn) }
}

pub fn channel_name(library: &Library, store: &Store, id: &ChannelId, name: &str) -> Result<(), EditError> {
    let dir = own_channel(store, id)?;
    for e in library.name_channel(&dir, id, &title_of(name)?)? {
        store.upsert(&e)?;
    }
    Ok(())
}

pub fn channel_picture(library: &Library, store: &Store, id: &ChannelId, bytes: &[u8]) -> Result<(), EditError> {
    let dir = own_channel(store, id)?;
    media::picture_ext(bytes).ok_or_else(not_a_picture)?;
    library.update_channel_art(&dir, ChannelArt::Poster, bytes).map_err(EditError::Failed)?;
    forget_small(library, &format!("channels/{id}-poster-"));
    Ok(())
}

/// Removes the small copies the grids are served, so the new picture shows at once.
fn forget_small(library: &Library, start: &str) {
    for w in [96, 320, 640] {
        let _ = std::fs::remove_file(library.thumb_cache().join(format!("{start}{w}.jpg")));
    }
}
