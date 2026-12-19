//! `tubekeep` — the command line.
//!
//! ```text
//! tubekeep add <url|id>... [--now] [--queue-only] [--audio-only]
//! tubekeep run               download everything waiting in the queue
//! tubekeep queue             show the queue
//! tubekeep refresh [<id>...] look at videos again (no ids: those the schedule says are due)
//! tubekeep history <id>      what refreshes found changed
//! tubekeep delete <id>... [--ignore]  remove videos and their files (--ignore: never download them again)
//! tubekeep retry <id>...     a failed or ignored queue item back to pending
//! tubekeep rebuild           recreate the index from the library files
//! tubekeep ls                list the library, newest first
//! tubekeep search <words>    full-text search
//! tubekeep serve             the web server (API v1, media, live events)
//! tubekeep user add <name> [--admin] | passwd <name> | rm <name> | ls | admin <name> on|off
//! tubekeep token add <user> <label…> [--scope full|queue] | ls | rm <id>
//! tubekeep sub add <url|@handle|id> [--limit videos|shorts|streams|playlist=N|all|off]…
//! tubekeep sub ls | rm <id> | pause <id> | resume <id>
//!                            subscriptions: channels (a video's URL means its channel) and playlists
//! tubekeep scan [<id>...] [--queue-only]
//!                            list the subscriptions, queue what is new, then download it
//! tubekeep ta-export --es <url> [--es-user elastic] <dump folder>
//!                            TubeArchivist's Elasticsearch index, read-only, into a dump (env TA_ES_PASSWORD)
//! tubekeep ta-import <dump> --media <dir> [--cache <dir>] [--copy] [--dry-run] [--watched-by <user>]… [--no-settings]
//!                            the dump + TA's folders into the library (docs/MIGRATION.md)
//! tubekeep jellyfin users | sync [--dry-run]
//!                            watched state, both ways, for the pairs in `jellyfin.users` (env TUBEKEEP_JELLYFIN_TOKEN)
//! tubekeep config [show] | set <key> <value> | reset <key>
//!                            the library's settings (`<library>/.tubekeep/settings.json`)
//!                            accounts for the built-in login (the password is asked, or read from stdin)
//!
//! common: --library DIR   (env TUBEKEEP_LIBRARY, default ./library)
//!         --db FILE       (default <library>/.tubekeep/index.db)
//! serve:  --listen ADDR (default 127.0.0.1:8090) --auth login|proxy (default login)
//!         proxy mode: --proxy-admin NAME (repeatable) --trusted-proxy CIDR (repeatable) --dev-user NAME
//!         --cookies FILE (default <library>/.tubekeep/cookies.txt, used when it exists)  --js-runtime quickjs[:path]|deno[:path]|node[:path]  --no-fetch-solver
//! ```
//!
//! Every stage of an `add` names itself on stderr; nothing fails silently.

#[cfg(target_env = "musl")]
#[global_allocator]
static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use tubekeep_core::watch::QueueState;
use tubekeep_core::{Availability, Keep, Target, VideoId, parse_target};
use tubekeep_files::{Library, now_rfc3339};
use tubekeep_jobs::{Config, Event, Live, Reason, RunEnd, RunLock, Stage, Stop};
use tubekeep_store::{Added, QueueItem, Store};
use tubekeep_ytdlp::{JsRuntime, YtDlp};

/// What to do (parsed from argv once; everything downstream is typed).
enum Command {
    Add {
        targets: Vec<Target>,
        keep: Keep,
        priority: bool,
        run: bool,
        audio_only: bool,
    },
    Run,
    Queue,
    /// Empty: whatever the schedule says is due.
    Refresh(Vec<VideoId>),
    History(VideoId),
    Delete {
        ids: Vec<VideoId>,
        ignore: bool,
    },
    Retry(Vec<VideoId>),
    Rebuild,
    List,
    Search(String),
    Serve,
    User(UserCmd),
    Token(TokenCmd),
    Config(ConfigCmd),
    Sub(SubCmd),
    Scan {
        ids: Vec<String>,
        run: bool,
    },
    /// Copy TubeArchivist's Elasticsearch index into a dump folder (read-only).
    TaExport {
        out: PathBuf,
    },
    /// Import a dump plus TA's media and cache folders into the library.
    TaImport {
        dump: PathBuf,
    },
    /// Jellyfin: list its users, or sync watched state (both ways) now.
    Jellyfin {
        sync: bool,
    },
    Help,
}

/// Subscriptions.
enum SubCmd {
    Add { target: Target, keep: Option<Keep>, limits: tubekeep_core::Limits },
    List,
    Remove(String),
    Active { id: String, on: bool },
}

/// The library's settings file. Keys are dotted paths into it: `downloads.comments.max`.
enum ConfigCmd {
    Show,
    Set { key: String, value: String },
    Reset(String),
}

/// API tokens (the browser extension, scripts), in either auth mode.
enum TokenCmd {
    Add { user: String, label: String, scope: tubekeep_server::TokenScope },
    List,
    Remove(i64),
}

/// Account management for the built-in login.
enum UserCmd {
    Add { name: String, admin: bool },
    Password(String),
    Remove(String),
    List,
    Admin { name: String, on: bool },
}

struct Options {
    library: PathBuf,
    db: Option<PathBuf>,
    ytdlp: YtDlp,
    listen: std::net::SocketAddr,
    auth_proxy: bool,
    admins: Vec<String>,
    dev_user: Option<String>,
    /// `serve --trusted-proxy`: where the proxy's user header is believed from.
    trusted: Vec<tubekeep_server::Cidr>,
    /// `token add --scope`.
    scope: tubekeep_server::TokenScope,
    /// `user add --admin`.
    admin_flag: bool,
    /// `sub add --limit tab=N` (repeatable).
    limits: tubekeep_core::Limits,
    /// `--keep` was given (a subscription otherwise takes the library's default).
    keep_given: bool,
    /// `ta-export` / `ta-import`.
    ta: TaOpts,
}

#[derive(Default)]
struct TaOpts {
    es: Option<String>,
    es_user: Option<String>,
    media: Option<PathBuf>,
    cache: Option<PathBuf>,
    copy: bool,
    dry_run: bool,
    watched_by: Vec<String>,
    no_settings: bool,
}

impl Options {
    fn lib(&self) -> Library {
        Library::new(&self.library)
    }
    fn db(&self) -> PathBuf {
        self.db.clone().unwrap_or_else(|| self.lib().index_db())
    }
    fn state_file(&self) -> PathBuf {
        self.lib().state_file()
    }
}

const USAGE: &str = "usage:
  tubekeep add <url|id>... [--now] [--queue-only] [--audio-only]
  tubekeep run
  tubekeep queue
  tubekeep refresh [<id>...]
  tubekeep history <id>
  tubekeep delete <id>... [--ignore]   irreversible: the files go too
  tubekeep retry <id>...
  tubekeep sub add <channel|playlist url> [--limit videos|shorts|streams=<n|all|off>]... | ls | rm <id> | pause <id> | resume <id>
  tubekeep scan [<id>...] [--queue-only]   look at subscriptions now, queue what is new (and download it)
  tubekeep rebuild
  tubekeep ls
  tubekeep search <words...>
  tubekeep serve [--listen ADDR] [--auth login|proxy] [--proxy-admin NAME]... [--trusted-proxy CIDR]... [--dev-user NAME]
  tubekeep user add <name> [--admin] | passwd <name> | rm <name> | ls | admin <name> on|off
  tubekeep token add <user> <label…> [--scope queue] | ls | rm <id>   API tokens (queue: may only add to the queue)
  tubekeep config [show] | set <key> <value> | reset <key>   e.g. set downloads.comments.max 3000
  tubekeep ta-export --es <url> [--es-user elastic] <dump folder>   TubeArchivist's index, read-only (env TA_ES_PASSWORD)
  tubekeep ta-import <dump folder> --media <dir> [--cache <dir>] [--copy] [--dry-run] [--watched-by <user>]… [--no-settings]
  tubekeep jellyfin users | sync [--dry-run]   watched state both ways (env TUBEKEEP_JELLYFIN_TOKEN; config jellyfin.*)
options: --library DIR (env TUBEKEEP_LIBRARY) --db FILE --cookies FILE
         env TUBEKEEP_STATE=DIR: the index and the caches on a fast disk (moved there on first start)
         --js-runtime quickjs[:path]|deno[:path]|node[:path] --no-fetch-solver";

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<(Command, Options), String> {
    let mut opts = Options {
        library: std::env::var_os("TUBEKEEP_LIBRARY").map(PathBuf::from).unwrap_or_else(|| "library".into()),
        db: None,
        ytdlp: YtDlp::default(),
        listen: std::net::SocketAddr::from(([127, 0, 0, 1], 8090)),
        auth_proxy: false,
        admins: Vec::new(),
        dev_user: None,
        trusted: Vec::new(),
        scope: tubekeep_server::TokenScope::Full,
        admin_flag: false,
        limits: tubekeep_core::Limits::default(),
        keep_given: false,
        ta: TaOpts::default(),
    };
    let mut keep = Keep::Archive;
    let (mut priority, mut run, mut ignore, mut audio_only) = (false, true, false, false);
    let mut words: Vec<String> = Vec::new();
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        let mut value = |name: &str| it.next().ok_or_else(|| format!("{name} needs a value"));
        match a.as_str() {
            "--library" => opts.library = value("--library")?.into(),
            "--db" => opts.db = Some(value("--db")?.into()),
            "--cookies" => opts.ytdlp.cookies = Some(value("--cookies")?.into()),
            "--keep" => {
                keep = value("--keep")?.parse()?;
                opts.keep_given = true;
            }
            "--limit" => {
                let v = value("--limit")?;
                let (what, n) = v.split_once('=').ok_or_else(|| format!("--limit is <tab>=<n|all|off>, not {v:?}"))?;
                let n: tubekeep_core::Limit = n.parse()?;
                match what {
                    "videos" => opts.limits.videos = Some(n),
                    "shorts" => opts.limits.shorts = Some(n),
                    "streams" => opts.limits.streams = Some(n),
                    "playlist" => opts.limits.playlist = Some(n),
                    _ => return Err(format!("--limit: {what:?} is not videos, shorts, streams or playlist")),
                }
            }
            "--now" => priority = true,
            "--audio-only" => audio_only = true,
            "--queue-only" => run = false,
            "--ignore" => ignore = true,
            "--js-runtime" => opts.ytdlp.js_runtime = parse_runtime(&value("--js-runtime")?)?,
            "--no-fetch-solver" => opts.ytdlp.fetch_solver = false,
            "--listen" => opts.listen = value("--listen")?.parse().map_err(|e| format!("--listen: {e}"))?,
            "--auth" => {
                opts.auth_proxy = match value("--auth")?.as_str() {
                    "login" => false,
                    "proxy" => true,
                    other => return Err(format!("--auth must be login or proxy, got {other:?}")),
                }
            }
            "--proxy-admin" => opts.admins.push(value("--proxy-admin")?),
            "--trusted-proxy" => opts.trusted.push(value("--trusted-proxy")?.parse()?),
            "--scope" => {
                let v = value("--scope")?;
                opts.scope = tubekeep_server::TokenScope::parse(&v).ok_or_else(|| format!("--scope is full or queue, not {v:?}"))?;
            }
            "--admin" => opts.admin_flag = true,
            "--dev-user" => opts.dev_user = Some(value("--dev-user")?),
            "--es" => opts.ta.es = Some(value("--es")?),
            "--es-user" => opts.ta.es_user = Some(value("--es-user")?),
            "--media" => opts.ta.media = Some(value("--media")?.into()),
            "--cache" => opts.ta.cache = Some(value("--cache")?.into()),
            "--copy" => opts.ta.copy = true,
            "--dry-run" => opts.ta.dry_run = true,
            "--watched-by" => opts.ta.watched_by.push(value("--watched-by")?),
            "--no-settings" => opts.ta.no_settings = true,
            "-h" | "--help" => return Ok((Command::Help, opts)),
            s if s.starts_with("--") => return Err(format!("unknown option {s}")),
            _ => words.push(a),
        }
    }
    let mut words = words.into_iter();
    let cmd = match words.next().as_deref() {
        Some("add") => {
            let targets = words.map(|w| parse_target(&w).map_err(|e| e.to_string())).collect::<Result<Vec<_>, _>>()?;
            if targets.is_empty() {
                return Err("add needs at least one URL or id".into());
            }
            Command::Add { targets, keep, priority, run, audio_only }
        }
        Some("run") => Command::Run,
        Some("queue") => Command::Queue,
        Some("refresh") => Command::Refresh(words.map(|w| video_id(&w)).collect::<Result<_, _>>()?),
        Some(c @ ("delete" | "retry")) => {
            let ids: Vec<VideoId> = words.map(|w| video_id(&w)).collect::<Result<_, _>>()?;
            if ids.is_empty() {
                return Err(format!("{c} needs at least one video id"));
            }
            if c == "delete" { Command::Delete { ids, ignore } } else { Command::Retry(ids) }
        }
        Some("history") => match (words.next(), words.next()) {
            (Some(w), None) => Command::History(video_id(&w)?),
            _ => return Err("history needs exactly one video".into()),
        },
        Some("rebuild") => Command::Rebuild,
        Some("ls") => Command::List,
        Some("search") => Command::Search(words.collect::<Vec<_>>().join(" ")),
        Some("serve") => {
            if !opts.auth_proxy && (opts.dev_user.is_some() || !opts.admins.is_empty() || !opts.trusted.is_empty()) {
                return Err("--proxy-admin, --trusted-proxy and --dev-user belong to --auth proxy; with the built-in login, use `tubekeep user`".into());
            }
            Command::Serve
        }
        Some("user") => {
            let w: Vec<String> = words.collect();
            let one = |w: &[String]| match w {
                [name] => Ok(name.clone()),
                _ => Err("needs exactly one account name".to_owned()),
            };
            Command::User(match w.split_first() {
                Some((c, rest)) if c == "add" => UserCmd::Add { name: one(rest)?, admin: opts.admin_flag },
                Some((c, rest)) if c == "passwd" => UserCmd::Password(one(rest)?),
                Some((c, rest)) if c == "rm" => UserCmd::Remove(one(rest)?),
                Some((c, rest)) if c == "ls" && rest.is_empty() => UserCmd::List,
                Some((c, [name, on])) if c == "admin" => UserCmd::Admin {
                    name: name.clone(),
                    on: match on.as_str() {
                        "on" => true,
                        "off" => false,
                        _ => return Err("user admin <name> on|off".into()),
                    },
                },
                _ => return Err("user add <name> [--admin] | passwd <name> | rm <name> | ls | admin <name> on|off".into()),
            })
        }
        Some("token") => {
            let w: Vec<String> = words.collect();
            Command::Token(match w.split_first() {
                Some((c, [user, label @ ..])) if c == "add" && !label.is_empty() => TokenCmd::Add { user: user.clone(), label: label.join(" "), scope: opts.scope },
                Some((c, [])) if c == "ls" => TokenCmd::List,
                Some((c, [id])) if c == "rm" => TokenCmd::Remove(id.parse().map_err(|_| format!("{id:?} is not a token id (see `token ls`)"))?),
                _ => return Err("token add <user> <label…> | ls | rm <id>".into()),
            })
        }
        Some("config") => {
            let w: Vec<String> = words.collect();
            Command::Config(match w.as_slice() {
                [] => ConfigCmd::Show,
                [c] if c == "show" => ConfigCmd::Show,
                [c, key, value] if c == "set" => ConfigCmd::Set { key: key.clone(), value: value.clone() },
                [c, key] if c == "reset" => ConfigCmd::Reset(key.clone()),
                _ => return Err("config [show] | set <key> <value> | reset <key>".into()),
            })
        }
        Some("sub") => {
            let w: Vec<String> = words.collect();
            Command::Sub(match w.as_slice() {
                [c, t] if c == "add" => SubCmd::Add {
                    target: parse_target(t).map_err(|e| e.to_string())?,
                    keep: opts.keep_given.then_some(keep),
                    limits: opts.limits,
                },
                [c] if c == "ls" => SubCmd::List,
                [c, id] if c == "rm" => SubCmd::Remove(id.clone()),
                [c, id] if c == "pause" => SubCmd::Active { id: id.clone(), on: false },
                [c, id] if c == "resume" => SubCmd::Active { id: id.clone(), on: true },
                _ => return Err("sub add <url> [--limit tab=n]… | ls | rm <id> | pause <id> | resume <id>".into()),
            })
        }
        Some("scan") => Command::Scan { ids: words.collect(), run },
        Some("ta-export") => match (words.next(), words.next()) {
            (Some(out), None) if opts.ta.es.is_some() => Command::TaExport { out: out.into() },
            _ => return Err("ta-export --es <url> [--es-user elastic] <dump folder>   (password: env TA_ES_PASSWORD)".into()),
        },
        Some("ta-import") => match (words.next(), words.next()) {
            (Some(dump), None) if opts.ta.media.is_some() => Command::TaImport { dump: dump.into() },
            _ => return Err("ta-import <dump folder> --media <TA's /youtube> [--cache <TA's /cache>] [--copy] [--dry-run] [--watched-by <user>]… [--no-settings]".into()),
        },
        Some("jellyfin") => match (words.next().as_deref(), words.next()) {
            (Some("users"), None) => Command::Jellyfin { sync: false },
            (Some("sync"), None) => Command::Jellyfin { sync: true },
            _ => return Err("jellyfin users | sync [--dry-run]".into()),
        },
        None | Some("help") => Command::Help,
        Some(other) => return Err(format!("unknown command {other:?}")),
    };
    // yt-dlp's cookies: the library's file when no other is named (used only while it exists), and the
    // library's session jar otherwise.
    let lib = opts.lib();
    if opts.ytdlp.cookies.is_none() {
        opts.ytdlp.cookies = Some(lib.cookies_path());
    }
    opts.ytdlp.session_cookies = Some(lib.session_cookies_path());
    opts.ytdlp.cache_dir = Some(lib.ytdlp_cache_dir());
    // tubekeep's yt-dlp plugin (the PO-token provider that asks the server): where the image puts it, or
    // TUBEKEEP_YTDLP_PLUGINS. Without it yt-dlp runs as before.
    let plugins = std::env::var_os("TUBEKEEP_YTDLP_PLUGINS").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(DEFAULT_YTDLP_PLUGINS));
    if plugins.is_dir() {
        opts.ytdlp.plugin_dir = Some(plugins);
    }
    Ok((cmd, opts))
}

/// A video id, or any URL that names one.
fn video_id(w: &str) -> Result<VideoId, String> {
    match parse_target(w).map_err(|e| e.to_string())? {
        Target::Video(id) => Ok(id),
        other => Err(format!("{other:?} is not a single video")),
    }
}

fn parse_runtime(s: &str) -> Result<JsRuntime, String> {
    let (name, path) = match s.split_once(':') {
        Some((n, p)) => (n, Some(PathBuf::from(p))),
        None => (s, None),
    };
    match name {
        "quickjs" => Ok(JsRuntime::QuickJs { path }),
        "deno" => Ok(JsRuntime::Deno { path }),
        "node" => Ok(JsRuntime::Node { path }),
        _ => Err(format!("--js-runtime must be quickjs, deno or node, got {name:?}")),
    }
}

/// With `TUBEKEEP_STATE` set for the first time, the index moves there from the library: a consistent copy
/// (`VACUUM INTO`, with what the WAL held), then the old file is renamed `index.db.moved` and a note says where
/// it went, so tubekeep started later without the variable refuses to begin again on an empty index. The caches
/// start empty in the new place (they fill themselves). Nothing is deleted.
fn adopt_state(opts: &Options, serving: bool) -> Result<(), String> {
    if opts.db.is_some() {
        return Ok(()); // --db names the index itself
    }
    adopt_state_in(&opts.lib(), serving.then_some(opts.listen))
}

/// `listen`: for `serve`, the address that answers "moving the index, n of m" while the copy runs (a big index
/// on a busy disk took over an hour; the site said only 502 meanwhile).
fn adopt_state_in(lib: &Library, listen: Option<std::net::SocketAddr>) -> Result<(), String> {
    let note = lib.moved_note();
    if !lib.state_elsewhere() {
        if let Ok(to) = std::fs::read_to_string(&note) {
            return Err(format!(
                "the index moved to {} ({} says so): set {}={} (or move it back and delete that note)",
                to.trim(),
                note.display(),
                tubekeep_files::STATE_ENV,
                std::path::Path::new(to.trim()).parent().map(|p| p.display().to_string()).unwrap_or_default()
            ));
        }
        return Ok(());
    }
    let (new, old) = (lib.index_db(), lib.library_index_db());
    if !old.exists() {
        return Ok(());
    }
    let dir = lib.state_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if new.exists() {
        // The library's index is still there and the note (written last) is not: the move was cut short. 0.1.10
        // copied straight to the final name, so this may be half a copy: kept aside, never opened, and redone.
        if note.exists() {
            return Ok(());
        }
        let aside = dir.join(format!("index.db.incomplete-{}", unix_now_secs()));
        eprintln!("[state] an earlier move did not finish: {} is kept as {} and the move starts again", new.display(), aside.display());
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let from = PathBuf::from(format!("{}{suffix}", new.display()));
            if from.exists() {
                let to = PathBuf::from(format!("{}{suffix}", aside.display()));
                std::fs::rename(&from, &to).map_err(|e| format!("{}: {e}", from.display()))?;
            }
        }
    }
    let size = |p: &std::path::Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let total = size(&old) + size(&PathBuf::from(format!("{}-wal", old.display())));
    eprintln!("[state] moving the index ({} MB) from {} to {}", total >> 20, old.display(), new.display());
    let page = listen.map(|addr| MovePage::start(addr, tubekeep_store::partial_path(&new), total));
    let copied = Store::open(&old)
        .map_err(|e| format!("{}: {e}", old.display()))
        .and_then(|store| store.backup_to(&new).map_err(|e| format!("copying the index to {}: {e}", new.display())));
    drop(page); // frees the address for the real server
    copied?;
    for suffix in ["", "-wal", "-shm"] {
        let from = PathBuf::from(format!("{}{suffix}", old.display()));
        if from.exists() {
            let to = PathBuf::from(format!("{}.moved{suffix}", old.display()));
            std::fs::rename(&from, &to).map_err(|e| format!("{}: {e}", from.display()))?;
        }
    }
    std::fs::write(&note, format!("{}\n", new.display())).map_err(|e| format!("{}: {e}", note.display()))?;
    eprintln!("[state] done; the old index is kept as {}.moved", old.display());
    Ok(())
}

fn unix_now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// A stand-in on the server's address while the index moves: every request gets 503, a `Retry-After` and how
/// much is copied, so the site says what is happening instead of 502. Stops (and frees the port) when dropped.
struct MovePage {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl MovePage {
    fn start(addr: std::net::SocketAddr, partial: PathBuf, total: u64) -> MovePage {
        use std::sync::atomic::Ordering;
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = stop.clone();
        let thread = match std::net::TcpListener::bind(addr).and_then(|l| l.set_nonblocking(true).map(|()| l)) {
            Ok(listener) => Some(std::thread::spawn(move || {
                while !flag.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((conn, _)) => {
                            let copied = std::fs::metadata(&partial).map(|m| m.len()).unwrap_or(0);
                            answer_once(conn, &move_page(copied, total));
                        }
                        Err(_) => std::thread::sleep(std::time::Duration::from_millis(200)),
                    }
                }
            })),
            Err(e) => {
                eprintln!("[state] {addr}: {e}; no progress page during the move");
                None
            }
        };
        MovePage { stop, thread }
    }
}

/// Reads the request's head (a close with it unread resets the connection: the browser shows an error instead
/// of the page), writes `answer`, then closes.
fn answer_once(mut conn: std::net::TcpStream, answer: &str) {
    use std::io::Read;
    let _ = conn.set_nonblocking(false);
    let _ = conn.set_read_timeout(Some(std::time::Duration::from_secs(2)));
    let mut head = Vec::new();
    let mut buf = [0u8; 2048];
    while head.len() < 16 * 1024 && !head.windows(4).any(|w| w == b"\r\n\r\n") {
        match conn.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => head.extend_from_slice(&buf[..n]),
        }
    }
    let _ = conn.write_all(answer.as_bytes());
    let _ = conn.shutdown(std::net::Shutdown::Write);
}

impl Drop for MovePage {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The HTTP answer while the index moves. `total` is the old file and its WAL: an upper bound (the copy leaves
/// out free pages), so the share is shown as "about".
fn move_page(copied: u64, total: u64) -> String {
    let pct = (copied * 100).checked_div(total).unwrap_or(0).min(99);
    let body = format!(
        "<!DOCTYPE html><meta charset=utf-8><meta http-equiv=refresh content=30><title>tubekeep: moving the index</title>\
         <body style=\"font:16px system-ui;margin:4em auto;max-width:36em;padding:0 1em\"><h1>tubekeep is moving its index</h1>\
         <p>The index database is being copied to the fast disk (<code>TUBEKEEP_STATE</code>). This happens once; the \
         site comes back by itself when it is done. Do not restart tubekeep meanwhile.</p>\
         <p><b>{} MB</b> of about {} MB copied (about {pct} %). This page reloads every 30 seconds.</p>",
        copied >> 20,
        total >> 20
    );
    format!(
        "HTTP/1.1 503 Service Unavailable\r\nRetry-After: 30\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn main() -> ExitCode {
    let (cmd, opts) = match parse_args(std::env::args().skip(1)) {
        Ok(x) => x,
        Err(e) => {
            eprintln!("tubekeep: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    if !matches!(cmd, Command::Help)
        && let Err(e) = adopt_state(&opts, matches!(cmd, Command::Serve))
    {
        eprintln!("tubekeep: {e}");
        return ExitCode::from(1);
    }
    let result = match cmd {
        Command::Help => {
            println!("{USAGE}");
            Ok(true)
        }
        Command::Add { targets, keep, priority, run, audio_only } => add(&opts, &targets, keep, priority, audio_only)
            .and_then(|queued_ok| if run { run_queue(&opts).map(|r| r && queued_ok) } else { Ok(queued_ok) }),
        Command::Run => run_queue(&opts),
        Command::Queue => show_queue(&opts),
        Command::Refresh(ids) => refresh(&opts, &ids),
        Command::History(id) => history(&opts, &id),
        Command::Delete { ids, ignore } => delete(&opts, &ids, ignore),
        Command::Retry(ids) => retry(&opts, &ids),
        Command::Rebuild => rebuild(&opts),
        Command::List => list(&opts, None),
        Command::Search(q) => list(&opts, Some(&q)),
        Command::Serve => serve(opts),
        Command::User(c) => user(&opts, c),
        Command::Token(c) => token(&opts, c),
        Command::Config(c) => config_cmd(&opts, c),
        Command::Sub(c) => sub(&opts, c),
        Command::TaExport { out } => ta_export(&opts, &out),
        Command::TaImport { dump } => ta_import(&opts, &dump),
        Command::Jellyfin { sync } => jellyfin(&opts, sync),
        Command::Scan { ids, run } => scan(&opts, &ids).and_then(|(ok, added)| {
            let auto = opts.lib().load_settings().map(|s| s.subscriptions.auto_start).unwrap_or(true);
            if run && auto && added > 0 { run_queue(&opts).map(|r| r && ok) } else { Ok(ok) }
        }),
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("tubekeep: {e}");
            ExitCode::FAILURE
        }
    }
}

fn jellyfin(opts: &Options, sync: bool) -> Result<bool, String> {
    let lib = opts.lib();
    if !sync {
        for name in tubekeep_server::jellyfin::user_names(&lib)? {
            println!("{name}");
        }
        return Ok(true);
    }
    let dry = opts.ta.dry_run;
    let report = tubekeep_server::jellyfin::run(&lib, &opts.db(), dry)?;
    let mut ok = true;
    for p in report["pairs"].as_array().into_iter().flatten() {
        let n = |k: &str| p[k].as_array().map_or(0, Vec::len);
        println!(
            "{} ↔ {}: {} items, {} videos matched; {} into tubekeep, {} into Jellyfin{}",
            p["tubekeep"].as_str().unwrap_or(""),
            p["jellyfin"].as_str().unwrap_or(""),
            p["items"],
            p["matched"],
            n("to_tubekeep"),
            n("to_jellyfin"),
            if n("failed") > 0 { format!(", {} failed", n("failed")) } else { String::new() }
        );
        for f in p["failed"].as_array().into_iter().flatten() {
            println!("  failed: {}", f.as_str().unwrap_or(""));
        }
        if let Some(e) = p["error"].as_str() {
            println!("  error: {e}");
            ok = false;
        }
        ok &= n("failed") == 0;
    }
    if dry {
        println!("(dry run: nothing written)");
    }
    Ok(ok)
}

fn open_store(opts: &Options) -> Result<Store, String> {
    let db = opts.db();
    if let Some(parent) = db.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    Store::open(&db).map_err(|e| format!("{}: {e}", db.display()))
}

/// Queues each target; returns false if any could not be queued (the others still are).
fn add(opts: &Options, targets: &[Target], keep: Keep, priority: bool, audio_only: bool) -> Result<bool, String> {
    let store = open_store(opts)?;
    let mut all_ok = true;
    for target in targets {
        let Target::Video(id) = target else {
            eprintln!("[skip] {target:?}: a channel or playlist; `tubekeep sub add` subscribes to it");
            all_ok = false;
            continue;
        };
        let item = QueueItem { audio_only, ..QueueItem::pending(id.clone(), keep, priority, now_rfc3339(), None) };
        match store.queue_add(&item).map_err(|e| e.to_string())? {
            Added::Queued => eprintln!("[queued] {id} ({}{})", keep.to_code(), if priority { ", first" } else { "" }),
            Added::InLibrary => eprintln!("[skip] {id}: already in the library"),
            Added::AlreadyQueued => eprintln!("[skip] {id}: already in the queue{}", if priority { " (now first)" } else { "" }),
            Added::Ignored => {
                eprintln!("[skip] {id}: deleted and ignored; `tubekeep retry {id}` to download it again");
                all_ok = false;
            }
        }
    }
    Ok(all_ok)
}

/// The runner's configuration, with the library's settings file applied.
fn runner_config(opts: &Options) -> Result<Config, String> {
    let settings = opts.lib().load_settings().map_err(|e| format!("{e} (fix or remove it; `tubekeep config` shows the defaults)"))?;
    Ok(Config::new(opts.lib().work_dir()).with_settings(settings.downloads))
}

/// `tubekeep config`: show the settings (defaults filled in), or change one key. The new file is checked like
/// the API checks it, and only written when valid.
fn config_cmd(opts: &Options, c: ConfigCmd) -> Result<bool, String> {
    let lib = opts.lib();
    let current = lib.load_settings().map_err(|e| e.to_string())?;
    let mut tree = serde_json::to_value(&current).map_err(|e| e.to_string())?;
    let defaults = serde_json::to_value(tubekeep_core::Settings::default()).map_err(|e| e.to_string())?;
    let (key, new) = match c {
        ConfigCmd::Show => {
            println!("{}", serde_json::to_string_pretty(&tree).map_err(|e| e.to_string())?);
            println!("# {}", lib.settings_path().display());
            return Ok(true);
        }
        // A number or true/false when it reads as one, else text ("top", "new").
        ConfigCmd::Set { key, value } => (key, serde_json::from_str(&value).unwrap_or(serde_json::Value::String(value))),
        ConfigCmd::Reset(key) => {
            let d = defaults.pointer(&format!("/{}", key.replace('.', "/"))).cloned().ok_or_else(|| format!("no setting {key:?}"))?;
            (key, d)
        }
    };
    let slot =
        tree.pointer_mut(&format!("/{}", key.replace('.', "/"))).ok_or_else(|| format!("no setting {key:?} (see `tubekeep config`)"))?;
    if slot.is_object() {
        return Err(format!("{key:?} is a group; set one of its keys"));
    }
    let was = std::mem::replace(slot, new);
    let next: tubekeep_core::Settings = serde_json::from_value(tree).map_err(|e| format!("{key}: {e}"))?;
    next.check()?;
    lib.save_settings(&next).map_err(|e| e.to_string())?;
    let now = serde_json::to_value(&next).map_err(|e| e.to_string())?;
    let shown = now.pointer(&format!("/{}", key.replace('.', "/"))).cloned().unwrap_or_default();
    eprintln!("[config] {key}: {was} → {shown}  ({})", lib.settings_path().display());
    Ok(true)
}

/// Runs the queue until it is empty, blocked or interrupted (Ctrl-C kills yt-dlp with us; the item stays
/// pending and its partial files are resumed next time — the runner is restart-safe).
fn run_queue(opts: &Options) -> Result<bool, String> {
    let _lock = RunLock::acquire(&opts.lib().run_lock()).map_err(|e| e.to_string())?;
    let store = open_store(opts)?;
    let library = Library::new(&opts.library);
    let sources = Live { ytdlp: opts.ytdlp.clone() };
    let config = runner_config(opts)?;
    let end = tubekeep_jobs::run(&store, &library, &sources, &config, &Stop::new(), &mut printer()).map_err(|e| e.to_string())?;
    store.write_state_file(&opts.state_file(), &now_rfc3339()).map_err(|e| e.to_string())?;
    eprintln!("[state] exported to {}", opts.state_file().display());
    Ok(matches!(end, RunEnd::Drained))
}

/// Refreshes the given videos, or every video the schedule says is due. Shares the download runner's lock:
/// one yt-dlp at a time per library.
fn refresh(opts: &Options, ids: &[VideoId]) -> Result<bool, String> {
    let _lock = RunLock::acquire(&opts.lib().run_lock()).map_err(|e| e.to_string())?;
    let store = open_store(opts)?;
    let config = runner_config(opts)?;
    let ids: Vec<VideoId> = if ids.is_empty() {
        let due = tubekeep_jobs::due(&store.refresh_candidates().map_err(|e| e.to_string())?, tubekeep_jobs::unix_now(), &config.refresh);
        for (id, why) in &due {
            let why = match why {
                Reason::Recheck => "second look at a gone answer".to_owned(),
                Reason::Ladder { days } => format!("{days} d after publication"),
                Reason::Oldest => "least recently checked".to_owned(),
                Reason::StillGone => "weekly look at a gone video".to_owned(),
            };
            eprintln!("[due] {id}  {why}");
        }
        due.into_iter().map(|(id, _)| id).collect()
    } else {
        ids.to_vec()
    };
    let sources = Live { ytdlp: opts.ytdlp.clone() };
    let scheduled = ids.is_empty();
    let library = Library::new(&opts.library);
    let mut end =
        tubekeep_jobs::refresh(&store, &library, &sources, &config, &Stop::new(), &ids, &mut printer()).map_err(|e| e.to_string())?;
    // With nothing named, the channels and playlists due come next (as the server's schedule does).
    if scheduled && end == RunEnd::Drained {
        let (e, r) = tubekeep_jobs::refresh_collections(&store, &library, &sources, &config, &Stop::new()).map_err(|e| e.to_string())?;
        eprintln!("[refresh] {} channels and {} playlists looked at again", r.channels, r.playlists);
        for n in r.notes {
            eprintln!("[refresh] {n}");
        }
        end = e;
    }
    Ok(matches!(end, RunEnd::Drained))
}

/// Keeps yt-dlp current, like TubeArchivist's `TA_AUTO_UPDATE_YTDLP`: with `TUBEKEEP_YTDLP_UPDATE` set to `release`
/// or `nightly`, the image's `tubekeep-ytdlp-update` runs at start and then once a day, on a thread of its own.
/// YouTube changes often and yt-dlp follows within days, so a server left running stays able to download.
fn keep_ytdlp_updated() {
    let mode = std::env::var("TUBEKEEP_YTDLP_UPDATE").unwrap_or_default().to_ascii_lowercase();
    if mode.is_empty() || mode == "off" {
        return;
    }
    if mode != "release" && mode != "nightly" {
        eprintln!("[yt-dlp] TUBEKEEP_YTDLP_UPDATE={mode} is neither release nor nightly: no updates");
        return;
    }
    std::thread::spawn(move || {
        loop {
            match std::process::Command::new("tubekeep-ytdlp-update").arg(&mode).output() {
                Ok(o) => {
                    let text = String::from_utf8_lossy(if o.status.success() { &o.stdout } else { &o.stderr }).trim().to_owned();
                    eprintln!("[yt-dlp] {}", if o.status.success() { format!("up to date: {text}") } else { text });
                }
                Err(e) => eprintln!("[yt-dlp] tubekeep-ytdlp-update could not run ({e}); it comes with the container image"),
            }
            std::thread::sleep(std::time::Duration::from_secs(24 * 3600));
        }
    });
}

/// Where the Docker image installs tubekeep's yt-dlp plugin (docker/yt-dlp-plugins).
const DEFAULT_YTDLP_PLUGINS: &str = "/usr/local/share/tubekeep/yt-dlp-plugins";

/// The web server, until Ctrl-C. It runs downloads itself (same lock as `run`).
fn serve(mut opts: Options) -> Result<bool, String> {
    keep_ytdlp_updated();
    // The PO-token broker: only with the plugin that talks to it. yt-dlp reaches the server on this machine.
    let pot = opts.ytdlp.plugin_dir.as_ref().map(|_| {
        let ip = if opts.listen.ip().is_unspecified() {
            if opts.listen.is_ipv6() { "[::1]".to_owned() } else { "127.0.0.1".to_owned() }
        } else if opts.listen.is_ipv6() {
            format!("[{}]", opts.listen.ip())
        } else {
            opts.listen.ip().to_string()
        };
        let key = tubekeep_server::login::new_token().0;
        tubekeep_ytdlp::PotBroker::new(format!("http://{ip}:{}/pot", opts.listen.port()), key)
    });
    if pot.is_none() {
        eprintln!(
            "[serve] no yt-dlp plugin folder ({DEFAULT_YTDLP_PLUGINS} or TUBEKEEP_YTDLP_PLUGINS): PO tokens from the browser are off"
        );
    }
    opts.ytdlp.pot = pot.clone();
    let cfg = tubekeep_server::ServerConfig {
        library: opts.library.clone(),
        db: opts.db.clone(),
        listen: opts.listen,
        auth: if opts.auth_proxy {
            tubekeep_server::Auth::Proxy(tubekeep_server::Proxy {
                admins: opts.admins.clone(),
                dev_user: opts.dev_user.clone(),
                trusted: opts.trusted.clone(),
                ..Default::default()
            })
        } else {
            tubekeep_server::Auth::Login
        },
        cookies: opts.ytdlp.cookies.clone(),
        pot,
    };
    tubekeep_server::serve(cfg, std::sync::Arc::new(Live { ytdlp: opts.ytdlp }))?;
    Ok(true)
}

/// `tubekeep sub …`.
fn sub(opts: &Options, cmd: SubCmd) -> Result<bool, String> {
    let store = open_store(opts)?;
    let e = |e: tubekeep_store::StoreError| e.to_string();
    match cmd {
        SubCmd::Add { target, keep, limits } => {
            let sources = Live { ytdlp: opts.ytdlp.clone() };
            let r = tubekeep_jobs::resolve(&sources, &target)?;
            if let Some(old) = store.sub_get(&r.id).map_err(e)? {
                eprintln!("[skip] already subscribed to {} ({})", old.name, old.id);
                return Ok(true);
            }
            let keep = match keep {
                Some(k) => k,
                None => opts.lib().load_settings().map_err(|e| e.to_string())?.subscriptions.keep,
            };
            store
                .sub_put(&tubekeep_store::Subscription {
                    id: r.id.clone(),
                    kind: r.kind,
                    name: r.name.clone(),
                    keep,
                    limits,
                    active: true,
                    added_at: now_rfc3339(),
                    added_by: None,
                    scanned_at: None,
                    last_added: 0,
                    last_error: None,
                })
                .map_err(e)?;
            eprintln!(
                "[subscribed] {} {} ({}), {}; `tubekeep scan {}` looks for videos now",
                r.kind.as_str(),
                r.name,
                r.id,
                keep.to_code(),
                r.id
            );
        }
        SubCmd::List => {
            let lib = opts.lib().load_settings().map_err(|e| e.to_string())?.subscriptions;
            for s in store.sub_list().map_err(e)? {
                let sizes = match s.kind {
                    tubekeep_store::SubKind::Channel => tubekeep_core::Tab::ALL
                        .iter()
                        .map(|t| format!("{} {}", t.path(), lib.tab(&s.limits, *t)))
                        .collect::<Vec<_>>()
                        .join(", "),
                    tubekeep_store::SubKind::Playlist => format!("entries {}", lib.playlist(&s.limits)),
                };
                let scanned = s.scanned_at.map_or("never scanned".to_owned(), |t| format!("scanned {} (+{})", unix_text(t), s.last_added));
                let paused = if s.active { "" } else { " · PAUSED" };
                println!("{}  {:<8} {}  [{}] · {} · {scanned}{paused}", s.id, s.kind.as_str(), s.name, sizes, s.keep.to_code());
                if let Some(err) = s.last_error {
                    println!("    last scan: {err}");
                }
            }
        }
        SubCmd::Remove(id) => {
            if !store.sub_remove(&id).map_err(e)? {
                return Err(format!("not subscribed to {id}"));
            }
            eprintln!("[unsubscribed] {id} (its videos stay)");
        }
        SubCmd::Active { id, on } => {
            let mut s = store.sub_get(&id).map_err(e)?.ok_or_else(|| format!("not subscribed to {id}"))?;
            s.active = on;
            store.sub_put(&s).map_err(e)?;
            eprintln!("[{}] {}", if on { "resumed" } else { "paused" }, s.name);
        }
    }
    Ok(true)
}

/// Scans the subscriptions (all active ones, or the named ones); returns success and how many were queued.
fn scan(opts: &Options, ids: &[String]) -> Result<(bool, u32), String> {
    let _lock = RunLock::acquire(&opts.lib().run_lock()).map_err(|e| e.to_string())?;
    let store = open_store(opts)?;
    let settings = opts.lib().load_settings().map_err(|e| e.to_string())?;
    let config = runner_config(opts)?;
    let sources = Live { ytdlp: opts.ytdlp.clone() };
    let (end, added) =
        tubekeep_jobs::scan(&store, &opts.lib(), &sources, &settings.subscriptions, config.pause, &Stop::new(), ids, &mut printer())
            .map_err(|e| e.to_string())?;
    store.write_state_file(&opts.state_file(), &now_rfc3339()).map_err(|e| e.to_string())?;
    Ok((matches!(end, RunEnd::Drained), added))
}

/// A new password: asked twice on a terminal, else one line from stdin (scripts, `docker exec`).
fn read_password() -> Result<String, String> {
    use std::io::IsTerminal;
    if !std::io::stdin().is_terminal() {
        let mut line = String::new();
        std::io::stdin().read_line(&mut line).map_err(|e| format!("stdin: {e}"))?;
        return Ok(line.trim_end_matches(['\r', '\n']).to_owned());
    }
    let a = rpassword::prompt_password("password: ").map_err(|e| e.to_string())?;
    let b = rpassword::prompt_password("again: ").map_err(|e| e.to_string())?;
    if a == b { Ok(a) } else { Err("the two passwords differ".into()) }
}

fn user(opts: &Options, cmd: UserCmd) -> Result<bool, String> {
    use tubekeep_server::login::hash_password;
    let store = open_store(opts)?;
    let e = |e: tubekeep_store::StoreError| e.to_string();
    let found = |ok: bool, name: &str| if ok { Ok(true) } else { Err(format!("no account {name:?}")) };
    match cmd {
        UserCmd::Add { name, admin } => {
            if !tubekeep_server::valid_name(&name) {
                return Err("a name is 1–64 printable characters, without surrounding spaces".into());
            }
            let hash = hash_password(&read_password()?)?;
            if !store.user_add(&name, &hash, admin, &now_rfc3339()).map_err(e)? {
                return Err(format!("{name:?} already exists"));
            }
            eprintln!("[user] {name} added{}", if admin { " (administrator)" } else { "" });
            Ok(true)
        }
        UserCmd::Password(name) => {
            let hash = hash_password(&read_password()?)?;
            found(store.user_set_password(&name, &hash).map_err(e)?, &name)?;
            eprintln!("[user] {name}: password changed, signed out everywhere");
            Ok(true)
        }
        UserCmd::Remove(name) => {
            found(store.user_remove(&name).map_err(e)?, &name)?;
            eprintln!("[user] {name} removed (their watch progress stays)");
            Ok(true)
        }
        UserCmd::Admin { name, on } => found(store.user_set_admin(&name, on).map_err(e)?, &name),
        UserCmd::List => {
            let users = store.users().map_err(e)?;
            for u in &users {
                println!("{}  {}  since {}", u.name, if u.admin { "admin" } else { "user " }, u.created_at);
            }
            eprintln!("{} accounts", users.len());
            Ok(true)
        }
    }
}

/// Deletes videos (files first, then the index), TubeArchivist's "delete" / "delete and ignore". Holds the run
/// lock so no download or refresh touches the same files meanwhile.
fn delete(opts: &Options, ids: &[VideoId], ignore: bool) -> Result<bool, String> {
    let _lock = RunLock::acquire(&opts.lib().run_lock()).map_err(|e| e.to_string())?;
    let store = open_store(opts)?;
    let lib = opts.lib();
    let mut all_ok = true;
    for id in ids {
        let Some(d) = store.video(id).map_err(|e| e.to_string())? else {
            eprintln!("[skip] {id}: not in the library");
            all_ok = false;
            continue;
        };
        let removed = lib.delete_video(&d.channel_dir, &d.stem).map_err(|e| format!("{id}: {e} (the index is unchanged)"))?;
        let item = ignore.then(|| QueueItem {
            state: QueueState::Ignored,
            title: d.row.title.clone(),
            channel_name: d.row.channel_name.clone(),
            ..QueueItem::pending(id.clone(), d.row.keep, false, now_rfc3339(), None)
        });
        store.video_delete(id, item.as_ref()).map_err(|e| e.to_string())?;
        eprintln!("[deleted] {id} {:?}: {} files{}", d.row.title, removed.len(), if ignore { ", ignored from now on" } else { "" });
    }
    export_state(&store, opts);
    Ok(all_ok)
}

/// Rewrites the state export after the queue changed; a failure is reported, the change itself stands.
fn export_state(store: &Store, opts: &Options) {
    match store.write_state_file(&opts.state_file(), &now_rfc3339()) {
        Ok(()) => eprintln!("[state] exported to {}", opts.state_file().display()),
        Err(e) => eprintln!("[state] export failed: {e}"),
    }
}

fn retry(opts: &Options, ids: &[VideoId]) -> Result<bool, String> {
    let store = open_store(opts)?;
    let mut all_ok = true;
    for id in ids {
        match store.queue_get(id).map_err(|e| e.to_string())? {
            Some(q) if matches!(q.state, QueueState::Failed { .. } | QueueState::Ignored) => {
                store.queue_set_state(id, &QueueState::Pending { priority: false }).map_err(|e| e.to_string())?;
                eprintln!("[retry] {id} is pending again; `tubekeep run` downloads it");
            }
            Some(_) => eprintln!("[skip] {id}: already pending"),
            None => {
                eprintln!("[skip] {id}: not in the queue");
                all_ok = false;
            }
        }
    }
    export_state(&store, opts);
    Ok(all_ok)
}

fn token(opts: &Options, cmd: TokenCmd) -> Result<bool, String> {
    let store = open_store(opts)?;
    let e = |e: tubekeep_store::StoreError| e.to_string();
    match cmd {
        TokenCmd::Add { user, label, scope } => {
            if !tubekeep_server::valid_name(&user) {
                return Err(format!("{user:?} is not a valid user name"));
            }
            if store.user_credentials(&user).map_err(e)?.is_none() {
                eprintln!("[token] note: no account {user:?} here; fine with --auth proxy, refused by the built-in login until it exists");
            }
            let (token, digest) = tubekeep_server::new_api_token();
            let id = store.token_add(&digest, &user, &label, scope, tubekeep_jobs::unix_now()).map_err(e)?;
            eprintln!("[token] #{id} for {user} ({label}, scope {}); shown this once, keep it:", scope.as_str());
            println!("{token}");
            Ok(true)
        }
        TokenCmd::List => {
            let list = store.tokens(None).map_err(e)?;
            for t in &list {
                let used = t.last_used_at.map_or_else(|| "never used".to_owned(), |u| format!("last used {}", unix_text(u)));
                println!("#{}  {}  {:?}  {}  made {}  {used}", t.id, t.user, t.label, t.scope.as_str(), unix_text(t.created_at));
            }
            eprintln!("{} tokens", list.len());
            Ok(true)
        }
        TokenCmd::Remove(id) => {
            if !store.token_remove(id, None).map_err(e)? {
                return Err(format!("no token #{id}"));
            }
            eprintln!("[token] #{id} revoked");
            Ok(true)
        }
    }
}

fn unix_text(s: i64) -> String {
    jiff::Timestamp::from_second(s).map_or_else(|_| s.to_string(), |t| t.to_string())
}

fn history(opts: &Options, id: &VideoId) -> Result<bool, String> {
    let store = open_store(opts)?;
    let lines = store.history(id).map_err(|e| e.to_string())?;
    for l in &lines {
        let c = &l.changes;
        println!("{}", l.at);
        if let Some(x) = &c.title {
            println!("  title: {:?} → {:?}", x.was, x.now);
        }
        if let Some(x) = &c.description {
            println!("  description: {} → {} characters", x.was.chars().count(), x.now.chars().count());
        }
        if let Some(x) = &c.tags {
            println!("  tags: {:?} → {:?}", x.was, x.now);
        }
        if let Some(x) = &c.availability {
            println!("  availability: {} → {}", x.was.as_str(), x.now.as_str());
        }
        if let Some(x) = &c.thumbnail {
            println!("  thumbnail: the old one is kept as {x}");
        }
        if let Some(s) = &l.snapshot {
            println!("  previous info.json: {s}");
        }
    }
    eprintln!("{} changes recorded", lines.len());
    Ok(true)
}

/// Prints runner events on stderr, one line each (download progress rewrites its own line).
fn printer() -> impl FnMut(Event) {
    let mut on_line = false; // a progress line is open (written with \r)
    move |e: Event| {
        if on_line && !matches!(e, Event::Progress { .. }) {
            eprintln!();
            on_line = false;
        }
        match e {
            Event::RunStarted { pending } => eprintln!("[run] {pending} to do"),
            Event::ItemStarted { id, title } => eprintln!("[video] {id} {title}"),
            Event::Stage { stage, detail, .. } => {
                let (n, name) = stage.label();
                eprintln!("  [{n}/{} {name}] {detail}", Stage::COUNT);
            }
            Event::Progress { fraction, downloaded_bytes, speed, eta_seconds, .. } => {
                let pct = fraction.map(|f| format!("{:5.1}%", f * 100.0)).unwrap_or_else(|| "  ?  ".into());
                let speed = speed.map(|s| format!("{}/s", human(s as u64))).unwrap_or_default();
                let eta = eta_seconds.map(|s| format!("{} left", clock(s))).unwrap_or_default();
                eprint!("\r      {pct} {:>10} {speed:>12} {eta:<14}", human(downloaded_bytes));
                let _ = std::io::stderr().flush();
                on_line = true;
            }
            Event::Note { text, .. } => eprintln!("      note: {text}"),
            Event::ItemDone { path, .. } => eprintln!("  [done] {path}"),
            Event::ItemWaiting { until, error, .. } => eprintln!("  [later] {error} — tried again after {}", when(until)),
            Event::ItemFailed { error, .. } => eprintln!("  [failed] {error} — `tubekeep queue` lists it; it waits for a retry"),
            Event::Pause { seconds } => eprintln!("[pause] {seconds:.1} s before the next request to YouTube"),
            Event::Refreshed { changed, .. } if changed.is_empty() => eprintln!("  [refreshed] nothing new"),
            Event::Refreshed { changed, .. } => eprintln!("  [refreshed] changed: {}", changed.join(", ")),
            Event::Suspect { availability, recheck_after, .. } => eprintln!(
                "  [suspect] YouTube says {}; believed only if a second look after {} agrees",
                availability.as_str(),
                when(recheck_after)
            ),
            Event::Skipped { error, .. } => eprintln!("  [skipped] {error} — still due, tried next time"),
            Event::ScanStarted { subscriptions } => eprintln!("[scan] {subscriptions} subscription(s)"),
            Event::Scanned { name, listed, added, error: None, .. } => eprintln!("  [scanned] {name}: {listed} listed, {added} new queued"),
            Event::Scanned { name, error: Some(e), added, .. } => eprintln!("  [scan failed] {name}: {e} ({added} queued before)"),
            Event::RunFinished { end, done, failed, waiting } => {
                let why = match &end {
                    RunEnd::Drained => "nothing left to do now".to_owned(),
                    RunEnd::Stopped => "stopped".to_owned(),
                    RunEnd::NeedsFix { message } => format!("STOPPED, needs a fix first: {message}"),
                    RunEnd::BackOff { until, message } => format!("STOPPED, {message}; nothing runs before {}", when(*until)),
                };
                eprintln!("[run] {done} done, {failed} failed, {waiting} waiting — {why}");
            }
        }
    }
}

fn show_queue(opts: &Options) -> Result<bool, String> {
    let items = open_store(opts)?.queue_list().map_err(|e| e.to_string())?;
    for i in &items {
        let state = match &i.state {
            QueueState::Pending { priority: true } => "first".to_owned(),
            QueueState::Pending { priority: false } => "pending".to_owned(),
            QueueState::Ignored => "ignored".to_owned(),
            QueueState::Failed { message } => format!("FAILED: {message}"),
        };
        let wait = i.waiting.as_ref().map(|w| format!("  (after {}: {})", when(w.until), w.last_error)).unwrap_or_default();
        let title = if i.title.is_empty() { "(not probed yet)" } else { &i.title };
        println!("{}  {:<12}  {state}  {title}{wait}", i.id, i.keep.to_code());
    }
    eprintln!("{} in the queue", items.len());
    Ok(true)
}

/// A unix time as local wall-clock text.
fn when(unix: i64) -> String {
    jiff::Timestamp::from_second(unix)
        .map(|t| t.to_zoned(jiff::tz::TimeZone::system()).strftime("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|_| unix.to_string())
}

/// `tubekeep ta-export`: TubeArchivist's index, read through Elasticsearch's search API, into a dump folder.
fn ta_export(opts: &Options, out: &std::path::Path) -> Result<bool, String> {
    let password =
        std::env::var("TA_ES_PASSWORD").map_err(|_| "set TA_ES_PASSWORD to Elasticsearch's password (TA's ELASTIC_PASSWORD)".to_owned())?;
    let es = tubekeep_ta::Es {
        url: opts.ta.es.clone().unwrap_or_default(),
        user: opts.ta.es_user.clone().unwrap_or_else(|| "elastic".into()),
        password,
    };
    eprintln!("[ta-export] reading {} into {}", es.url, out.display());
    let counts = tubekeep_ta::export(&es, out, &mut |index, n| {
        eprint!("\r[ta-export] {index}: {n} documents   ");
    })
    .map_err(|e| e.to_string())?;
    eprintln!();
    for (index, n) in counts {
        println!("{index:<12} {n:>8}");
    }
    Ok(true)
}

/// `tubekeep ta-import`: the dump and TA's folders into the library (docs/MIGRATION.md).
fn ta_import(opts: &Options, dump_dir: &std::path::Path) -> Result<bool, String> {
    let t = &opts.ta;
    let lib = opts.lib();
    let store = open_store(opts)?;
    let _lock = if t.dry_run { None } else { Some(RunLock::acquire(&lib.run_lock()).map_err(|e| e.to_string())?) };
    let watched_by = if t.watched_by.is_empty() {
        store.users().map_err(|e| e.to_string())?.into_iter().map(|a| a.name).collect()
    } else {
        t.watched_by.clone()
    };
    eprintln!("[ta-import] reading the dump in {}", dump_dir.display());
    let dump = tubekeep_ta::Dump::read(dump_dir).map_err(|e| e.to_string())?;
    let src = tubekeep_ta::Source { media: t.media.clone().unwrap_or_default(), cache: t.cache.clone() };
    if src.cache.is_none() {
        eprintln!("[ta-import] no --cache: thumbnails and channel art are left for the refresh to fetch");
    }
    let o = tubekeep_ta::Options {
        how: if t.copy { tubekeep_ta::How::Copy } else { tubekeep_ta::How::Link },
        dry_run: t.dry_run,
        watched_by: watched_by.clone(),
        settings: !t.no_settings,
    };
    let started = std::time::Instant::now();
    let r = tubekeep_ta::import(&dump, &src, &lib, &store, &o, &mut |line| eprintln!("[ta-import] {line}")).map_err(|e| e.to_string())?;
    let would = if t.dry_run { " (dry run: nothing written)" } else { "" };
    println!("TubeArchivist import{would}, {:.0} s", started.elapsed().as_secs_f64());
    println!("  videos in TA's index   {:>7}", r.videos);
    println!("  imported               {:>7}   {:.1} GB", r.imported, r.bytes as f64 / 1e9);
    println!("  already in the library {:>7}", r.already);
    println!("  no file on disk        {:>7}", r.missing.len());
    println!("  failed                 {:>7}", r.failed.len());
    println!("  gone from YouTube      {:>7}", r.gone);
    println!("  subtitles              {:>7}   ({} listed but missing)", r.subtitles, r.subtitles_missing);
    println!("  thumbnails             {:>7}   ({} missing: the refresh fetches them)", r.thumbnails, r.thumbnails_missing);
    println!("  comments               {:>7}   on {} videos", r.comments, r.comment_videos);
    if r.comments_orphaned.0 > 0 {
        println!(
            "  comments skipped       {:>7}   on {} videos not coming over (deleted in TA, or no file)",
            r.comments_orphaned.1, r.comments_orphaned.0
        );
    }
    println!("  SponsorBlock lists     {:>7}", r.sponsorblock);
    println!("  playlists              {:>7}", r.playlists);
    match r.custom_playlists {
        (0, 0) => {}
        (n, 0) => println!("  custom playlists       {n:>7}   (now {}'s own)", watched_by.first().map_or("", String::as_str)),
        (n, left) => println!("  custom playlists       {n:>7}   ({left} left out: no tubekeep user to own them; pass --watched-by)"),
    }
    if watched_by.is_empty() {
        println!(
            "  watched                {:>7}   NOT imported: no tubekeep user yet (create one, or pass --watched-by)",
            r.watched_unassigned
        );
    } else {
        println!("  watched                {:>7}   for {}", r.watched, watched_by.join(", "));
    }
    println!("  channels               {:>7}   ({} pieces of channel art)", r.channels, r.channel_art);
    println!("  subscriptions          {:>7}", r.subscriptions);
    println!("  queue: pending         {:>7}", r.pending);
    println!("  queue: ignored         {:>7}", r.ignored);
    for l in &r.settings {
        println!("  setting: {l}");
    }
    for l in &r.strays {
        println!("  left alone: {l}");
    }
    for id in r.missing.iter().take(20) {
        println!("  no file: {id}");
    }
    for (id, why) in &r.failed {
        println!("  failed: {id}: {why}");
    }
    Ok(r.failed.is_empty())
}

fn rebuild(opts: &Options) -> Result<bool, String> {
    eprintln!("[rebuild] scanning {}", opts.library.display());
    let lib = Library::new(&opts.library);
    let (entries, notes) = lib.scan().map_err(|e| e.to_string())?;
    for n in &notes {
        eprintln!("          note: {n}");
    }
    let (playlists, bad) = lib.load_playlists().map_err(|e| e.to_string())?;
    for b in &bad {
        eprintln!("          note: playlist file skipped: {b}");
    }
    let store = open_store(opts)?;
    store.rebuild(&entries).map_err(|e| e.to_string())?;
    store.playlists_rebuild(&playlists).map_err(|e| e.to_string())?;
    eprintln!("[rebuild] {} videos and {} playlists indexed, {} notes", entries.len(), playlists.len(), notes.len() + bad.len());
    // The transcript index (`full:` search) follows the subtitle files: only what is new or changed is read.
    match tubekeep_jobs::index_transcripts(&lib, &store, &|| false) {
        Ok(r) => {
            eprintln!(
                "[rebuild] transcripts: {} tracks read ({} lines), {} up to date, {} dropped",
                r.indexed, r.lines, r.unchanged, r.dropped
            );
            for f in &r.failed {
                eprintln!("          note: transcript not read: {f}");
            }
        }
        Err(e) => eprintln!("[rebuild] transcripts: {e}"),
    }
    // A rebuild never erases user state; this restores it when the database itself was lost.
    match store.read_state_file(&opts.state_file()).map_err(|e| e.to_string())? {
        Some(i) => {
            eprintln!("[rebuild] state file merged: {} user rows, {} queue rows, {} subscriptions", i.user_rows, i.queue_rows, i.sub_rows)
        }
        None => eprintln!("[rebuild] no state file at {} (nothing to merge)", opts.state_file().display()),
    }
    Ok(true)
}

fn list(opts: &Options, query: Option<&str>) -> Result<bool, String> {
    let store = open_store(opts)?;
    let rows = match query {
        Some(q) => store.search(q),
        None => store.list(),
    }
    .map_err(|e| e.to_string())?;
    for r in &rows {
        println!(
            "{}  {}  {:<12}  {:>8}  {} — {}{}{}",
            r.id,
            r.upload_date.as_deref().unwrap_or("????-??-??"),
            r.keep.to_code(),
            r.duration_s.map(clock).unwrap_or_default(),
            r.channel_name,
            r.title,
            if r.media.is_none() { "  [no file]" } else { "" },
            match r.availability {
                Availability::Public | Availability::Unlisted => String::new(),
                a => format!("  [{}]", a.as_str()),
            },
        );
    }
    eprintln!("{} videos", rows.len());
    Ok(true)
}

fn human(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    format!("{v:.1} {}", UNITS[u])
}

fn clock(s: u64) -> String {
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn parses_commands() {
        let (c, o) = parse_args(args("add https://youtu.be/jNQXAC9IVRw --keep watch-later:3 --library /lib")).expect("ok");
        assert!(
            matches!(c, Command::Add { ref targets, keep: Keep::WatchLater { delete_after_watched_days: 3 }, priority: false, run: true, audio_only: false } if targets.len() == 1)
        );
        assert!(matches!(
            parse_args(args("add jNQXAC9IVRw --now --queue-only")).expect("ok").0,
            Command::Add { priority: true, run: false, .. }
        ));
        assert!(matches!(parse_args(args("run")).expect("ok").0, Command::Run));
        assert!(matches!(parse_args(args("config")).expect("ok").0, Command::Config(ConfigCmd::Show)));
        assert!(
            matches!(parse_args(args("config set downloads.comments.max 3000")).expect("ok").0, Command::Config(ConfigCmd::Set { ref key, ref value }) if key == "downloads.comments.max" && value == "3000")
        );
        assert!(parse_args(args("config set onlykey")).is_err());
        assert_eq!(o.library, PathBuf::from("/lib"));
        assert_eq!(o.db(), PathBuf::from("/lib/.tubekeep/index.db"));
        let (_, o) = parse_args(args("ls --js-runtime quickjs:/usr/bin/qjs --no-fetch-solver")).expect("ok");
        assert_eq!(o.ytdlp.js_runtime, JsRuntime::QuickJs { path: Some("/usr/bin/qjs".into()) });
        assert!(!o.ytdlp.fetch_solver);
        assert!(parse_args(args("add")).is_err());
        assert!(parse_args(args("add https://vimeo.com/1")).is_err());
        assert!(parse_args(args("ls --keep forever")).is_err());
        assert!(parse_args(args("frobnicate")).is_err());
        assert!(matches!(parse_args(args("search two words")).expect("ok").0, Command::Search(ref q) if q == "two words"));
        assert!(matches!(parse_args(args("refresh")).expect("ok").0, Command::Refresh(ref v) if v.is_empty()));
        assert!(matches!(parse_args(args("refresh https://youtu.be/jNQXAC9IVRw")).expect("ok").0, Command::Refresh(ref v) if v.len() == 1));
        assert!(matches!(parse_args(args("history jNQXAC9IVRw")).expect("ok").0, Command::History(_)));
        let (c, o) = parse_args(args("serve --listen 0.0.0.0:9000 --auth proxy --proxy-admin a --proxy-admin b")).expect("ok");
        assert!(matches!(c, Command::Serve));
        assert_eq!((o.listen.port(), o.admins.len(), o.auth_proxy), (9000, 2, true));
        assert!(parse_args(args("serve --dev-user x")).is_err(), "proxy flags need --auth proxy");
        assert!(!parse_args(args("serve")).expect("ok").1.auth_proxy, "login is the default");
        assert!(
            matches!(parse_args(args("user add kim --admin")).expect("ok").0, Command::User(UserCmd::Add { ref name, admin: true }) if name == "kim")
        );
        assert!(matches!(parse_args(args("user admin kim off")).expect("ok").0, Command::User(UserCmd::Admin { on: false, .. })));
        assert!(parse_args(args("user add")).is_err());
        assert!(
            matches!(parse_args(args("delete jNQXAC9IVRw --ignore")).expect("ok").0, Command::Delete { ignore: true, ref ids } if ids.len() == 1)
        );
        assert!(parse_args(args("delete")).is_err());
        assert!(
            matches!(parse_args(args("token add kim firefox laptop")).expect("ok").0, Command::Token(TokenCmd::Add { ref label, .. }) if label == "firefox laptop")
        );
        assert!(matches!(parse_args(args("token rm 3")).expect("ok").0, Command::Token(TokenCmd::Remove(3))));
        assert!(matches!(
            parse_args(args("token add kim laptop --scope queue")).expect("ok").0,
            Command::Token(TokenCmd::Add { scope: tubekeep_server::TokenScope::Queue, .. })
        ));
        assert!(parse_args(args("token add kim laptop --scope root")).is_err());
        assert_eq!(parse_args(args("serve --auth proxy --trusted-proxy 10.88.0.0/16")).expect("ok").1.trusted.len(), 1);
        assert!(parse_args(args("serve --trusted-proxy 10.88.0.0/16")).is_err(), "proxy flags need --auth proxy");
        assert!(parse_args(args("token add kim")).is_err(), "a label is required");
        assert!(parse_args(args("user admin kim maybe")).is_err());
        assert!(parse_args(args("history")).is_err());
        assert!(parse_args(args("refresh https://www.youtube.com/@jawed")).is_err());
    }

    #[test]
    fn formats() {
        assert_eq!(human(1536), "1.5 KiB");
        assert_eq!(clock(19), "0:19");
        assert_eq!(clock(3725), "1:02:05");
    }

    #[test]
    fn the_index_moves_to_the_state_folder_once_and_safely() {
        let base = std::env::temp_dir().join(format!("tubekeep-state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (root, state) = (base.join("library"), base.join("ssd"));
        std::fs::create_dir_all(root.join(".tubekeep")).expect("dirs");
        let at_home = Library::with_state(&root, root.join(".tubekeep"));
        let old = Store::open(&at_home.index_db()).expect("old index");
        old.user_add("someone", "hash", true, "2026-12-19T00:00:00Z").expect("a user");
        drop(old);

        let moved = Library::with_state(&root, &state);
        // A copy cut short by an earlier start: never opened, redone.
        std::fs::create_dir_all(&state).expect("ssd");
        std::fs::write(tubekeep_store::partial_path(&moved.index_db()), b"half a copy").expect("partial");
        // …and 0.1.10's way of being cut short: half a copy under the final name, the note not written.
        std::fs::write(moved.index_db(), b"half a copy").expect("half");
        adopt_state_in(&moved, None).expect("moved");
        assert!(!tubekeep_store::partial_path(&moved.index_db()).exists(), "the partial copy is gone");
        let aside: Vec<_> = std::fs::read_dir(&state)
            .expect("ssd")
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("index.db.incomplete-"))
            .collect();
        assert_eq!(aside.len(), 1, "the cut-short copy is kept aside, not opened");
        let new = Store::open(&moved.index_db()).expect("new index");
        assert_eq!(new.users().expect("users").len(), 1, "what the old index held is there");
        assert!(!moved.library_index_db().exists() && root.join(".tubekeep/index.db.moved").exists(), "the old one is kept, renamed");
        adopt_state_in(&moved, None).expect("a second start changes nothing");

        // Started without the variable: refused, never a fresh empty index.
        let plain = Library::new(&root);
        if !plain.state_elsewhere() {
            let e = adopt_state_in(&plain, None).expect_err("refused");
            assert!(e.contains("TUBEKEEP_STATE") && e.contains("ssd"), "{e}");
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn the_move_page_answers_while_the_index_moves_and_frees_the_port() {
        use std::io::Read;
        let partial = std::env::temp_dir().join(format!("tubekeep-movepage-{}", std::process::id()));
        std::fs::write(&partial, vec![0u8; 3 << 20]).expect("partial");
        let addr = std::net::TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).expect("a free port");
        let page = MovePage::start(addr, partial.clone(), 10 << 20);
        let mut answer = String::new();
        let mut conn = std::net::TcpStream::connect(addr).expect("connect");
        conn.write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n").expect("ask");
        conn.read_to_string(&mut answer).expect("answer");
        assert!(answer.starts_with("HTTP/1.1 503") && answer.contains("Retry-After: 30"), "{answer}");
        assert!(answer.contains("<b>3 MB</b> of about 10 MB") && answer.contains("about 30 %"), "{answer}");
        drop(page);
        std::net::TcpListener::bind(addr).expect("the port is free again for the real server");
        let _ = std::fs::remove_file(&partial);
    }
}
