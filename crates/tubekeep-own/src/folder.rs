//! The library's visible folder for people's own videos, [`ADD_DIR`]: each folder in it becomes a channel. It is looked
//! at again and again; a folder is taken only once nothing in it has changed for [`SETTLE`], so a copy still running
//! is left alone. What cannot be taken stays, with the reason, until something in the folder changes.

use crate::plan::{Found, Left, is_noise, plan};
use crate::take::{After, Channel, Shelf, TakeError, Taken, Wish, clean_work};
use serde::Serialize;
use std::collections::BTreeMap;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tubekeep_files::{ADD_DIR, Library};

/// How long a folder must stay as it is before it is taken.
pub const SETTLE: Duration = Duration::from_secs(60);
/// When to try again what may work later (no room, YouTube not answering).
const RETRY: Duration = Duration::from_secs(1800);
/// Folders inside a channel's folder are searched this deep.
const DEPTH: usize = 4;

/// The channel of videos that lie in no folder.
pub const LOOSE: &str = "My videos";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Waiting until nothing changes any more.
    Settling,
    Taking,
    /// Done with it; what is left could not be taken.
    Left,
}

/// One folder in "Add videos here", for the page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Status {
    /// The folder's name; [`LOOSE`] for the files in none.
    pub name: String,
    pub state: State,
    /// Videos not taken yet.
    pub videos: usize,
    pub left: Vec<Left>,
}

struct Seen {
    print: u64,
    since: Instant,
    /// This state of the folder was dealt with; `Some` time: try again then.
    done: Option<Option<Instant>>,
    status: Status,
}

/// What it knows about each folder between two looks.
#[derive(Default)]
pub struct Watch {
    seen: BTreeMap<String, Seen>,
}

/// Creates the folder, with a note for Jellyfin to pass it by. Not being able to is no failure of the server.
pub fn prepare(library: &Library) -> Result<PathBuf, String> {
    let dir = library.root.join(ADD_DIR);
    if !dir.is_dir() {
        fs::create_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let ignore = dir.join(".ignore");
    if !ignore.exists() {
        fs::write(&ignore, "").map_err(|e| format!("{}: {e}", ignore.display()))?;
    }
    Ok(dir)
}

impl Watch {
    pub fn status(&self) -> Vec<Status> {
        self.seen.values().map(|s| s.status.clone()).collect()
    }

    /// Tries everything again at the next look, also what was refused.
    pub fn again(&mut self) {
        self.seen.values_mut().for_each(|s| s.done = None);
    }

    /// One look at the whole folder, taking what is ready. `tell` hears of every change of the status, with the title
    /// being taken. Returns how many videos came in.
    pub fn look(&mut self, shelf: &Shelf<'_>, now: Instant, stop: &dyn Fn() -> bool, tell: &mut dyn FnMut(&Watch, Option<&str>)) -> usize {
        let root = shelf.library.root.join(ADD_DIR);
        let Ok(entries) = fs::read_dir(&root) else {
            self.seen.clear();
            return 0;
        };
        let mut units: Vec<String> = vec![String::new()];
        units.extend(
            entries
                .flatten()
                .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|n| !is_noise(n)),
        );
        self.seen.retain(|k, _| units.contains(k));
        let mut added = 0;
        for unit in units {
            if stop() {
                break;
            }
            added += self.unit(shelf, &root, &unit, now, stop, tell);
        }
        added
    }

    fn unit(
        &mut self,
        shelf: &Shelf<'_>,
        root: &Path,
        unit: &str,
        now: Instant,
        stop: &dyn Fn() -> bool,
        tell: &mut dyn FnMut(&Watch, Option<&str>),
    ) -> usize {
        let dir = if unit.is_empty() { root.to_owned() } else { root.join(unit) };
        let (files, refused) = list(&dir, if unit.is_empty() { 0 } else { DEPTH });
        if files.is_empty() && refused.is_empty() {
            self.seen.remove(unit);
            return 0;
        }
        let print = print_of(&files, &refused);
        let planned = plan(&files);
        let status = Status {
            name: if unit.is_empty() { LOOSE.to_owned() } else { unit.to_owned() },
            state: State::Settling,
            videos: planned.videos.len(),
            left: Vec::new(),
        };
        let seen = self.seen.entry(unit.to_owned()).or_insert_with(|| Seen { print, since: now, done: None, status: status.clone() });
        if seen.print != print {
            *seen = Seen { print, since: now, done: None, status };
            tell(self, None);
            return 0;
        }
        let waits = match seen.done {
            Some(None) => true,
            Some(Some(at)) => now < at,
            None => false,
        };
        if waits || now.duration_since(seen.since) < SETTLE {
            return 0;
        }

        seen.status.state = State::Taking;
        seen.status.left.clear();
        let mut left = refused;
        let mut later = false;
        let mut added = 0;
        let mut channel: Option<Channel> = None;
        for v in &planned.videos {
            if stop() {
                return added;
            }
            tell(self, Some(&v.title));
            let modified = files.iter().find(|f| f.name == v.file).and_then(|f| f.modified);
            let result = channel.take().map_or_else(|| shelf.channel(if unit.is_empty() { LOOSE } else { unit }), Ok).and_then(|c| {
                let r = shelf.take(v, &Wish::default(), modified, &c, &|f| dir.join(f), After::Remove);
                channel = Some(c);
                r
            });
            match result {
                Ok(Taken::Added { .. }) => added += 1,
                Ok(Taken::Already { title, .. }) => left.push(Left::new(&v.file, format!("already in the library, as \"{title}\""))),
                Err(e) => {
                    later |= matches!(e, TakeError::NotNow(_));
                    left.push(Left::new(&v.file, e.to_string()));
                }
            }
            if let Some(s) = self.seen.get_mut(unit) {
                s.status.videos = s.status.videos.saturating_sub(1);
            }
        }
        left.extend(planned.left);
        if let Some(p) = &planned.channel_picture {
            match channel.as_ref().map_or(Ok(false), |c| shelf.channel_picture(c, &dir.join(p), After::Remove)) {
                Ok(true) => {}
                Ok(false) => left.push(Left::new(p, "a picture not used: the channel has one, or it cannot be read")),
                Err(e) => left.push(Left::new(p, e.to_string())),
            }
        }
        if added > 0 && !unit.is_empty() {
            remove_empty(&dir, DEPTH);
        }
        for l in &left {
            eprintln!("[own] {ADD_DIR}/{unit}: {} stays: {}", l.file, l.why);
        }
        let (files, refused) = list(&dir, if unit.is_empty() { 0 } else { DEPTH });
        if files.is_empty() && refused.is_empty() {
            self.seen.remove(unit);
        } else if let Some(s) = self.seen.get_mut(unit) {
            s.print = print_of(&files, &refused);
            s.done = Some(later.then(|| now + RETRY));
            s.status.state = State::Left;
            s.status.videos = plan(&files).videos.len();
            s.status.left = left;
        }
        clean_work(shelf.library);
        tell(self, None);
        added
    }
}

/// The files of a folder and of the folders in it, by their path inside it; and what is never followed or taken.
pub fn list(dir: &Path, depth: usize) -> (Vec<Found>, Vec<Left>) {
    let (mut files, mut left) = (Vec::new(), Vec::new());
    walk(dir, "", depth, &mut files, &mut left);
    files.sort_by(|a, b| a.name.cmp(&b.name));
    (files, left)
}

fn walk(dir: &Path, prefix: &str, depth: usize, files: &mut Vec<Found>, left: &mut Vec<Left>) {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return, // just emptied and removed
        Err(e) => return left.push(Left::new(format!("{prefix}(folder)"), format!("tubekeep cannot read the folder: {e}"))),
    };
    for e in entries.flatten() {
        let Ok(name) = e.file_name().into_string() else {
            left.push(Left::new(e.file_name().to_string_lossy(), "its name is not readable text; rename it"));
            continue;
        };
        if is_noise(&name) {
            continue;
        }
        let path = format!("{prefix}{name}");
        // Of the entry itself: a link is seen as a link.
        let Ok(m) = fs::symlink_metadata(e.path()) else { continue };
        if m.is_dir() {
            if depth > 0 {
                walk(&e.path(), &format!("{path}/"), depth - 1, files, left);
            }
        } else if m.is_file() {
            let modified = m.modified().ok().and_then(|t| jiff::Timestamp::try_from(t).ok()).map(|t| t.as_second());
            files.push(Found { name: path, size: m.len(), modified });
        } else {
            left.push(Left::new(path, "a link or something else than a file: not followed"));
        }
    }
}

fn print_of(files: &[Found], left: &[Left]) -> u64 {
    let mut h = DefaultHasher::new();
    for f in files {
        (&f.name, f.size, f.modified).hash(&mut h);
    }
    for l in left {
        l.file.hash(&mut h);
    }
    h.finish()
}

/// Removes the folder and those inside it that hold nothing but what operating systems leave behind.
fn remove_empty(dir: &Path, depth: usize) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut litter = Vec::new();
    for e in entries.flatten() {
        if e.file_type().is_ok_and(|t| t.is_dir()) && depth > 0 {
            remove_empty(&e.path(), depth - 1);
        } else if matches!(
            e.file_name().to_string_lossy().to_ascii_lowercase().as_str(),
            "thumbs.db" | "desktop.ini" | ".ds_store" | ".directory"
        ) {
            litter.push(e.path());
        }
    }
    let left = fs::read_dir(dir).map(|d| d.flatten().count()).unwrap_or(usize::MAX);
    if left == litter.len() {
        for l in litter {
            let _ = fs::remove_file(l);
        }
        let _ = fs::remove_dir(dir);
    }
}
