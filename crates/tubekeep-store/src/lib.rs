//! The index: SQLite (WAL) + FTS5. It holds nothing the files do not (docs/LAYOUT.md); [`Store::rebuild`]
//! recreates it from [`tubekeep_files::Library::scan`] at any time.
//!
//! Schema changes go through [`MIGRATIONS`] (one entry per `user_version`), never through ad-hoc ALTERs.

use rusqlite::{Connection, OptionalExtension, params};
use std::path::Path;
use tubekeep_core::{Availability, ChannelId, Keep, VideoId, VideoKind};
use tubekeep_files::Entry;

mod browse;
mod community;
mod conform;
mod export;
mod forget;
mod jellyfin;
mod library_stats;
mod media;
mod missing;
mod playlists;
mod queue;
mod refresh;
mod shares;
mod subs;
mod transcripts;
mod user;
mod users;
pub use browse::{ChannelRow, Page, Sort, Stats, Suggestions, VideoDetail, VideoFilter};
pub use community::StoredVotes;
pub use conform::{ConformRow, ConformSource};
pub use export::{Imported, StateFileError};
pub use jellyfin::SyncState;
pub use library_stats::{BigFile, ChannelShare, LangShare, LibraryStats, Share};
pub use media::{MediaInfoRow, MediaSummary};
pub use missing::{Lane, Missing, MissingTotals, Turn};
pub use playlists::{PlaylistItem, PlaylistRow};
pub use queue::{Added, QueueItem, Waiting};
pub use refresh::{RefreshCandidate, Suspect};
pub use shares::ShareLink;
pub use subs::{SubKind, Subscription, partial_path};
pub use transcripts::{CueFilter, CueHit, TranscriptTrack};
pub use user::UserVideo;
pub use users::{Account, ApiToken, TokenOwner, TokenScope};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("database: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("no video {0} in the index")]
    NoSuchVideo(String),
    #[error("database holds an invalid value in {column}: {value:?}")]
    Corrupt { column: &'static str, value: String },
    #[error("{0}")]
    Io(String),
}

/// Ordered schema steps; the database's `user_version` says how many have run.
const MIGRATIONS: &[&str] = &[
    // 1: channels, videos, subtitles, full-text search.
    "CREATE TABLE channels (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        handle TEXT,
        dir TEXT NOT NULL
    ) STRICT;
    CREATE TABLE videos (
        id TEXT PRIMARY KEY,
        channel_id TEXT NOT NULL REFERENCES channels(id),
        title TEXT NOT NULL,
        description TEXT NOT NULL,
        upload_date TEXT,
        duration_s INTEGER,
        kind TEXT NOT NULL,
        availability TEXT NOT NULL,
        language TEXT,
        tags TEXT NOT NULL,
        stem TEXT NOT NULL,
        media_ext TEXT,
        has_comments INTEGER NOT NULL,
        has_live_chat INTEGER NOT NULL,
        keep TEXT NOT NULL,
        added_at TEXT NOT NULL
    ) STRICT;
    CREATE INDEX videos_by_channel ON videos(channel_id, upload_date);
    CREATE TABLE subtitles (
        video_id TEXT NOT NULL REFERENCES videos(id) ON DELETE CASCADE,
        lang TEXT NOT NULL,
        auto INTEGER NOT NULL,
        original_ext TEXT NOT NULL,
        converted INTEGER NOT NULL,
        PRIMARY KEY (video_id, lang, auto)
    ) STRICT;
    CREATE VIRTUAL TABLE video_fts USING fts5(
        id UNINDEXED, title, description, channel, tags,
        tokenize = 'unicode61 remove_diacritics 2'
    );",
    // 2: state that is NOT YouTube's — per-user watching, the download queue, SponsorBlock segments.
    // Deliberately no foreign keys to `videos`: `rebuild` empties the index tables, and this state must survive it.
    "CREATE TABLE user_video (
        user TEXT NOT NULL,
        video_id TEXT NOT NULL,
        position_s REAL NOT NULL DEFAULT 0,
        watched_at TEXT,
        updated_at TEXT NOT NULL,
        PRIMARY KEY (user, video_id)
    ) STRICT;
    CREATE INDEX user_video_recent ON user_video(user, updated_at);
    CREATE TABLE queue (
        video_id TEXT PRIMARY KEY,
        title TEXT NOT NULL DEFAULT '',
        channel_name TEXT NOT NULL DEFAULT '',
        state TEXT NOT NULL,
        message TEXT,
        keep TEXT NOT NULL,
        added_at TEXT NOT NULL,
        added_by TEXT
    ) STRICT;
    CREATE TABLE sponsorblock (
        video_id TEXT PRIMARY KEY,
        fetched_at TEXT NOT NULL,
        segments TEXT NOT NULL
    ) STRICT;",
    // 3: the download runner's retry bookkeeping, and Return YouTube Dislike votes.
    // `retry_at` is unix seconds (an integer compares correctly; RFC 3339 text with optional fractions does not).
    // `message` now also holds the last error of a pending item that is waiting for its retry.
    "ALTER TABLE queue ADD COLUMN attempts INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE queue ADD COLUMN retry_at INTEGER;
    CREATE TABLE votes (
        video_id TEXT PRIMARY KEY,
        fetched_at TEXT NOT NULL,
        likes INTEGER NOT NULL,
        dislikes INTEGER NOT NULL,
        rating REAL NOT NULL
    ) STRICT;",
    // 4: refresh. `history` mirrors the `<stem>.history.jsonl` files (index data: emptied and refilled by
    // `rebuild`); `videos.availability` is now the effective one (newest history line wins over info.json)
    // and `availability_since` the date of that change. `refresh` is the schedule's own bookkeeping: the
    // last check (unix seconds) and an unconfirmed "gone" verdict waiting for its second look. Like the queue
    // it has no foreign key and survives `rebuild`; losing it only makes a few videos due early.
    "ALTER TABLE videos ADD COLUMN availability_since TEXT;
    CREATE TABLE history (
        video_id TEXT NOT NULL REFERENCES videos(id) ON DELETE CASCADE,
        at TEXT NOT NULL,
        line TEXT NOT NULL,
        PRIMARY KEY (video_id, at)
    ) STRICT;
    CREATE TABLE refresh (
        video_id TEXT PRIMARY KEY,
        checked_at INTEGER,
        suspect TEXT,
        suspect_since INTEGER
    ) STRICT;",
    // 5: the built-in login (`--auth login`). Accounts are not YouTube data: no foreign keys, they survive
    // `rebuild`. Passwords are argon2 PHC strings; sessions are stored as the SHA-256 of the cookie's token, so
    // a copy of the database lets nobody sign in. Times are unix seconds.
    "CREATE TABLE users (
        name TEXT PRIMARY KEY,
        password TEXT NOT NULL,
        admin INTEGER NOT NULL,
        created_at TEXT NOT NULL
    ) STRICT;
    CREATE TABLE sessions (
        token_sha256 TEXT PRIMARY KEY,
        user TEXT NOT NULL REFERENCES users(name) ON DELETE CASCADE ON UPDATE CASCADE,
        created_at INTEGER NOT NULL,
        expires_at INTEGER NOT NULL
    ) STRICT;
    CREATE INDEX sessions_by_user ON sessions(user);",
    // 6: API tokens (the browser extension, scripts), in both auth modes. No foreign key to `users`: in proxy
    // mode the accounts live in the proxy. Stored as the SHA-256 of the token, like sessions. Unix seconds.
    // AUTOINCREMENT: a revoked token's id is never handed out again, so "#3 revoked" stays unambiguous.
    "CREATE TABLE api_tokens (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        token_sha256 TEXT NOT NULL UNIQUE,
        user TEXT NOT NULL,
        label TEXT NOT NULL,
        created_at INTEGER NOT NULL,
        last_used_at INTEGER
    ) STRICT;
    CREATE INDEX api_tokens_by_user ON api_tokens(user);",
    // 7: what a token may do (`TokenScope`): `full` (everything its owner may), `queue` (add to the queue and
    // read it: a plugin that only sends links). Tokens made before keep `full`.
    "ALTER TABLE api_tokens ADD COLUMN scope TEXT NOT NULL DEFAULT 'full';",
    // 8: subscriptions and the scheduler's bookkeeping. Not YouTube's data and in no sidecar:
    // no foreign keys, they survive `rebuild`, and the state export carries the subscriptions. `limits` is the
    // subscription's own sizes as JSON (`tubekeep_core::Limits`); `scanned_at` is unix seconds.
    "CREATE TABLE subscriptions (
        id TEXT PRIMARY KEY,
        kind TEXT NOT NULL,
        name TEXT NOT NULL,
        keep TEXT NOT NULL,
        limits TEXT NOT NULL DEFAULT '{}',
        active INTEGER NOT NULL DEFAULT 1,
        added_at TEXT NOT NULL,
        added_by TEXT,
        scanned_at INTEGER,
        last_added INTEGER NOT NULL DEFAULT 0,
        last_error TEXT
    ) STRICT;
    CREATE TABLE meta (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL
    ) STRICT;",
    // 9: each user's Watch later list. Like user_video: not YouTube's, survives `rebuild`, in the state export.
    "CREATE TABLE later (
        user TEXT NOT NULL,
        video_id TEXT NOT NULL,
        added_at TEXT NOT NULL,
        PRIMARY KEY (user, video_id)
    ) STRICT;
    CREATE INDEX later_recent ON later(user, added_at);",
    // 10: playlists. `youtube` ones are an index of `.tubekeep/playlists/<id>.json` (rebuilt from the files);
    // `user` ones are the owner's own (no file: kept by `rebuild` and carried by the state export). Items keep
    // the listed title so entries the archive does not hold still show.
    "CREATE TABLE playlists (
        id TEXT PRIMARY KEY,
        kind TEXT NOT NULL,
        owner TEXT,
        title TEXT NOT NULL,
        description TEXT NOT NULL DEFAULT '',
        channel_id TEXT,
        channel_name TEXT,
        updated_at TEXT NOT NULL
    ) STRICT;
    CREATE INDEX playlists_by_owner ON playlists(owner);
    CREATE TABLE playlist_items (
        playlist_id TEXT NOT NULL,
        pos INTEGER NOT NULL,
        video_id TEXT NOT NULL,
        title TEXT NOT NULL DEFAULT '',
        channel_name TEXT,
        PRIMARY KEY (playlist_id, pos)
    ) STRICT;
    CREATE INDEX playlist_items_by_video ON playlist_items(video_id);",
    // 11: a queue item may be audio only (the best audio stream, no video).
    "ALTER TABLE queue ADD COLUMN audio_only INTEGER NOT NULL DEFAULT 0;",
    // 12: the Jellyfin sync's last agreed state, per tubekeep user, Jellyfin user and video.
    "CREATE TABLE jellyfin_sync (
        user TEXT NOT NULL,
        jf_user TEXT NOT NULL,
        video_id TEXT NOT NULL,
        watched INTEGER NOT NULL,
        position_s REAL NOT NULL,
        PRIMARY KEY (user, jf_user, video_id)
    ) STRICT;",
    // 13: the transcript index (`full:` search): every subtitle line, and which file each track was read from.
    "CREATE VIRTUAL TABLE cue_fts USING fts5(
        text, video_id UNINDEXED, label UNINDEXED, lang UNINDEXED, auto UNINDEXED, start_ms UNINDEXED,
        tokenize = 'unicode61 remove_diacritics 2'
    );
    CREATE TABLE cue_files (
        video_id TEXT NOT NULL,
        label TEXT NOT NULL,
        size INTEGER NOT NULL,
        mtime INTEGER NOT NULL,
        lines INTEGER NOT NULL,
        first_row INTEGER NOT NULL,
        last_row INTEGER NOT NULL,
        PRIMARY KEY (video_id, label)
    ) STRICT;",
    // 14: an agreed state belongs to the Jellyfin item it was agreed with: when the library moves (new paths,
    // new items, their played state gone) an old agreement must not read as "Jellyfin unwatched it". Rows from
    // before carry '' = no known item = no agreement (the first-run rule: watched on either side stays watched).
    "ALTER TABLE jellyfin_sync ADD COLUMN jf_item TEXT NOT NULL DEFAULT '';",
    // 15: a subscription follows what comes out from now on. Its first scan only notes what the channel already
    // has (`sub_seen`); `backfill` asks the next scan to queue everything once (the channel page's "download
    // older videos"). A queued item remembers the subscription that brought it, so unsubscribing drops it.
    "CREATE TABLE sub_seen (
        sub_id TEXT NOT NULL,
        video_id TEXT NOT NULL,
        PRIMARY KEY (sub_id, video_id)
    ) STRICT, WITHOUT ROWID;
    ALTER TABLE subscriptions ADD COLUMN backfill INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE queue ADD COLUMN subscription TEXT;",
    // 16: the transcript index moved to its own file ([`TRANSCRIPT_MIGRATIONS`]): it is most of the bytes, is
    // rebuilt from the `.vtt` files at any time, and has no place in the nightly copies. The space is given back
    // once after this step ([`Store::init`]).
    "DROP TABLE IF EXISTS cue_fts; DROP TABLE IF EXISTS cue_files;",
    // 17: the media files brought in line with the settings and SponsorBlock (the background job): what each was
    // last brought in line with (`inputs`, a key of everything that decides it), and the last failure, retried
    // after `retry_after`.
    "CREATE TABLE file_conform (
        video_id TEXT PRIMARY KEY,
        inputs TEXT,
        done_at TEXT,
        error TEXT,
        failures INTEGER NOT NULL DEFAULT 0,
        retry_after TEXT
    ) STRICT, WITHOUT ROWID;",
    // 18: what each media file holds (ffprobe, the watch page's File panel), kept so a visit does not run ffprobe;
    // `rel` and `size_bytes` say which file it was read from, so a rewritten or replaced file is read again. The
    // main fields have columns for library-wide questions (how much is AV1, what is over 1080p); `info` is all of it.
    "CREATE TABLE media_info (
        video_id TEXT PRIMARY KEY,
        rel TEXT NOT NULL,
        size_bytes INTEGER NOT NULL,
        container TEXT NOT NULL,
        vcodec TEXT,
        height INTEGER,
        acodec TEXT,
        info TEXT NOT NULL,
        read_at TEXT NOT NULL
    ) STRICT, WITHOUT ROWID;",
    // 19: what a video still lacks of what the settings want: subtitle tracks YouTube refused (HTTP 429) or that
    // wait on purpose (machine-translated captions come after the download), and comments that could not be read.
    // The refresh's "missing" group takes them a few a night; the row goes when nothing is missing any more.
    // `tracks` are stored labels (`es`, `fr.auto`), comma-separated; `since` is unix seconds.
    "CREATE TABLE wanted_missing (
        video_id TEXT PRIMARY KEY,
        tracks TEXT NOT NULL,
        comments INTEGER NOT NULL,
        since INTEGER NOT NULL
    ) STRICT, WITHOUT ROWID;",
    // 20: videos someone asked to be looked at again (the watch page's and the library's "Refresh" button): the
    // next refresh takes them first, within its usual pacing, and the row goes once it has. `at` is unix seconds.
    "CREATE TABLE refresh_asked (
        video_id TEXT PRIMARY KEY,
        at INTEGER NOT NULL
    ) STRICT, WITHOUT ROWID;",
    // 21: the missing group's slow lane (missing.rs `Lane`): old videos that never had a track the settings want.
    "ALTER TABLE wanted_missing ADD COLUMN slow INTEGER NOT NULL DEFAULT 0;",
    // 22: a queued download that only replaces a kept video's media file, at most this high (queue.rs).
    "ALTER TABLE queue ADD COLUMN replace_height INTEGER;",
    // 23: share links for the public pages (shares.rs). Not tied to `videos`: a link outlives a rebuild.
    "CREATE TABLE share_links (
        token TEXT PRIMARY KEY,
        kind TEXT NOT NULL,
        target TEXT NOT NULL,
        label TEXT NOT NULL,
        created_by TEXT NOT NULL,
        created_at INTEGER NOT NULL,
        expires_at INTEGER,
        views INTEGER NOT NULL DEFAULT 0
    ) STRICT, WITHOUT ROWID;",
    // 24: lists and numbers without reading whole rows. A video's row holds its description and a file's row all of
    // ffprobe's answer, so sorting or adding up over them read the entire index. `*_facts` hold only the columns the
    // counts and the Statistics page use (library_stats.rs names them: the planner prefers the primary key).
    "CREATE INDEX videos_by_date ON videos(upload_date DESC, id);
    CREATE INDEX videos_by_added ON videos(added_at DESC, id);
    CREATE INDEX videos_facts ON videos(id, upload_date, duration_s, kind, availability, channel_id, media_ext, has_comments,
        has_live_chat);
    CREATE INDEX media_info_facts ON media_info(video_id, size_bytes, container, vcodec, height, acodec);",
    // 25: search without reading the stored text. `video_rows` gives each video the number its words are filed under
    // (`videos`' own rowids change on every update and VACUUM), so a match is found, counted, replaced and deleted by
    // number. `prefix`: the first letters of a word, as typed, are looked up instead of gathered from every word.
    "CREATE TABLE video_rows (n INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE) STRICT;
    INSERT INTO video_rows (id) SELECT id FROM videos ORDER BY id;
    ALTER TABLE video_fts RENAME TO video_fts_old;
    CREATE VIRTUAL TABLE video_fts USING fts5(
        id UNINDEXED, title, description, channel, tags,
        tokenize = 'unicode61 remove_diacritics 2', prefix = '2 3'
    );
    INSERT INTO video_fts (rowid, id, title, description, channel, tags)
        SELECT r.n, f.id, f.title, f.description, f.channel, f.tags FROM video_fts_old f JOIN video_rows r ON r.id = f.id;
    DROP TABLE video_fts_old;",
];

/// The transcript index's schema steps, in its own file (attached as `tr`, [`transcripts_path`]). One row per
/// track, so a line carries only its words, its track and its time (the old per-line video id, label,
/// language and kind made up much of a 1.9 GB index).
const TRANSCRIPT_MIGRATIONS: &[&str] = &[
    // 1: the tracks read, and every line of them (a track's lines are one rowid range: deleted by range).
    "CREATE TABLE tr.tracks (
        id INTEGER PRIMARY KEY,
        video_id TEXT NOT NULL,
        label TEXT NOT NULL,
        lang TEXT NOT NULL,
        auto INTEGER NOT NULL,
        size INTEGER NOT NULL,
        mtime INTEGER NOT NULL,
        lines INTEGER NOT NULL,
        first_row INTEGER NOT NULL,
        last_row INTEGER NOT NULL,
        UNIQUE (video_id, label)
    ) STRICT;
    CREATE VIRTUAL TABLE tr.cues USING fts5(
        text, track UNINDEXED, start_ms UNINDEXED,
        tokenize = 'unicode61 remove_diacritics 2'
    );",
    // 2: from a line's number to its track.
    "CREATE INDEX tr.tracks_by_row ON tracks(first_row, id);",
];

/// Where the transcript index of the database at `db` lives: `index.db` → `index.transcripts.db`.
pub fn transcripts_path(db: &Path) -> std::path::PathBuf {
    db.with_extension("transcripts.db")
}

/// Free space worth giving back after a migration dropped a big table: at least this much, and most of the file.
const COMPACT_AT_BYTES: i64 = 64 << 20;

/// Runs the steps of `steps` that `schema` has not run yet (its `user_version` counts them). `true` when any ran.
/// Puts `schema` in WAL mode, once per file. The switch takes a lock that SQLite does not wait for (no busy
/// handler there): connections that open a new file together are refused at once, so it is tried again for a
/// while; a file already in WAL mode needs nothing.
fn wal(db: &Connection, schema: &str) -> Result<(), StoreError> {
    let started = std::time::Instant::now();
    loop {
        let mode: String = db.pragma_query_value(Some(schema), "journal_mode", |r| r.get(0))?;
        if mode.eq_ignore_ascii_case("wal") {
            return Ok(());
        }
        match db.pragma_update(Some(schema), "journal_mode", "WAL") {
            Err(rusqlite::Error::SqliteFailure(e, _))
                if e.code == rusqlite::ErrorCode::DatabaseBusy && started.elapsed() < std::time::Duration::from_secs(30) =>
            {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            r => return r.map_err(StoreError::from),
        }
    }
}

fn migrate(db: &Connection, schema: &str, steps: &[&str]) -> Result<bool, StoreError> {
    let version: i64 = db.pragma_query_value(Some(schema), "user_version", |r| r.get(0))?;
    let todo = usize::try_from(version).unwrap_or(0);
    for (i, step) in (0_i64..).zip(steps).skip(todo) {
        // Under the write lock, the version read again: the server opens several connections at once, and
        // another one may have run this step while this one waited.
        let tx = rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
        let now: i64 = tx.pragma_query_value(Some(schema), "user_version", |r| r.get(0))?;
        if now <= i {
            tx.execute_batch(step)?;
            tx.pragma_update(Some(schema), "user_version", i + 1)?;
        }
        tx.commit()?;
    }
    Ok(todo < steps.len())
}

/// Gives the free pages back to the disk when a migration left most of the file free (VACUUM rewrites only what
/// is live, so after a big table was dropped it is quick).
fn compact(db: &Connection, at_bytes: i64) -> Result<(), StoreError> {
    let page: i64 = db.pragma_query_value(None, "page_size", |r| r.get(0))?;
    let (free, all): (i64, i64) =
        (db.pragma_query_value(None, "freelist_count", |r| r.get(0))?, db.pragma_query_value(None, "page_count", |r| r.get(0))?);
    if free * page >= at_bytes && free * 2 > all {
        eprintln!("[index] giving back {} MB a migration freed", (free * page) >> 20);
        db.execute_batch("VACUUM")?;
    }
    Ok(())
}

/// One row of a listing or a search hit.
#[derive(Debug, Clone, PartialEq)]
pub struct VideoRow {
    pub id: VideoId,
    pub title: String,
    pub channel_id: ChannelId,
    pub channel_name: String,
    pub upload_date: Option<String>,
    pub duration_s: Option<u64>,
    pub kind: VideoKind,
    pub availability: Availability,
    pub keep: Keep,
    /// Path of the media file relative to the library root, when it is present.
    pub media: Option<String>,
    /// What that file holds, once it has been read (`media_info`).
    pub file: Option<FileSummary>,
}

/// A media file in three words, for listings: how big, how tall, which codec.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSummary {
    pub bytes: u64,
    pub height: Option<u32>,
    pub vcodec: Option<String>,
}

pub struct Store {
    db: Connection,
}

impl StoreError {
    /// Another connection held the database past the busy timeout: worth trying again later.
    pub fn is_busy(&self) -> bool {
        matches!(self, StoreError::Sql(rusqlite::Error::SqliteFailure(e, _))
            if matches!(e.code, rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked))
    }
}

impl Store {
    /// A write transaction that takes the write lock at BEGIN (IMMEDIATE). A deferred one that reads first and
    /// writes later fails at once with "database is locked" when another connection wrote in between, whatever
    /// the busy timeout; this one waits for the lock instead (the server has several connections).
    pub(crate) fn write_tx(&self) -> Result<rusqlite::Transaction<'_>, rusqlite::Error> {
        rusqlite::Transaction::new_unchecked(&self.db, rusqlite::TransactionBehavior::Immediate)
    }

    /// Opens the index at `path` with its transcript index beside it ([`transcripts_path`]).
    pub fn open(path: &Path) -> Result<Store, StoreError> {
        Self::init(Connection::open(path)?, &transcripts_path(path).to_string_lossy())
    }

    pub fn open_in_memory() -> Result<Store, StoreError> {
        Self::init(Connection::open_in_memory()?, ":memory:")
    }

    fn init(mut db: Connection, transcripts: &str) -> Result<Store, StoreError> {
        // Several connections share the file (the server's few, the worker's, the transcript index's). A deferred
        // transaction that reads first and writes later fails at once with "database is locked" when another
        // connection wrote in between, busy timeout or not; taking the write lock at BEGIN waits instead.
        db.set_transaction_behavior(rusqlite::TransactionBehavior::Immediate);
        // Long enough to outwait the transcript index's writes and a checkpoint on a busy spinning disk (a backup
        // reading the same disk): 5 s was not, and pages answered "database is locked". Set first: switching a
        // new file to WAL takes a lock too, and connections opened together wait for each other there.
        db.busy_timeout(std::time::Duration::from_secs(30))?;
        wal(&db, "main")?;
        db.pragma_update(None, "foreign_keys", "ON")?;
        if migrate(&db, "main", MIGRATIONS)? {
            compact(&db, COMPACT_AT_BYTES)?;
        }
        db.execute("ATTACH DATABASE ?1 AS tr", [transcripts])?;
        wal(&db, "tr")?;
        migrate(&db, "tr", TRANSCRIPT_MIGRATIONS)?;
        Ok(Store { db })
    }

    pub fn contains(&self, id: &VideoId) -> Result<bool, StoreError> {
        Ok(self.db.query_row("SELECT 1 FROM videos WHERE id = ?1", [id.as_str()], |_| Ok(())).optional()?.is_some())
    }

    /// Inserts or replaces one video (and its channel, subtitles and search text), atomically.
    pub fn upsert(&self, e: &Entry) -> Result<(), StoreError> {
        let tx = self.write_tx()?;
        upsert_in(&tx, e)?;
        tx.commit()?;
        Ok(())
    }

    /// Replaces the whole index with `entries` (from a library scan), in one transaction.
    pub fn rebuild(&self, entries: &[Entry]) -> Result<(), StoreError> {
        let tx = self.write_tx()?;
        tx.execute_batch("DELETE FROM video_fts; DELETE FROM video_rows; DELETE FROM history; DELETE FROM subtitles; DELETE FROM videos; DELETE FROM channels;")?;
        for e in entries {
            upsert_in(&tx, e)?;
        }
        // Readings and gaps of videos the library no longer has (the rest stay: they are of the same files).
        tx.execute_batch(
            "DELETE FROM media_info WHERE video_id NOT IN (SELECT id FROM videos);
             DELETE FROM wanted_missing WHERE video_id NOT IN (SELECT id FROM videos);
             DELETE FROM refresh_asked WHERE video_id NOT IN (SELECT id FROM videos);",
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Every video, newest upload first.
    pub fn list(&self) -> Result<Vec<VideoRow>, StoreError> {
        self.rows(&format!("{ROW_SELECT} ORDER BY v.upload_date DESC, v.id"), [])
    }

    /// Full-text search over title, description, channel and tags. Each word of `query` is matched
    /// literally (FTS5 operators in user input are neutralised), all words must match, best match first.
    pub fn search(&self, query: &str) -> Result<Vec<VideoRow>, StoreError> {
        let terms: Vec<String> = query.split_whitespace().map(str::to_owned).collect();
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        Ok(self.find_videos(&VideoFilter { terms, ..VideoFilter::default() }, 0, usize::MAX >> 1)?.items)
    }

    /// A deterministic text dump of every table, for "the rebuilt index equals the original" checks.
    pub fn snapshot(&self) -> Result<Vec<String>, StoreError> {
        let mut out = Vec::new();
        for (table, order) in
            [("channels", "id"), ("videos", "id"), ("subtitles", "video_id, lang, auto"), ("history", "video_id, at"), ("video_fts", "id")]
        {
            let mut st = self.db.prepare(&format!("SELECT * FROM {table} ORDER BY {order}"))?;
            let n = st.column_count();
            let rows = st.query_map([], |r| {
                (0..n)
                    .map(|i| r.get_ref(i).map(|v| format!("{v:?}")))
                    .collect::<Result<Vec<_>, _>>()
                    .map(|cols| format!("{table}: {}", cols.join(" | ")))
            })?;
            for row in rows {
                out.push(row?);
            }
        }
        Ok(out)
    }

    pub(crate) fn rows<P: rusqlite::Params>(&self, sql: &str, p: P) -> Result<Vec<VideoRow>, StoreError> {
        let mut st = self.db.prepare(sql)?;
        let raw = st.query_map(p, |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<i64>>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, Option<String>>(8)?,
                r.get::<_, String>(9)?,
            ))
        })?;
        raw.map(|row| {
            let (id, title, channel_name, upload_date, dur, kind, avail, keep, media, channel_id) = row?;
            Ok(VideoRow {
                id: id.parse().map_err(|_| StoreError::Corrupt { column: "videos.id", value: id.clone() })?,
                channel_id: channel_id
                    .parse()
                    .map_err(|_| StoreError::Corrupt { column: "videos.channel_id", value: channel_id.clone() })?,
                kind: VideoKind::parse(&kind).ok_or(StoreError::Corrupt { column: "videos.kind", value: kind })?,
                availability: Availability::parse(&avail).ok_or(StoreError::Corrupt { column: "videos.availability", value: avail })?,
                keep: keep.parse().map_err(|_| StoreError::Corrupt { column: "videos.keep", value: keep })?,
                duration_s: dur.and_then(|d| u64::try_from(d).ok()),
                title,
                channel_name,
                upload_date,
                media,
                file: None,
            })
        })
        .map(|row: Result<VideoRow, StoreError>| {
            let mut row = row?;
            if row.media.is_some() {
                row.file = self.file_summary(&row.id)?;
            }
            Ok(row)
        })
        .collect()
    }

    /// Asked for each row of a page after the page is chosen: a join would read it for every row that is sorted.
    fn file_summary(&self, id: &VideoId) -> Result<Option<FileSummary>, StoreError> {
        Ok(self
            .db
            .prepare_cached("SELECT size_bytes, height, vcodec FROM media_info WHERE video_id = ?1")?
            .query_row([id.as_str()], |r| {
                Ok(FileSummary { bytes: r.get::<_, i64>(0)?.max(0) as u64, height: r.get(1)?, vcodec: r.get(2)? })
            })
            .optional()?)
    }
}

macro_rules! row_columns {
    () => {
        "SELECT v.id, v.title, c.name, v.upload_date, v.duration_s, v.kind, v.availability, v.keep,
    CASE WHEN v.media_ext IS NULL THEN NULL ELSE c.dir || '/' || v.stem || '.' || v.media_ext END, v.channel_id"
    };
}

/// The columns [`Store::rows`] reads, from `videos v` and `channels c`.
pub(crate) const ROW_COLUMNS: &str = row_columns!();
pub(crate) const ROW_SELECT: &str = concat!(row_columns!(), " FROM videos v JOIN channels c ON c.id = v.channel_id");

fn upsert_in(tx: &Connection, e: &Entry) -> Result<(), StoreError> {
    let i = &e.info;
    tx.execute(
        "INSERT INTO channels (id, name, handle, dir) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(id) DO UPDATE SET name = excluded.name, handle = excluded.handle, dir = excluded.dir",
        params![i.channel_id.as_str(), i.channel_name, i.channel_handle, e.channel_dir],
    )?;
    let tags = serde_json::to_string(&i.tags).unwrap_or_else(|_| "[]".into());
    tx.execute(
        "INSERT OR REPLACE INTO videos (id, channel_id, title, description, upload_date, duration_s, kind,
            availability, language, tags, stem, media_ext, has_comments, has_live_chat, keep, added_at,
            availability_since)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
        params![
            i.id.as_str(),
            i.channel_id.as_str(),
            i.title,
            i.description,
            i.upload_date,
            i.duration_seconds.and_then(|d| i64::try_from(d).ok()),
            i.kind.as_str(),
            e.availability().as_str(),
            i.language,
            tags,
            e.stem,
            e.media_ext,
            e.has_comments,
            e.has_live_chat,
            e.state.keep.to_code(),
            e.state.added_at,
            e.availability_change().map(|(at, _)| at),
        ],
    )?;
    tx.execute("DELETE FROM history WHERE video_id = ?1", [i.id.as_str()])?;
    for h in &e.history {
        tx.execute(
            "INSERT OR REPLACE INTO history (video_id, at, line) VALUES (?1, ?2, ?3)",
            params![i.id.as_str(), h.at, serde_json::to_string(h).unwrap_or_default()],
        )?;
    }
    tx.execute("DELETE FROM subtitles WHERE video_id = ?1", [i.id.as_str()])?;
    for s in &e.subtitles {
        tx.execute(
            "INSERT INTO subtitles (video_id, lang, auto, original_ext, converted) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![i.id.as_str(), s.lang, s.auto, s.original_ext, s.converted],
        )?;
    }
    tx.execute("INSERT INTO video_rows (id) VALUES (?1) ON CONFLICT(id) DO NOTHING", [i.id.as_str()])?;
    let n: i64 = tx.query_row("SELECT n FROM video_rows WHERE id = ?1", [i.id.as_str()], |r| r.get(0))?;
    tx.execute(
        "INSERT OR REPLACE INTO video_fts (rowid, id, title, description, channel, tags) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![n, i.id.as_str(), i.title, i.description, i.channel_name, i.tags.join(" ")],
    )?;
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use tubekeep_files::{SubtitleFile, UserState};
    use tubekeep_ytdlp::VideoInfo;

    pub(crate) fn entry(id: &str, title: &str, date: &str) -> Entry {
        let info = VideoInfo::from_json(&serde_json::json!({
            "id": id, "title": title, "description": "Ünder the sea, a \"quoted\" word",
            "channel": "jawed", "channel_id": "UC4QobU6STFB0P71PMvOGN5A", "upload_date": date,
            "duration": 19, "availability": "public", "tags": ["zoo", "elephants"]
        }))
        .expect("info");
        Entry {
            stem: format!("{title} [{id}]"),
            info,
            channel_dir: "jawed [UC4QobU6STFB0P71PMvOGN5A]".into(),
            media_ext: Some("mkv".into()),
            subtitles: vec![SubtitleFile { lang: "en".into(), auto: false, original_ext: "json3".into(), converted: true }],
            has_comments: true,
            has_live_chat: false,
            imported_from: None,
            state: UserState { keep: Keep::Archive, added_at: "2026-12-07T00:00:00Z".into(), comments_deep_at: None },
            history: Vec::new(),
        }
    }

    #[test]
    fn upsert_list_search() {
        let s = Store::open_in_memory().expect("open");
        s.upsert(&entry("jNQXAC9IVRw", "Me at the zoo", "20050424")).expect("upsert");
        s.upsert(&entry("dQw4w9WgXcQ", "Never gonna", "20091025")).expect("upsert");
        s.upsert(&entry("dQw4w9WgXcQ", "Never gonna give you up", "20091025")).expect("replace");

        let all = s.list().expect("list");
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].title, "Never gonna give you up", "newest first, replaced in place");
        assert_eq!(all[1].media.as_deref(), Some("jawed [UC4QobU6STFB0P71PMvOGN5A]/Me at the zoo [jNQXAC9IVRw].mkv"));

        assert_eq!(s.search("give").expect("search").len(), 1, "only one title has it");
        assert_eq!(s.search("under").expect("search").len(), 2, "diacritics folded");
        assert_eq!(s.search("elephants jawed").expect("search").len(), 2);
        assert!(s.search("\"quoted\" OR NEAR(").is_ok(), "user input cannot break the FTS syntax");
        assert!(s.search("   ").expect("empty").is_empty());
        assert!(s.contains(&"jNQXAC9IVRw".parse().expect("id")).expect("contains"));
    }

    #[test]
    fn rebuild_equals_incremental() {
        let a = Store::open_in_memory().expect("a");
        let entries = [entry("jNQXAC9IVRw", "Me at the zoo", "20050424"), entry("dQw4w9WgXcQ", "Never", "20091025")];
        for e in &entries {
            a.upsert(e).expect("upsert");
        }
        let b = Store::open_in_memory().expect("b");
        b.upsert(&entry("aaaaaaaaaaa", "stale", "20000101")).expect("stale row");
        b.rebuild(&entries).expect("rebuild");
        assert_eq!(a.snapshot().expect("a"), b.snapshot().expect("b"));
    }

    #[test]
    fn migrations_are_idempotent_on_disk() {
        let dir = tempfile::tempdir().expect("dir");
        let p = dir.path().join("t.db");
        Store::open(&p).expect("first").upsert(&entry("jNQXAC9IVRw", "x", "20050424")).expect("upsert");
        assert_eq!(Store::open(&p).expect("reopen").list().expect("list").len(), 1);
    }

    #[test]
    fn a_write_transaction_waits_for_another_writer_instead_of_failing() {
        // A deferred transaction that read before another connection committed fails its first write at once
        // ("database is locked", whatever the busy timeout): seen on the server. write_tx takes the lock first.
        let dir = tempfile::tempdir().expect("dir");
        let p = dir.path().join("t.db");
        let s = Store::open(&p).expect("open");
        let other = std::thread::spawn({
            let p = p.clone();
            move || {
                let o = Store::open(&p).expect("open other");
                std::thread::sleep(std::time::Duration::from_millis(50));
                o.upsert(&entry("aaaaaaaaaaa", "a", "20240101")).expect("the other writer waits its turn");
            }
        });
        let tx = s.write_tx().expect("begin");
        let n: i64 = tx.query_row("SELECT count(*) FROM videos", [], |r| r.get(0)).expect("read");
        std::thread::sleep(std::time::Duration::from_millis(250));
        tx.execute("UPDATE videos SET title = title WHERE ?1 >= 0", [n]).expect("write after the read");
        tx.commit().expect("commit");
        other.join().expect("other");
        assert_eq!(s.list().expect("list").len(), 1);
    }

    #[test]
    fn connections_opened_together_run_each_schema_step_once() {
        let dir = tempfile::tempdir().expect("dir");
        let p = dir.path().join("t.db");
        let opened: Vec<_> = (0..6)
            .map(|_| {
                let p = p.clone();
                std::thread::spawn(move || Store::open(&p).map(|_| ()).map_err(|e| e.to_string()))
            })
            .collect();
        for t in opened {
            t.join().expect("thread").expect("every connection opens");
        }
    }

    #[test]
    fn the_transcript_index_has_its_own_file_and_stays_out_of_copies() {
        let dir = tempfile::tempdir().expect("dir");
        let p = dir.path().join("index.db");
        let s = Store::open(&p).expect("open");
        assert!(dir.path().join("index.transcripts.db").exists());
        let old: i64 =
            s.db.query_row("SELECT count(*) FROM main.sqlite_master WHERE name IN ('cue_fts', 'cue_files')", [], |r| r.get(0)).expect("q");
        assert_eq!(old, 0, "the old tables are dropped from the index");
        let t = transcripts::TranscriptTrack {
            video_id: "jNQXAC9IVRw".into(),
            label: "en".into(),
            lang: "en".into(),
            auto: false,
            vtt: "x.en.vtt".into(),
        };
        s.transcript_put(&t, 1, 1, &[(0, "elephants".into())]).expect("put");
        let copy = dir.path().join("copy.db");
        s.backup_to(&copy).expect("copy");
        let c = Connection::open(&copy).expect("open copy");
        let tables: i64 = c.query_row("SELECT count(*) FROM sqlite_master WHERE name IN ('tracks', 'cues')", [], |r| r.get(0)).expect("q");
        assert_eq!(tables, 0, "a nightly copy holds the index only");
        drop(s);
        assert_eq!(Store::open(&p).expect("reopen").transcript_counts().expect("counts"), (1, 1), "kept across opens");
    }

    #[test]
    fn space_a_migration_freed_is_given_back() {
        let dir = tempfile::tempdir().expect("dir");
        let p = dir.path().join("t.db");
        let db = Connection::open(&p).expect("open");
        db.execute_batch("CREATE TABLE big (x BLOB); CREATE TABLE small (x INTEGER); INSERT INTO small VALUES (1);").expect("make");
        for _ in 0..64 {
            db.execute("INSERT INTO big VALUES (zeroblob(65536))", []).expect("fill");
        }
        db.execute_batch("DROP TABLE big").expect("drop");
        let pages = |db: &Connection| db.pragma_query_value(None, "page_count", |r| r.get::<_, i64>(0)).expect("pages");
        let before = pages(&db);
        compact(&db, 1 << 20).expect("compact");
        assert!(pages(&db) * 10 < before, "{} pages of {before} left", pages(&db));
        let left: i64 = db.query_row("SELECT x FROM small", [], |r| r.get(0)).expect("kept");
        assert_eq!(left, 1);
        let again = pages(&db);
        compact(&db, 1 << 20).expect("nothing to do");
        assert_eq!(pages(&db), again);
    }
}

#[cfg(test)]
mod tests_state;
