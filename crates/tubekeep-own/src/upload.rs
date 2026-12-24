//! Uploads from a browser, in pieces: `.tubekeep/uploads/<id>/` holds `upload.json` (what is coming, and what became of
//! it) and one `<n>.part` per file. The names people's files have are only ever text in the JSON, never a path.
//!
//! A piece is appended only at the offset the file has reached; anything else is answered with that offset. So a
//! piece sent twice, a lost answer or a closed page cannot damage a file: the browser asks where to go on.

use crate::plan::{Found, Planned, is_noise, plan};
use crate::take::{After, Channel, Shelf, TakeError, Taken, Wish, room};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use tubekeep_core::ChannelId;
use tubekeep_files::{Library, now_rfc3339};

/// The biggest piece taken; the browser sends smaller ones when a proxy refuses them.
pub const MAX_PIECE: usize = 16 << 20;
const MAX_FILES: usize = 2000;
/// An upload nobody continued for this long is removed.
const KEEP_DAYS: u64 = 14;

/// Where the videos go.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Dest {
    /// A channel of the library.
    Channel(ChannelId),
    /// By name: the library's channel of that name, else a new one.
    Name(String),
}

/// What became of one video.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Outcome {
    Taken(Taken),
    Failed { failed: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Upload {
    pub id: String,
    pub user: String,
    pub started_at: String,
    pub into: Dest,
    pub files: Vec<Found>,
    /// By the video's file name.
    #[serde(default)]
    pub wishes: BTreeMap<String, Wish>,
    #[serde(default)]
    pub done: BTreeMap<String, Outcome>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileView {
    pub name: String,
    pub size: u64,
    /// Bytes that arrived.
    pub have: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct VideoView {
    pub file: String,
    pub title: String,
    pub outcome: Option<Outcome>,
}

/// An upload as the page shows it.
#[derive(Debug, Clone, Serialize)]
pub struct View {
    pub id: String,
    pub user: String,
    pub started_at: String,
    pub into: Dest,
    pub files: Vec<FileView>,
    pub videos: Vec<VideoView>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum UploadError {
    #[error("no such upload")]
    NotFound,
    /// The file has this many bytes: go on there.
    #[error("the file has {0} bytes")]
    Offset(u64),
    #[error("{0}")]
    Bad(String),
    #[error("{0}")]
    NoRoom(String),
    #[error("{0}")]
    Io(String),
}

fn io(e: std::io::Error) -> UploadError {
    if e.kind() == std::io::ErrorKind::StorageFull {
        UploadError::NoRoom("the disk is full".into())
    } else {
        UploadError::Io(e.to_string())
    }
}

pub struct Uploads {
    dir: PathBuf,
    /// Pieces and changes to an `upload.json` one at a time: a check and the write after it belong together.
    turn: Mutex<()>,
}

impl Uploads {
    /// In the library's own folder (not the state folder): the same disk as the videos, so a finished upload is moved
    /// into place without a copy.
    pub fn new(library: &Library) -> Uploads {
        Uploads { dir: library.root.join(".tubekeep/uploads"), turn: Mutex::new(()) }
    }

    fn turn(&self) -> MutexGuard<'_, ()> {
        self.turn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The folder of an upload; only ids this module makes, so nothing else becomes a path.
    fn at(&self, id: &str) -> Result<PathBuf, UploadError> {
        let shape = id.len() == 16 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if shape { Ok(self.dir.join(id)) } else { Err(UploadError::NotFound) }
    }

    fn part(&self, id: &str, n: usize) -> Result<PathBuf, UploadError> {
        Ok(self.at(id)?.join(format!("{n}.part")))
    }

    fn have(&self, id: &str, n: usize) -> u64 {
        self.part(id, n).ok().and_then(|p| fs::metadata(p).ok()).map_or(0, |m| m.len())
    }

    pub fn get(&self, id: &str) -> Result<Upload, UploadError> {
        let bytes = fs::read(self.at(id)?.join("upload.json")).map_err(|_| UploadError::NotFound)?;
        serde_json::from_slice(&bytes).map_err(|e| UploadError::Io(e.to_string()))
    }

    fn put(&self, u: &Upload) -> Result<(), UploadError> {
        let dir = self.at(&u.id)?;
        let (tmp, path) = (dir.join("upload.json.new"), dir.join("upload.json"));
        fs::write(&tmp, serde_json::to_vec(u).unwrap_or_default()).map_err(io)?;
        fs::rename(&tmp, &path).map_err(io)
    }

    /// Every upload, oldest first.
    pub fn list(&self) -> Vec<Upload> {
        let mut all: Vec<Upload> = fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| self.get(&e.file_name().to_string_lossy()).ok())
            .collect();
        all.sort_by(|a, b| (&a.started_at, &a.id).cmp(&(&b.started_at, &b.id)));
        all
    }

    /// Starts an upload: the names and sizes are checked, and there must be room for all of it beside what other
    /// uploads still bring.
    pub fn start(
        &self,
        library: &Library,
        user: &str,
        into: Dest,
        files: Vec<Found>,
        wishes: BTreeMap<String, Wish>,
    ) -> Result<Upload, UploadError> {
        let bad = |m: &str| Err(UploadError::Bad(m.to_owned()));
        if files.is_empty() || files.len() > MAX_FILES {
            return bad("an upload has 1 to 2000 files");
        }
        let mut names = std::collections::BTreeSet::new();
        for f in &files {
            if f.name.is_empty()
                || f.name.len() > 1000
                || f.name.chars().any(char::is_control)
                || is_noise(&f.name)
                || !names.insert(&f.name)
            {
                return Err(UploadError::Bad(format!("{:?} cannot be the name of a file here", f.name)));
            }
        }
        if plan(&files).videos.is_empty() {
            return bad("there is no video among these files");
        }
        let _turn = self.turn();
        let coming: u64 = self.list().iter().map(|u| self.missing(u)).sum();
        let total = files.iter().fold(coming, |n, f| n.saturating_add(f.size));
        room(library, total).map_err(|e| UploadError::NoRoom(e.to_string()))?;
        let u = Upload {
            id: format!("{:016x}", crate::random()),
            user: user.to_owned(),
            started_at: now_rfc3339(),
            into,
            files,
            wishes,
            done: BTreeMap::new(),
        };
        fs::create_dir_all(self.at(&u.id)?).map_err(io)?;
        self.put(&u)?;
        Ok(u)
    }

    /// Bytes still to arrive.
    fn missing(&self, u: &Upload) -> u64 {
        let taken: Vec<String> = plan(&u.files)
            .videos
            .iter()
            .filter(|v| u.done.contains_key(&v.file))
            .flat_map(|v| v.files().into_iter().map(str::to_owned).collect::<Vec<_>>())
            .collect();
        u.files.iter().enumerate().filter(|(_, f)| !taken.contains(&f.name)).map(|(n, f)| f.size.saturating_sub(self.have(&u.id, n))).sum()
    }

    /// Appends a piece of file `n` at `offset`. Returns how many bytes the file has now.
    pub fn append(&self, id: &str, n: usize, offset: u64, bytes: &[u8]) -> Result<u64, UploadError> {
        let u = self.get(id)?;
        let size = u.files.get(n).ok_or(UploadError::NotFound)?.size;
        let _turn = self.turn();
        let have = self.have(id, n);
        if offset != have {
            return Err(UploadError::Offset(have));
        }
        let end = have + bytes.len() as u64;
        if end > size {
            return Err(UploadError::Bad(format!("the file was said to have {size} bytes; it changed while it was sent")));
        }
        let path = self.part(id, n)?;
        let mut f = fs::OpenOptions::new().create(true).append(true).open(&path).map_err(io)?;
        if let Err(e) = f.write_all(bytes) {
            // Not half a piece: the length says what arrived.
            let _ = f.set_len(have);
            return Err(io(e));
        }
        if end == size {
            f.sync_all().map_err(io)?;
        }
        Ok(end)
    }

    pub fn remove(&self, id: &str) -> Result<(), UploadError> {
        self.get(id)?;
        let _turn = self.turn();
        fs::remove_dir_all(self.at(id)?).map_err(io)
    }

    /// Forgets the failures, so the next look tries those videos again. With `not_youtube`, ids in their names are
    /// not taken for YouTube's.
    pub fn again(&self, id: &str, not_youtube: bool) -> Result<(), UploadError> {
        let _turn = self.turn();
        let mut u = self.get(id)?;
        let failed: Vec<String> = u.done.iter().filter(|(_, o)| matches!(o, Outcome::Failed { .. })).map(|(f, _)| f.clone()).collect();
        for f in failed {
            u.done.remove(&f);
            if not_youtube {
                u.wishes.entry(f).or_default().not_youtube = true;
            }
        }
        self.put(&u)
    }

    pub fn view(&self, u: &Upload) -> View {
        let planned = plan(&u.files).videos;
        // What was taken left the upload: it arrived all the same.
        let all = planned.iter().all(|v| u.done.contains_key(&v.file));
        let gone: BTreeSet<&str> = planned.iter().filter(|v| u.done.contains_key(&v.file)).flat_map(|v| v.files()).collect();
        let have = |n: usize, f: &Found| if all || gone.contains(f.name.as_str()) { f.size } else { self.have(&u.id, n) };
        View {
            id: u.id.clone(),
            user: u.user.clone(),
            started_at: u.started_at.clone(),
            into: u.into.clone(),
            files: u.files.iter().enumerate().map(|(n, f)| FileView { name: f.name.clone(), size: f.size, have: have(n, f) }).collect(),
            videos: planned
                .iter()
                .map(|v| VideoView {
                    title: u.wishes.get(&v.file).and_then(|w| w.title.clone()).unwrap_or(v.title.clone()),
                    outcome: u.done.get(&v.file).cloned(),
                    file: v.file.clone(),
                })
                .collect(),
        }
    }

    /// The videos of `u` that arrived with everything beside them and were not tried yet.
    fn ready(&self, u: &Upload) -> Vec<Planned> {
        let index = |name: &str| u.files.iter().position(|f| f.name == name);
        let whole = |name: &str| index(name).is_some_and(|n| self.have(&u.id, n) == u.files[n].size);
        plan(&u.files).videos.into_iter().filter(|v| !u.done.contains_key(&v.file) && v.files().iter().all(|f| whole(f))).collect()
    }

    /// Takes every video that has arrived; `tell` hears the title of each. Returns how many came in.
    pub fn take_ready(&self, shelf: &Shelf<'_>, stop: &dyn Fn() -> bool, tell: &mut dyn FnMut(Option<&str>)) -> usize {
        let mut added = 0;
        for u in self.list() {
            for v in self.ready(&u) {
                if stop() {
                    return added;
                }
                let wish = u.wishes.get(&v.file).cloned().unwrap_or_default();
                tell(Some(wish.title.as_deref().unwrap_or(&v.title)));
                let outcome = self.take(shelf, &u, &v, &wish);
                added += usize::from(matches!(&outcome, Outcome::Taken(Taken::Added { .. })));
                if let Outcome::Failed { failed } = &outcome {
                    eprintln!("[own] upload {}: {}: {failed}", u.id, v.file);
                }
                let _turn = self.turn();
                // Read again: it may have been removed or changed meanwhile.
                if let Ok(mut now) = self.get(&u.id) {
                    now.done.insert(v.file.clone(), outcome);
                    if let Err(e) = self.put(&now) {
                        tubekeep_core::problems::report(
                            "own videos",
                            format!("the upload of {} could not be noted: {e}", v.file),
                            Vec::new(),
                        );
                    }
                }
            }
        }
        tell(None);
        added
    }

    fn take(&self, shelf: &Shelf<'_>, u: &Upload, v: &Planned, wish: &Wish) -> Outcome {
        let at = |name: &str| {
            let n = u.files.iter().position(|f| f.name == name).unwrap_or(usize::MAX);
            self.dir.join(&u.id).join(format!("{n}.part"))
        };
        let modified = u.files.iter().find(|f| f.name == v.file).and_then(|f| f.modified);
        let result = u.into.find(shelf).and_then(|c| {
            let taken = shelf.take(v, wish, modified, &c, &at, After::Remove)?;
            if let Some(p) = plan(&u.files).channel_picture {
                // Not worth failing the video for.
                let _ = shelf.channel_picture(&c, &at(&p), After::Remove);
            }
            Ok(taken)
        });
        match result {
            Ok(t) => {
                if matches!(t, Taken::Already { .. }) {
                    v.files().iter().for_each(|f| drop(fs::remove_file(at(f))));
                }
                Outcome::Taken(t)
            }
            Err(e) => Outcome::Failed { failed: e.to_string() },
        }
    }
}

impl Dest {
    /// The channel it names now.
    pub fn find(&self, shelf: &Shelf<'_>) -> Result<Channel, TakeError> {
        match self {
            Dest::Name(n) => shelf.channel(n),
            Dest::Channel(id) => match shelf.store.channel(id) {
                Ok(Some(c)) => Ok(Channel { id: c.id, name: c.name, new: false }),
                Ok(None) => Err(TakeError::Refused("the channel chosen for it is no longer in the library".into())),
                Err(e) => Err(TakeError::NotNow(e.to_string())),
            },
        }
    }
}

impl Uploads {
    /// Removes uploads nobody continued for [`KEEP_DAYS`].
    pub fn clean(&self) {
        for u in self.list() {
            let Ok(dir) = self.at(&u.id) else { continue };
            let newest =
                fs::read_dir(&dir).into_iter().flatten().flatten().filter_map(|e| e.metadata().and_then(|m| m.modified()).ok()).max();
            if newest.and_then(|t| t.elapsed().ok()).is_some_and(|a| a.as_secs() > KEEP_DAYS * 86_400) {
                eprintln!("[own] upload {} of {}: not continued for {KEEP_DAYS} days; removed", u.id, u.user);
                let _ = self.remove(&u.id);
            }
        }
    }
}
