//! The file updates: one thread that brings every media file in line with the settings and SponsorBlock, one file
//! at a time and slowly (docs/LAYOUT.md "Files brought in line"). A file is rewritten once, without re-encoding:
//! - the container the download settings name (an MP4 becomes an MKV when they say MKV; an MKV is never made MP4);
//! - the subtitles, tags, cover and (MKV) info.json inside, when "bundle everything" is on;
//! - SponsorBlock's segments as chapters, cut out of YouTube's chapters, and a `<stem>.edl` skip list beside it.
//!
//! Gentle on the disk: the rewrite runs at idle I/O and CPU priority, never while the runner works, not while the
//! disks are at their limit with something else (at most half an hour per file), and the job
//! rests after each file so the average traffic stays under `files.max_mib_per_s`. It fails gracefully: a file that
//! fails is left as it was and tried again later (an hour, then 4, 16… up to a week); three failures in a row pause
//! the job for an hour; a disk without room for a copy pauses it for six. Its progress is kept in the index, so a
//! restart goes on where it stopped. What it does is shown in the web UI (Background).

use crate::background::{self, State};
use crate::worker::RUNNER_BUSY;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};
use tubekeep_core::VideoId;
use tubekeep_core::watch::SbCategory;
use tubekeep_files::Library;
use tubekeep_files::chapters::{
    Gentle, NO_SPACE, Plan, Span, merge, shared, sponsor_spans, stream_data_refused, takes_chapters, target_ext,
};
use tubekeep_store::{ConformSource, Store};

const ID: &str = "files";
const NAME: &str = "File updates";
/// A pass also runs this long after the last one with nothing poking it (retries come due).
const EVERY: Duration = Duration::from_secs(6 * 3600);

static POKE: Mutex<Option<Sender<()>>> = Mutex::new(None);

/// Asks for a pass (after a run brought or refreshed videos, or the settings changed). Nothing before [`start`].
pub fn poke() {
    if let Some(tx) = POKE.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
        let _ = tx.send(());
    }
}

/// Starts the thread; its first pass begins a minute after the server, then after each poke.
pub fn start(root: PathBuf, db: PathBuf) {
    {
        let (tx, rx) = channel::<()>();
        let spawned = std::thread::Builder::new().name("tubekeep-files".into()).spawn(move || {
            let library = Library::new(&root);
            let gentle = Gentle::detect();
            if !gentle.ionice {
                eprintln!("[files] no ionice here: rewrites run at the lowest CPU priority only");
            }
            // Listed from the start, so the Background page does not miss it during its first minute.
            background::update(ID, NAME, |j| {
                j.state = State::Waiting;
                j.detail = "Starts a minute after the server.".into();
            });
            let _ = rx.recv_timeout(Duration::from_secs(60));
            loop {
                while rx.try_recv().is_ok() {}
                if let Err(e) = pass(&library, &db, gentle, &rx) {
                    tubekeep_core::problems::report("files", e.clone(), vec![]);
                    background::update(ID, NAME, |j| {
                        j.state = State::Waiting;
                        j.last_error = Some(e);
                    });
                }
                match rx.recv_timeout(EVERY) {
                    Ok(()) | Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        });
        if let Err(e) = spawned {
            tubekeep_core::problems::report("files", format!("thread: {e}"), vec![]);
        }
        *POKE.lock().unwrap_or_else(PoisonError::into_inner) = Some(tx);
    }
}

/// A segment as the index keeps it (the player's JSON).
#[derive(Deserialize)]
struct StoredSegment {
    category: String,
    start_s: f64,
    end_s: f64,
}

/// The segments as chapters get them ([`sponsor_spans`]).
fn spans(json: Option<&str>) -> Vec<Span> {
    let list: Vec<StoredSegment> = json.and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default();
    sponsor_spans(list.into_iter().filter_map(|s| Some((SbCategory::from_api(&s.category)?, s.start_s, s.end_s))))
}

/// The key of everything that decides what a file should be: when it is the one recorded, nothing is read.
fn inputs_key(src: &ConformSource, target: &str, subtitles: bool, metadata: bool, listing: &[String], size: u64) -> String {
    let prefix = format!("{}.", src.stem);
    let mut sidecars: Vec<&String> =
        listing.iter().filter(|n| n.starts_with(&prefix) && (n.ends_with(".srt") || n.ends_with(".vtt"))).collect();
    sidecars.sort();
    let mut h = Sha256::new();
    for part in [target, if subtitles { "s" } else { "-" }, if metadata { "m" } else { "-" }, src.segments_json.as_deref().unwrap_or("")] {
        h.update(part.as_bytes());
        h.update([0]);
    }
    for s in sidecars {
        h.update(s.as_bytes());
        h.update([0]);
    }
    h.update(format!("{}.{}:{size}", src.stem, src.media_ext).as_bytes());
    h.finalize().iter().take(12).map(|b| format!("{b:02x}")).collect()
}

/// When to try a file again after its `failures`-th failure in a row: 1 h, 4 h, 16 h, 64 h, then a week.
fn retry_after(failures: i64) -> String {
    let hours = 4f64.powi((failures.max(1) - 1) as i32).min(168.0) as i64;
    (jiff::Timestamp::now() + jiff::SignedDuration::from_hours(hours)).to_string()
}

fn later(d: Duration) -> String {
    (jiff::Timestamp::now() + jiff::SignedDuration::try_from(d).unwrap_or_default()).to_string()
}

/// Why one file was not brought in line.
enum Fail {
    /// The server is going: not the file's fault, nothing recorded.
    Stopping,
    /// The file stays as it was and is tried again later.
    File(String),
}

impl From<String> for Fail {
    fn from(e: String) -> Self {
        Fail::File(e)
    }
}

/// What the job says when a pass is over.
fn idle_detail(failed: u64, linked: u64) -> String {
    let mut d = match failed {
        0 => "Every file is up to date".to_owned(),
        n => format!("Every file is up to date but {n} that wait for a retry"),
    };
    if linked > 0 {
        d += &format!(
            "{} {linked} that share their data with another copy (hard links, e.g. TubeArchivist's folder after the \
             import): rewriting them would store them twice, so they stay as they are until the other copy is deleted",
            if failed > 0 { ", and" } else { " but" }
        );
    }
    d + "."
}

/// Waits `d` (cut short by a poke, which may have changed the settings). Returns false if the server is going.
fn rest(rx: &Receiver<()>, d: Duration) -> bool {
    !matches!(rx.recv_timeout(d), Err(RecvTimeoutError::Disconnected))
}

/// Above this share of the last minute with everything stuck waiting for a disk (percent), a rewrite waits.
const DISK_BUSY: f64 = 30.0;
/// The longest one file waits for a quieter disk, in minutes: a scrub can take a day, and the job must still get on.
const DISK_WAIT: u32 = 30;

/// The machine-wide share of the last minute in which every task that had work was waiting for a disk, from
/// `/proc/pressure/io`. None where the kernel does not say.
fn disk_pressure(text: &str) -> Option<f64> {
    text.lines().find_map(|l| l.strip_prefix("full "))?.split(' ').find_map(|w| w.strip_prefix("avg60="))?.parse().ok()
}

fn disk_busy() -> bool {
    fs::read_to_string("/proc/pressure/io").ok().and_then(|t| disk_pressure(&t)).is_some_and(|p| p > DISK_BUSY)
}

/// One pass over the library, newest videos first.
fn pass(library: &Library, db: &std::path::Path, gentle: Gentle, rx: &Receiver<()>) -> Result<(), String> {
    let settings = library.load_settings().map_err(|e| e.to_string())?;
    if !settings.files.update_existing {
        background::update(ID, NAME, |j| {
            j.state = State::Off;
            j.detail = "Off in Settings → Existing files.".into();
        });
        return Ok(());
    }
    let store = Store::open(db).map_err(|e| format!("{}: {e}", db.display()))?;
    let sources: Vec<ConformSource> =
        store.conform_sources().map_err(|e| e.to_string())?.into_iter().filter(|s| takes_chapters(&s.media_ext)).collect();
    let rows = store.conform_rows().map_err(|e| e.to_string())?;
    let now = jiff::Timestamp::now().to_string();
    let total = sources.len() as u64;
    let mut done = 0u64;
    let mut failed = 0u64;
    let mut listings: HashMap<String, Vec<String>> = HashMap::new();
    let mut in_a_row = 0;
    let mut renamed = 0u32;
    let mut linked = 0u64;
    background::update(ID, NAME, |j| {
        j.state = State::Running;
        j.detail = "Looking at what needs doing…".into();
        j.total = Some(total);
        j.done = None;
        j.until = None;
    });

    for src in &sources {
        // The settings are read again before each file: turning the job off, or changing the speed, takes effect now.
        let settings = library.load_settings().unwrap_or_else(|_| settings.clone());
        if !settings.files.update_existing {
            background::update(ID, NAME, |j| {
                j.state = State::Off;
                j.detail = "Off in Settings → Existing files.".into();
            });
            return Ok(());
        }
        let d = &settings.downloads;
        let target = target_ext(&src.media_ext, d.container);
        let listing = listings
            .entry(src.channel_dir.clone())
            .or_insert_with(|| {
                fs::read_dir(library.root.join(&src.channel_dir))
                    .map(|rd| rd.filter_map(Result::ok).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
                    .unwrap_or_default()
            })
            .clone();
        let media = library.media_path(&src.channel_dir, &src.stem, &src.media_ext);
        let Ok(size) = fs::metadata(&media).map(|m| m.len()) else { continue }; // missing: the scan's business
        let key = inputs_key(src, &target, d.embed_subtitles, d.embed_metadata, &listing, size);
        let row = rows.get(&src.id).cloned().unwrap_or_default();
        if row.inputs.as_deref() == Some(key.as_str()) {
            done += 1;
            continue;
        }
        if row.retry_after.as_deref().is_some_and(|t| t > now.as_str()) {
            failed += 1;
            continue;
        }
        // Shared with another name (a hard link into TubeArchivist's folder): a rewrite would store it twice. Not a
        // failure: it is looked at again each pass and updated once the other copy is gone.
        if shared(&media) {
            linked += 1;
            // The skip list is a file of its own: it costs nothing to write, and players use it at once.
            if let Err(e) = library.write_edl(&src.channel_dir, &src.stem, &spans(src.segments_json.as_deref())) {
                eprintln!("[files] {}: {e}", src.stem);
            }
            continue;
        }
        let Ok(id) = src.id.parse::<VideoId>() else { continue };
        let outcome = (|| -> Result<Option<String>, Fail> {
            let entry = library.entry(&src.channel_dir, &src.stem, &listing).map_err(|e| Fail::File(e.to_string()))?;
            let segs = spans(src.segments_json.as_deref());
            let info_path = library.root.join(&src.channel_dir).join(format!("{}.info.json.zst", src.stem));
            let youtube = tubekeep_files::player::read_zst(&info_path)
                .ok()
                .flatten()
                .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
                .map(|v| tubekeep_files::player::timeline(&v).chapters)
                .unwrap_or_default();
            let duration = src.duration_s.or(entry.info.duration_seconds.map(|d| d as f64)).unwrap_or(0.0);
            let chapters = if segs.is_empty() { youtube } else { merge(&youtube, &segs, duration) };
            if let Err(e) = library.write_edl(&src.channel_dir, &src.stem, &segs) {
                eprintln!("[files] {}: {e}", src.stem);
            }
            let plan = Plan { ext: target.clone(), chapters, subtitles: d.embed_subtitles, metadata: d.embed_metadata };
            if library.conforms(&entry, &plan)? {
                return Ok(None);
            }
            // The disk is shared: downloads go first.
            while RUNNER_BUSY.load(Ordering::SeqCst) {
                background::update(ID, NAME, |j| {
                    j.state = State::Waiting;
                    j.detail = "Waiting for the downloads to finish.".into();
                });
                if !rest(rx, Duration::from_secs(60)) {
                    return Err(Fail::Stopping);
                }
            }
            // So do the other programs: a scrub, a backup or a player's scan already has the disk at its limit.
            let mut waited = 0;
            while waited < DISK_WAIT && disk_busy() {
                background::update(ID, NAME, |j| {
                    j.state = State::Waiting;
                    j.detail = "Waiting: the disks are busy with something else.".into();
                });
                if !rest(rx, Duration::from_secs(60)) {
                    return Err(Fail::Stopping);
                }
                waited += 1;
            }
            background::update(ID, NAME, |j| {
                j.state = State::Running;
                j.detail = format!(
                    "{} ({} MiB{})",
                    entry.info.title,
                    size >> 20,
                    if target != src.media_ext { format!(", {} → {target}", src.media_ext) } else { String::new() }
                );
            });
            let started = Instant::now();
            let reserve = u64::from(settings.files.reserve_gib) << 30;
            let pass = |plan: &Plan| {
                library.conform(&entry, plan, gentle, reserve, &mut |written, total| {
                    background::update(ID, NAME, |j| {
                        j.detail = format!(
                            "{} ({} of {} MiB written{})",
                            entry.info.title,
                            written >> 20,
                            total >> 20,
                            if plan.ext != src.media_ext { format!(", {} → {}", src.media_ext, plan.ext) } else { String::new() }
                        );
                    });
                    true
                })
            };
            let ext = match pass(&plan) {
                // The new container refused the file's packets: the same pass into its own container (it stays MP4,
                // with everything else done) rather than a failure every week.
                Err(e) if plan.ext != src.media_ext && stream_data_refused(&e.to_string()) => {
                    eprintln!("[files] {}: {} refused its video or audio; kept as {}", src.stem, plan.ext, src.media_ext);
                    pass(&Plan { ext: src.media_ext.clone(), ..plan.clone() })?
                }
                other => other?,
            };
            // Rest so that the average traffic (the file read once and written once) stays under the limit.
            let budget = f64::from(settings.files.max_mib_per_s.max(1)) * 1024.0 * 1024.0;
            let wait = Duration::from_secs_f64((2.0 * size as f64 / budget - started.elapsed().as_secs_f64()).max(2.0));
            background::update(ID, NAME, |j| {
                j.state = State::Resting;
                j.until = Some(later(wait));
            });
            rest(rx, wait);
            Ok(Some(ext))
        })();
        let at = jiff::Timestamp::now().to_string();
        match outcome {
            Ok(new_ext) => {
                in_a_row = 0;
                done += 1;
                // The key of the file as it is now (its size or name changed with the rewrite).
                let after = ConformSource { media_ext: new_ext.clone().unwrap_or_else(|| src.media_ext.clone()), ..src.clone() };
                let size =
                    fs::metadata(library.media_path(&after.channel_dir, &after.stem, &after.media_ext)).map(|m| m.len()).unwrap_or(size);
                let mut listing = listing.clone();
                listing.retain(|n| n != &format!("{}.{}", src.stem, src.media_ext));
                listing.push(format!("{}.{}", after.stem, after.media_ext));
                let key = inputs_key(&after, &target, d.embed_subtitles, d.embed_metadata, &listing, size);
                let changed_ext = new_ext.as_deref().filter(|e| *e != src.media_ext);
                if changed_ext.is_some() {
                    renamed += 1;
                    listings.remove(&src.channel_dir);
                }
                store.conform_done(&id, &key, &at, changed_ext).map_err(|e| e.to_string())?;
                // The rewritten file's details, into the index now (the old reading is of the file before).
                let rel = format!("{}/{}.{}", after.channel_dir, after.stem, after.media_ext);
                if let Err(e) = tubekeep_jobs::media_info(&store, &library.root, &id, &rel) {
                    eprintln!("[files] {}: file details not read: {e}", src.stem);
                }
                background::update(ID, NAME, |j| {
                    j.done = Some(done);
                    j.failed = failed;
                });
                // Jellyfin finds a renamed file at its next scan; ask for one now and then rather than per file.
                if renamed >= 50 {
                    crate::jellyfin::scan_after_downloads(library);
                    renamed = 0;
                }
            }
            Err(Fail::Stopping) => return Ok(()),
            Err(Fail::File(e)) => {
                let no_space = e.starts_with(NO_SPACE);
                let failures =
                    store.conform_failed(&id, &e, &retry_after(if no_space { 2 } else { row.failures + 1 })).map_err(|e| e.to_string())?;
                failed += 1;
                // A file whose packets ffmpeg refuses says nothing about the setup: no pause for those.
                if !stream_data_refused(&e) {
                    in_a_row += 1;
                }
                eprintln!("[files] {}: {e} (failure {failures}; tried again later)", src.stem);
                background::update(ID, NAME, |j| {
                    j.last_error = Some(format!("{}: {e}", src.stem));
                    j.failed = failed;
                });
                if no_space || in_a_row >= 3 {
                    let pause = Duration::from_secs(if no_space { 6 * 3600 } else { 3600 });
                    tubekeep_core::problems::report(
                        "files",
                        if no_space {
                            "file updates paused: the disk is too full for a copy".to_owned()
                        } else {
                            "file updates paused after 3 failures in a row".to_owned()
                        },
                        vec![format!("{}: {e}", src.stem), "They go on by themselves later.".into()],
                    );
                    background::update(ID, NAME, |j| {
                        j.state = State::Paused;
                        j.until = Some(later(pause));
                        j.detail = "Paused after failures; goes on by itself.".into();
                    });
                    if !rest(rx, pause) {
                        return Ok(());
                    }
                    in_a_row = 0;
                }
            }
        }
    }
    if renamed > 0 {
        crate::jellyfin::scan_after_downloads(library);
    }
    background::update(ID, NAME, |j| {
        j.state = State::Idle;
        j.done = Some(done);
        j.failed = failed;
        j.until = None;
        j.detail = idle_detail(failed, linked);
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_disks_pressure_is_the_full_line_over_a_minute() {
        let t = "some avg10=93.47 avg60=88.35 avg300=83.69 total=102\nfull avg10=45.20 avg60=43.43 avg300=36.62 total=44\n";
        assert_eq!(disk_pressure(t), Some(43.43));
        assert_eq!(disk_pressure(""), None);
    }

    #[test]
    fn idle_words() {
        assert_eq!(idle_detail(0, 0), "Every file is up to date.");
        assert_eq!(idle_detail(2, 0), "Every file is up to date but 2 that wait for a retry.");
        assert!(idle_detail(0, 3489).starts_with("Every file is up to date but 3489 that share their data"));
        assert!(idle_detail(1, 5).contains("retry, and 5 that share"));
    }

    #[test]
    fn segments_become_titled_spans_and_only_skipped_ones_go_in_the_edl() {
        let s = spans(Some(
            r#"[{"category":"sponsor","start_s":1.0,"end_s":5.0},{"category":"filler","start_s":6.0,"end_s":9.0},
                {"category":"poi_highlight","start_s":3.0,"end_s":3.0},{"category":"new_thing","start_s":1.0,"end_s":2.0}]"#,
        ));
        assert_eq!(s.len(), 2);
        assert_eq!((s[0].title.as_str(), s[0].edl_action), ("[SponsorBlock]: Sponsor", Some(3)));
        assert_eq!((s[1].title.as_str(), s[1].edl_action), ("[SponsorBlock]: Filler", None));
        assert!(spans(None).is_empty() && spans(Some("not json")).is_empty());
    }

    #[test]
    fn mp4_becomes_mkv_only_when_the_settings_say_mkv() {
        assert_eq!(target_ext("mp4", tubekeep_core::Container::Mkv), "mkv");
        assert_eq!(target_ext("mp4", tubekeep_core::Container::Mp4), "mp4");
        assert_eq!(target_ext("mkv", tubekeep_core::Container::Mp4), "mkv", "never MKV to MP4");
        assert_eq!(target_ext("webm", tubekeep_core::Container::Mkv), "webm");
    }

    #[test]
    fn retries_back_off_to_a_week() {
        let h = |n| (retry_after(n).parse::<jiff::Timestamp>().expect("ts").as_second() - jiff::Timestamp::now().as_second() + 60) / 3600;
        assert_eq!([h(1), h(2), h(3), h(9)], [1, 4, 16, 168]);
    }
}
