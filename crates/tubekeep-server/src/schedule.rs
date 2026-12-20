//! The scheduler: once a minute it looks at the clock and the library's `schedule` settings, and hands the
//! runner a subscription scan, a refresh of what is due, or makes the daily index backup. TA runs these as cron
//! entries in Celery beat (`update_subscribed`, `check_reindex`, `run_backup`); here they are three settings.
//!
//! When something last ran is kept in the index (`meta`), so a restart neither repeats today's refresh nor
//! forgets a scan; a task the runner refuses (YouTube's back-off) is simply asked again a minute later.

use crate::App;
use crate::worker::Task;
use std::path::{Path, PathBuf};
use std::sync::Weak;
use std::time::Duration;
use tubekeep_core::Settings;
use tubekeep_files::Library;
use tubekeep_store::Store;

const SCAN_AT: &str = "schedule.scan_at";
const REFRESH_DAY: &str = "schedule.refresh_day";
const BACKUP_DAY: &str = "schedule.backup_day";

/// What is due at a moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Due {
    pub scan: bool,
    pub refresh: bool,
    pub backup: bool,
}

/// The clock as the scheduler reads it: unix seconds, the local date and hour.
#[derive(Debug, Clone)]
pub struct Now {
    pub unix: i64,
    pub day: String,
    pub hour: u8,
}

impl Now {
    pub fn read() -> Now {
        let z = jiff::Zoned::now();
        Now { unix: z.timestamp().as_second(), day: z.date().to_string(), hour: u8::try_from(z.hour()).unwrap_or(0) }
    }
}

/// The decision, from the settings, the clock and what ran last (`scan_at` unix, the other two dates).
pub fn due(s: &Settings, now: &Now, scan_at: Option<i64>, refresh_day: Option<&str>, backup_day: Option<&str>, active_subs: bool) -> Due {
    let every = i64::from(s.schedule.scan_every_hours) * 3600;
    let daily = |at: Option<u8>, last: Option<&str>| at.is_some_and(|h| now.hour >= h) && last != Some(now.day.as_str());
    Due {
        scan: every > 0 && active_subs && scan_at.is_none_or(|t| now.unix - t >= every),
        refresh: daily(s.schedule.refresh_at_hour, refresh_day),
        backup: s.backups.keep > 0 && daily(s.schedule.backup_at_hour, backup_day),
    }
}

/// When each scheduled task runs next, in unix seconds (`None`: off, or nothing to scan).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
pub struct Upcoming {
    pub scan_at: Option<i64>,
    pub refresh_at: Option<i64>,
    pub backup_at: Option<i64>,
}

/// The same rules as [`due`], read forward: what runs next and when. A task already due says "now" (the
/// scheduler looks once a minute).
pub fn upcoming(
    s: &Settings,
    now: &jiff::Zoned,
    scan_at: Option<i64>,
    refresh_day: Option<&str>,
    backup_day: Option<&str>,
    active_subs: bool,
) -> Upcoming {
    let unix = now.timestamp().as_second();
    let today = now.date();
    let at = |d: jiff::civil::Date, h: u8| {
        d.at(i8::try_from(h).unwrap_or(0), 0, 0, 0).to_zoned(now.time_zone().clone()).map(|z| z.timestamp().as_second()).ok()
    };
    let daily = |h: Option<u8>, last: Option<&str>| {
        let h = h?;
        if last == Some(today.to_string().as_str()) {
            at(today.tomorrow().ok()?, h)
        } else if u8::try_from(now.hour()).unwrap_or(0) >= h {
            Some(unix)
        } else {
            at(today, h)
        }
    };
    let every = i64::from(s.schedule.scan_every_hours) * 3600;
    Upcoming {
        scan_at: (every > 0 && active_subs).then(|| scan_at.map_or(unix, |t| (t + every).max(unix))),
        refresh_at: daily(s.schedule.refresh_at_hour, refresh_day),
        backup_at: if s.backups.keep > 0 { daily(s.schedule.backup_at_hour, backup_day) } else { None },
    }
}

/// [`upcoming`] from the stored last runs.
pub fn upcoming_now(store: &Store, settings: &Settings) -> Result<Upcoming, tubekeep_store::StoreError> {
    let scan_at = store.meta_get(SCAN_AT)?.and_then(|v| v.parse().ok());
    let active = store.sub_list()?.iter().any(|s| s.active);
    let (refresh_day, backup_day) = (store.meta_get(REFRESH_DAY)?, store.meta_get(BACKUP_DAY)?);
    Ok(upcoming(settings, &jiff::Zoned::now(), scan_at, refresh_day.as_deref(), backup_day.as_deref(), active))
}

pub fn start(app: Weak<App>, library: Library, db: PathBuf) -> Result<(), String> {
    let store = Store::open(&db).map_err(|e| format!("{}: {e}", db.display()))?;
    std::thread::Builder::new()
        .name("tubekeep-schedule".into())
        .spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(60));
                let Some(app) = app.upgrade() else { return };
                if let Err(e) = tick(&app, &store, &library, &db) {
                    tubekeep_core::problems::report("schedule", e.to_string(), vec![]);
                }
            }
        })
        .map(|_| ())
        .map_err(|e| format!("scheduler thread: {e}"))
}

fn tick(app: &App, store: &Store, library: &Library, db: &Path) -> Result<(), String> {
    let settings = library.load_settings().map_err(|e| e.to_string())?;
    let now = Now::read();
    let get = |k: &str| store.meta_get(k).map_err(|e| e.to_string());
    let scan_at = get(SCAN_AT)?.and_then(|v| v.parse().ok());
    let active = store.sub_list().map_err(|e| e.to_string())?.iter().any(|s| s.active);
    let d = due(&settings, &now, scan_at, get(REFRESH_DAY)?.as_deref(), get(BACKUP_DAY)?.as_deref(), active);
    let set = |k: &str, v: &str| store.meta_set(k, v).map_err(|e| e.to_string());
    if d.scan && app.worker.submit(Task::Scan(Vec::new())).is_ok() {
        eprintln!("[schedule] subscription scan");
        set(SCAN_AT, &now.unix.to_string())?;
    }
    if d.refresh && app.worker.submit(Task::Refresh(Vec::new())).is_ok() {
        eprintln!("[schedule] refresh of what is due");
        set(REFRESH_DAY, &now.day)?;
    }
    let jf_at = get(crate::jellyfin::AT)?.and_then(|v| v.parse().ok());
    if crate::jellyfin::due(&settings.jellyfin, now.unix, jf_at) {
        set(crate::jellyfin::AT, &now.unix.to_string())?;
        let (library, db) = (Library::new(&library.root), db.to_owned());
        // A thread of its own: a slow Jellyfin never holds up the scan and refresh decisions.
        if let Err(e) = std::thread::Builder::new().name("tubekeep-jellyfin".into()).spawn(move || {
            let _ = crate::jellyfin::run(&library, &db, false);
        }) {
            tubekeep_core::problems::report("schedule", format!("jellyfin thread: {e}"), vec![]);
        }
    }
    if d.backup {
        let dir = db.parent().unwrap_or(Path::new(".")).join("backups");
        match backup(store, &dir, &now.day, settings.backups.keep) {
            Ok(path) => eprintln!("[schedule] index backed up to {}", path.display()),
            Err(e) => tubekeep_core::problems::report("backup", format!("the index backup failed: {e}"), vec![]),
        }
        // Once a day either way: a failing disk is reported daily, not every minute.
        set(BACKUP_DAY, &now.day)?;
    }
    Ok(())
}

/// `<dir>/index-<day>.db` (made once per day), then the oldest copies beyond `keep` are removed.
pub fn backup(store: &Store, dir: &Path, day: &str, keep: u32) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join(format!("index-{day}.db"));
    if !path.exists() {
        store.backup_to(&path).map_err(|e| e.to_string())?;
    }
    let mut copies: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("index-") && n.ends_with(".db")))
        .collect();
    copies.sort();
    let extra = copies.len().saturating_sub(usize::try_from(keep).unwrap_or(usize::MAX));
    for old in copies.into_iter().take(extra) {
        if let Err(e) = std::fs::remove_file(&old) {
            tubekeep_core::problems::report("backup", format!("could not remove the old backup {}: {e}", old.display()), vec![]);
        }
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(unix: i64, day: &str, hour: u8) -> Now {
        Now { unix, day: day.into(), hour }
    }

    #[test]
    fn what_runs_next_and_when() {
        let s = Settings::default(); // scan every 8 h, refresh at 3, backup at 4
        let tz = jiff::tz::TimeZone::fixed(jiff::tz::offset(1)); // Madrid in winter
        let z = |t: &str| t.parse::<jiff::civil::DateTime>().expect("dt").to_zoned(tz.clone()).expect("zoned");
        let unix = |t: &str| z(t).timestamp().as_second();
        let now = z("2026-12-20T14:30:00");
        let u = upcoming(&s, &now, Some(unix("2026-12-20T10:00:00")), Some("2026-12-20"), None, true);
        assert_eq!(u.scan_at, Some(unix("2026-12-20T18:00:00")), "8 h after the last scan");
        assert_eq!(u.refresh_at, Some(unix("2026-12-21T03:00:00")), "today's refresh ran: tomorrow at 3");
        assert_eq!(u.backup_at, Some(now.timestamp().as_second()), "past 4 and not made today: now");
        let early = z("2026-12-20T01:00:00");
        let u = upcoming(&s, &early, None, Some("2026-12-19"), Some("2026-12-19"), false);
        assert_eq!((u.scan_at, u.refresh_at), (None, Some(unix("2026-12-20T03:00:00"))), "no subscriptions: no scan");
    }

    #[test]
    fn what_is_due_when() {
        let s = Settings::default(); // scan every 8 h, refresh at 3, backup at 4
        let d = due(&s, &at(100_000, "2026-12-18", 2), None, None, None, true);
        assert_eq!(d, Due { scan: true, refresh: false, backup: false }, "never scanned: now; 2 o'clock: nothing daily yet");
        let d = due(&s, &at(100_000, "2026-12-18", 5), Some(100_000 - 3600), Some("2026-12-17"), Some("2026-12-18"), true);
        assert_eq!(d, Due { scan: false, refresh: true, backup: false }, "scanned an hour ago; refresh not yet today; backup done");
        assert!(due(&s, &at(100_000, "2026-12-18", 5), Some(100_000 - 8 * 3600), None, None, true).scan, "8 hours later");
        assert!(!due(&s, &at(100_000, "2026-12-18", 5), None, None, None, false).scan, "nothing to scan");
        let mut off = Settings::default();
        off.schedule.scan_every_hours = 0;
        off.schedule.refresh_at_hour = None;
        off.backups.keep = 0;
        assert_eq!(due(&off, &at(100_000, "2026-12-18", 23), None, None, None, true), Due::default(), "all off");
    }

    #[test]
    fn backups_are_daily_and_pruned() {
        let dir = tempfile::tempdir().expect("dir");
        let store = Store::open(&dir.path().join("index.db")).expect("open");
        let backups = dir.path().join("backups");
        for day in ["2026-12-15", "2026-12-16", "2026-12-17", "2026-12-18"] {
            backup(&store, &backups, day, 2).expect("backup");
        }
        backup(&store, &backups, "2026-12-18", 2).expect("same day again is fine");
        let mut left: Vec<String> =
            std::fs::read_dir(&backups).expect("dir").map(|e| e.expect("e").file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, ["index-2026-12-17.db", "index-2026-12-18.db"]);
    }
}
