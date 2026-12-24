//! The only crate that knows yt-dlp: its flags, its JSON and its error text.
//!
//! yt-dlp is spawned as a separate program (pinned in the Docker image together with yt-dlp-ejs, quickjs-ng and ffmpeg; never vendored). When
//! YouTube changes and yt-dlp breaks, the fix is a yt-dlp update; the [`YtError`] enum makes that failure
//! one clear, typed message instead of a queue full of mysterious errors.
//!
//! Two operations:
//! - [`YtDlp::probe`]: `yt-dlp -J` → [`Probe`] (the raw JSON plus a typed [`VideoInfo`] view of it);
//! - [`YtDlp::download`]: everything for one video into a work directory, reporting [`Progress`].
//!   Moving the files into the library is `tubekeep-files`' job, not this crate's.

use serde_json::Value;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;
use tubekeep_core::{Availability, CommentLimits, DownloadSettings, Dubs, VideoKind, YtChannelId, YtVideoId};

mod error;
mod info;
mod listing;
pub use error::{CookieReason, Retry, YtError, classify};
pub use info::{AudioDub, SubTrack, VideoInfo};
pub use listing::{Listed, Listing};

/// Which JavaScript engine yt-dlp uses to solve YouTube's challenges. Without one, YouTube hides most
/// formats ("n challenge solving failed").
///
/// Default **QuickJS** (quickjs-ng, ~200 KiB): far smaller than deno, and enough for yt-dlp's challenges.
/// yt-dlp enables only deno by default, so the choice is always passed explicitly (`--no-js-runtimes
/// --js-runtimes <name>[:path]`): the runtime in use never depends on what happens to be installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JsRuntime {
    QuickJs { path: Option<PathBuf> },
    Deno { path: Option<PathBuf> },
    Node { path: Option<PathBuf> },
}

impl JsRuntime {
    fn arg(&self) -> String {
        let (name, path) = match self {
            JsRuntime::QuickJs { path } => ("quickjs", path),
            JsRuntime::Deno { path } => ("deno", path),
            JsRuntime::Node { path } => ("node", path),
        };
        match path {
            Some(p) => format!("{name}:{}", p.display()),
            None => name.to_owned(),
        }
    }
}

/// How to run yt-dlp.
#[derive(Debug, Clone)]
pub struct YtDlp {
    /// The program; `yt-dlp` from `PATH` by default.
    pub program: PathBuf,
    pub js_runtime: JsRuntime,
    /// Let yt-dlp fetch its challenge-solver script from GitHub at run time (`--remote-components
    /// ejs:github`). Not needed when the `yt-dlp-ejs` package is installed next to yt-dlp — the better choice
    /// in the Docker image, since then nothing is fetched at run time.
    pub fetch_solver: bool,
    /// A Netscape cookies file, for age-gated or members-only videos. Used only while the file exists (the
    /// server points this at `<library>/.tubekeep/cookies.txt`, which Settings → Cookies uploads or removes).
    /// yt-dlp writes rotated cookies back into it, as TA does with its stored cookie.
    pub cookies: Option<PathBuf>,
    /// Without a cookies file: a cookie jar of tubekeep's own, so consecutive calls look like one visitor
    /// rather than a new one each time. Started afresh when older than [`SESSION_COOKIES_MAX_AGE`] (TA's
    /// `cookie_temp`: 30 minutes).
    pub session_cookies: Option<PathBuf>,
    /// yt-dlp's cache (`--cache-dir`): the player script, its solved challenges, tokens. Without one yt-dlp asks
    /// YouTube for the ~2.5 MB player script again at every call, which no real client does; TA keeps it in
    /// `/cache/ytdlp`. The server points this at `<library>/.tubekeep/yt-dlp-cache`.
    pub cache_dir: Option<PathBuf>,
    /// Where tubekeep's own yt-dlp plugin lives (`--plugin-dirs`): the PO-token provider that asks the server,
    /// which asks a browser running the extension ([`PotBroker`]).
    pub plugin_dir: Option<PathBuf>,
    /// The server's PO-token broker, when it runs.
    pub pot: Option<PotBroker>,
}

/// The server's PO-token broker as yt-dlp's plugin reaches it: a local address and a key made at start. The
/// tokens themselves are minted by YouTube's own code in a browser running the extension (docs/YOUTUBE.md).
#[derive(Debug, Clone)]
pub struct PotBroker {
    /// `http://127.0.0.1:<port>/pot`
    pub url: String,
    pub key: String,
    /// Unix seconds of the last time a browser asked for work: the `mweb` client (which needs a token) is only
    /// added while one did so lately, or every video would cost a player request for nothing.
    pub browser_seen: std::sync::Arc<std::sync::atomic::AtomicI64>,
}

/// Where the Docker image keeps the bgutil PO-token plugin, apart from yt-dlp so it loads only when
/// `downloads.pot_provider_url` is set (it would otherwise try its default 127.0.0.1:4416 at every token request).
pub const BGUTIL_PLUGIN_DIRS: &str = "/usr/local/share/tubekeep/bgutil-plugins";

/// A browser counts as ready for this long after it last asked the broker for work (it asks every ~25 s).
pub const POT_BROWSER_FRESH_SECS: i64 = 90;

impl PotBroker {
    pub fn new(url: String, key: String) -> PotBroker {
        PotBroker { url, key, browser_seen: std::sync::Arc::default() }
    }
    /// Whether a browser is standing by to mint tokens.
    pub fn browser_ready(&self) -> bool {
        let seen = self.browser_seen.load(std::sync::atomic::Ordering::Relaxed);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        seen > 0 && now - seen <= POT_BROWSER_FRESH_SECS
    }
}

/// How long the session cookie jar is reused (TA: `cookie_temp` expires after 30 minutes).
pub const SESSION_COOKIES_MAX_AGE: Duration = Duration::from_secs(30 * 60);

impl Default for YtDlp {
    fn default() -> Self {
        YtDlp {
            program: "yt-dlp".into(),
            js_runtime: JsRuntime::QuickJs { path: None },
            fetch_solver: true,
            cookies: None,
            session_cookies: None,
            cache_dir: None,
            plugin_dir: None,
            pot: None,
        }
    }
}

impl YtDlp {
    /// The cookie file for the next call: the user's if it exists, else the session jar (a stale jar is
    /// removed first, so yt-dlp starts a fresh one), else none.
    pub fn cookie_file(&self) -> Option<PathBuf> {
        if let Some(c) = &self.cookies
            && c.is_file()
        {
            return Some(c.clone());
        }
        let jar = self.session_cookies.as_ref()?;
        let stale =
            std::fs::metadata(jar).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().unwrap_or_default() > SESSION_COOKIES_MAX_AGE);
        if stale {
            let _ = std::fs::remove_file(jar);
        }
        if let Some(dir) = jar.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        Some(jar.clone())
    }

    /// When yt-dlp says the cookies file is stale ("The provided YouTube account cookies are no longer valid": the
    /// browser they came from has rotated them), the file is moved aside (`cookies.txt.rotated-<unix time>`) and
    /// `true` returned: the caller tries once more without it, on yt-dlp's own session jar as TA does without
    /// cookies. Stale cookies are worse than none: YouTube answers them with the "confirm you're not a bot" wall.
    pub fn set_aside_rotated_cookies(&self, stderr: &str) -> bool {
        let Some(c) = self.cookies.as_ref().filter(|c| c.is_file()) else { return false };
        if !stderr.to_lowercase().contains("cookies are no longer valid") {
            return false;
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let aside = c.with_file_name(format!("{}.rotated-{now}", c.file_name().and_then(|n| n.to_str()).unwrap_or("cookies.txt")));
        let moved = std::fs::rename(c, &aside).is_ok();
        tubekeep_core::problems::report(
            "yt-dlp",
            if moved {
                format!(
                    "YouTube no longer accepts the cookies file (rotated in the browser): moved to {}; going on without cookies",
                    aside.display()
                )
            } else {
                format!("YouTube no longer accepts the cookies file {}, and it could not be moved aside", c.display())
            },
            Vec::new(),
        );
        moved
    }

    /// Arguments added to every call.
    fn common_args(&self) -> Vec<String> {
        let mut a = vec!["--no-js-runtimes".to_owned(), "--js-runtimes".to_owned(), self.js_runtime.arg()];
        if self.fetch_solver {
            a.extend(["--remote-components".to_owned(), "ejs:github".to_owned()]);
        }
        if let Some(d) = &self.cache_dir {
            a.extend(["--cache-dir".to_owned(), d.display().to_string()]);
        }
        if let Some(d) = &self.plugin_dir {
            a.extend(["--plugin-dirs".to_owned(), d.display().to_string()]);
        }
        if let Some(p) = &self.pot {
            a.extend(["--extractor-args".to_owned(), format!("youtubepot-tubekeep:base_url={};key={}", p.url, p.key)]);
            if p.browser_ready() {
                // mweb gives every format (AV1, VP9 and the rest), with or without cookies, once each stream
                // request carries a token; the default clients stay first. `fetch_pot=always`: every request that
                // can carry a token gets one, the player request too, not only where a client requires it. A
                // token made by YouTube's own code in a real browser is what an anonymous client lacks when
                // YouTube asks it to prove it is not a bot.
                a.extend(["--extractor-args".to_owned(), "youtube:player_client=default,mweb;fetch_pot=always".to_owned()]);
            }
        }
        // A second between two requests within one call (the page, the API, each comment page): a real client
        // does not fire them back to back. On top of the pauses between calls.
        a.extend(["--sleep-requests".to_owned(), "1".to_owned()]);
        a
    }

    /// yt-dlp with `args` after the common ones. yt-dlp keeps only the LAST `--extractor-args` of each
    /// extractor, so all of them are merged into one per extractor here (the comment limits and the client
    /// choice are both `youtube:`).
    fn command_with(&self, args: impl IntoIterator<Item = String>) -> Command {
        let mut c = Command::new(&self.program);
        c.args(merge_extractor_args(self.common_args().into_iter().chain(args)));
        c.stdin(Stdio::null());
        c
    }
}

/// Folds every `--extractor-args KEY:a=1` pair into one per KEY (`KEY:a=1;b=2`), at the first one's place.
pub fn merge_extractor_args(args: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut slots: Vec<(String, usize)> = Vec::new();
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        if a != "--extractor-args" {
            out.push(a);
            continue;
        }
        let Some(v) = it.next() else {
            out.push(a);
            break;
        };
        let Some((key, vals)) = v.split_once(':') else {
            out.extend([a, v]);
            continue;
        };
        let key = key.to_lowercase();
        match slots.iter().find(|(k, _)| *k == key) {
            Some((_, i)) => {
                out[*i].push(';');
                out[*i].push_str(vals);
            }
            None => {
                out.push(a);
                slots.push((key.clone(), out.len()));
                out.push(format!("{key}:{vals}"));
            }
        }
    }
    out
}

/// `yt-dlp -J` for one video: the complete JSON (kept verbatim as the archive's source of truth) and the
/// typed fields tubekeep acts on.
#[derive(Debug, Clone)]
pub struct Probe {
    pub json: Value,
    pub info: VideoInfo,
}

/// What to fetch for one video, decided from its [`Probe`] before anything is downloaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadPlan {
    pub video: YtVideoId,
    /// Manual subtitle languages to keep (all of them; includes `live_chat` for streams).
    pub manual_langs: Vec<String>,
    /// Automatic-caption languages to keep: the video's own language and the extra languages of the settings,
    /// each only where no manual track exists in that language (yt-dlp writes one file per language).
    pub auto_langs: Vec<String>,
    /// Those of `auto_langs` that are YouTube's machine translations of the video's own automatic captions (a
    /// language the video is not in): the requests YouTube rate-limits first, and derived from the original track,
    /// so they can wait (see [`DownloadPlan::without_translations`]).
    pub translated_langs: Vec<String>,
    /// Dubs to keep next to the original audio (yt-dlp `language` codes), as the settings choose them.
    pub dub_langs: Vec<String>,
    /// The probe's JSON saved to a file: the download loads it (`--load-info-json`) instead of asking YouTube
    /// again, which halves the page loads per video. yt-dlp itself goes back to the URL when the saved stream
    /// addresses no longer work.
    pub info_json: Option<PathBuf>,
    pub settings: DownloadSettings,
    /// From the probe: lets a video with few comments keep all of them, replies included.
    pub comment_count: Option<u64>,
    /// Only the best audio stream: no video is fetched and nothing is merged (podcasts, music).
    pub audio_only: bool,
    /// The resolution limit applied because the video is long (already in `settings.format_sort`).
    pub long_cap: Option<u32>,
    /// The video is long and the settings keep long videos as audio only.
    pub long_audio: bool,
}

/// The height a `-S` string limits to (`res:1080`), if any.
fn sort_res(sort: &str) -> Option<u32> {
    sort.split(',').find_map(|t| t.trim().strip_prefix("res:").and_then(|n| n.parse().ok()))
}

/// Is the video longer than the settings' limit for long videos?
fn is_long(duration_seconds: Option<u64>, s: &DownloadSettings) -> bool {
    s.long_video_minutes > 0 && duration_seconds.is_some_and(|d| d > u64::from(s.long_video_minutes) * 60)
}

/// The limit for this video by its length, when it is lower than what the sort order already asks.
pub fn long_video_cap(duration_seconds: Option<u64>, s: &DownloadSettings) -> Option<u32> {
    (is_long(duration_seconds, s)
        && !s.long_video_audio_only
        && s.long_video_max_height > 0
        && sort_res(&s.format_sort).is_none_or(|r| r > s.long_video_max_height))
    .then_some(s.long_video_max_height)
}

/// `sort` with its resolution limit set to `cap` (the other keys kept, in order).
fn with_res(sort: &str, cap: u32) -> String {
    let mut keys: Vec<String> =
        sort.split(',').map(str::trim).filter(|t| !t.is_empty() && !t.starts_with("res:")).map(str::to_owned).collect();
    keys.push(format!("res:{cap}"));
    keys.join(",")
}

/// What an audio-only download asks for: AAC in M4A where YouTube has it (plays everywhere), else the best audio.
pub const AUDIO_ONLY_FORMAT: &str = "bestaudio[ext=m4a]/bestaudio/best";

impl DownloadPlan {
    /// Chooses the subtitle tracks from what the video offers: every manual track, and automatic captions
    /// as the settings say.
    pub fn new(video: &YtVideoId, info: &VideoInfo, mut settings: DownloadSettings) -> DownloadPlan {
        let long_cap = long_video_cap(info.duration_seconds, &settings);
        let settings_long_audio = settings.long_video_audio_only && is_long(info.duration_seconds, &settings);
        if let Some(cap) = long_cap {
            settings.format_sort = with_res(&settings.format_sort, cap);
        }
        // The video's own language counts as asked for: its subtitles are the ones closest to what is said.
        let own: Vec<&str> = info.language.iter().chain(&info.original_audio).map(|l| base_lang(l)).collect();
        let keep = |l: &str| {
            l == "live_chat"
                || settings.subtitle_langs.is_empty()
                || own.iter().any(|o| o.eq_ignore_ascii_case(base_lang(l)))
                || settings.subtitle_langs.iter().any(|w| w.trim().eq_ignore_ascii_case(l) || w.trim().eq_ignore_ascii_case(base_lang(l)))
        };
        let manual_langs: Vec<String> = info.manual_subs.iter().map(|t| t.lang.clone()).filter(|l| keep(l)).collect();
        let has_manual = |l: &str| manual_langs.iter().any(|m| base_lang(m) == base_lang(l));
        let mut auto_langs: Vec<String> = Vec::new();
        let mut translated_langs: Vec<String> = Vec::new();
        if settings.auto_captions_original_language {
            auto_langs.extend(info.original_auto_caption_langs().into_iter().filter(|l| !has_manual(l)));
        }
        for want in &settings.auto_caption_langs {
            let want = want.trim();
            if want.is_empty() || has_manual(want) || auto_langs.iter().any(|l| base_lang(l) == base_lang(want)) {
                continue;
            }
            // The exact code first (`pt-BR`), else the first track of that language (`zh` → `zh-Hans`).
            let track = info.auto_subs.iter().find(|t| t.lang.eq_ignore_ascii_case(want)).or_else(|| {
                info.auto_subs.iter().find(|t| base_lang(&t.lang).eq_ignore_ascii_case(base_lang(want)) && !t.lang.ends_with("-orig"))
            });
            if let Some(t) = track {
                if !own.iter().any(|o| o.eq_ignore_ascii_case(base_lang(&t.lang))) {
                    translated_langs.push(t.lang.clone());
                }
                auto_langs.push(t.lang.clone());
            }
        }
        let dub_langs = pick_dubs(info, &settings);
        DownloadPlan {
            video: video.clone(),
            manual_langs,
            auto_langs,
            translated_langs,
            dub_langs,
            info_json: None,
            settings,
            comment_count: info.comment_count,
            audio_only: false,
            long_cap,
            long_audio: settings_long_audio,
        }
    }

    /// The plan with its resolution limited to `height` (yt-dlp's `res`: the smaller side), whatever the
    /// settings and the video's length say: a replacement of a kept file asks for exactly this.
    pub fn capped_at(mut self, height: u32) -> DownloadPlan {
        self.settings.format_sort = with_res(&self.settings.format_sort, height);
        self.long_cap = Some(height);
        self.long_audio = false;
        self
    }

    /// The plan without the machine-translated captions: what a download fetches. The translations come later,
    /// a few videos a night, with the refresh ([`DownloadPlan::wanted_tracks`] still names them).
    pub fn without_translations(mut self) -> DownloadPlan {
        self.auto_langs.retain(|l| !self.translated_langs.contains(l));
        self
    }

    /// Every track the settings want of this video, as stored labels: `es` (manual) and `fr.auto` (automatic;
    /// `fr-orig` is stored as `fr`).
    /// Live chat is not a track here (it is fetched with the download only).
    pub fn wanted_tracks(&self) -> Vec<String> {
        let manual = self.manual_langs.iter().filter(|l| *l != "live_chat").cloned();
        manual.chain(self.auto_langs.iter().chain(&self.translated_langs).map(|l| format!("{}.auto", l.trim_end_matches("-orig")))).fold(
            Vec::new(),
            |mut v, t| {
                if !v.contains(&t) {
                    v.push(t);
                }
                v
            },
        )
    }

    /// The `-f` value: the settings' format, with the chosen dubs merged in as extra audio streams when its first
    /// choice merges (`bv*+ba`); the plain format stays as the fallback, so a dub that fails to match never
    /// stops the download.
    fn format(&self) -> String {
        let f = &self.settings.format;
        let first = f.split('/').next().unwrap_or(f);
        if self.dub_langs.is_empty() || !first.contains('+') {
            return f.clone();
        }
        let extra: String = self.dub_langs.iter().map(|l| format!("+ba[language={l}]")).collect();
        format!("{first}{extra}/{f}")
    }

    /// The pause before each caption file when there are several (`--sleep-subtitles`). Caption files in a row are
    /// what YouTube rate-limits first (HTTP 429, translated auto captions soonest), so they are spaced like TA does:
    /// TA fetches one track at a time with its whole `sleep_interval` pause (10 s ± 50 %) between two. Here half
    /// the configured pause, at least 2 s: 30 s gives 15 s per track, a minute and a half for six.
    fn subtitle_sleep(&self, tracks: usize) -> Option<u32> {
        (tracks > 1).then(|| (self.settings.pause_seconds / 2).max(2))
    }

    /// The arguments to fetch only this plan's subtitle tracks, from its saved JSON ([`info_json`](Self::info_json),
    /// which it needs: no page load), into `work_dir`. Spaced out like at a download.
    pub fn subtitle_args(&self, work_dir: &Path, cookies: Option<&Path>) -> Vec<String> {
        let langs: Vec<&str> = self.manual_langs.iter().chain(&self.auto_langs).map(String::as_str).collect();
        let mut a: Vec<String> = vec![
            "--skip-download".into(),
            "--no-colors".into(),
            "-o".into(),
            format!("{}/%(id)s.%(ext)s", work_dir.display()),
            "--write-subs".into(),
            "--sub-format".into(),
            "json3/srv3/vtt/best".into(),
            "--sub-langs".into(),
            langs.join(","),
        ];
        if !self.auto_langs.is_empty() {
            a.push("--write-auto-subs".into());
        }
        if let Some(secs) = self.subtitle_sleep(langs.len()) {
            a.extend(["--sleep-subtitles".into(), secs.to_string()]);
        }
        if let Some(c) = cookies {
            a.extend(["--cookies".into(), c.display().to_string()]);
        }
        match &self.info_json {
            Some(p) => a.extend(["--load-info-json".into(), p.display().to_string()]),
            None => a.push(watch_url(&self.video)),
        }
        a
    }

    /// Whether tubekeep puts the chapters, tags, cover and subtitles into the file itself, in one pass after the
    /// download (an MKV video), rather than yt-dlp step by step (audio files, MP4).
    pub fn bundles(&self) -> bool {
        !self.audio_only && self.settings.container == tubekeep_core::Container::Mkv
    }

    /// The full argument list for the download (without the program and `common_args`).
    pub fn args(&self, work_dir: &Path, cookies: Option<&Path>) -> Vec<String> {
        let s = &self.settings;
        let mut a: Vec<String> = vec![
            "--no-playlist".into(),
            "--newline".into(),
            "--no-colors".into(),
            // One JSON object per progress tick, tagged so it cannot be confused with other output.
            "--progress-template".into(),
            // The progress and the stream it belongs to (yt-dlp fetches video and audio one after the other).
            format!("download:{PROGRESS_TAG}[%(progress)j,%(info.{{format_id,vcodec,acodec,height}})j]"),
            "--progress-template".into(),
            // The steps after the streams are in (merging, embedding): minutes for a long video, otherwise silent.
            format!(
                "postprocess:{PROGRESS_TAG}[{{\"status\":\"%(progress.status)s\",\"postprocessor\":\"%(progress.postprocessor)s\"}},{{}}]"
            ),
            "-o".into(),
            format!("{}/%(id)s.%(ext)s", work_dir.display()),
            "-f".into(),
            if self.audio_only { AUDIO_ONLY_FORMAT.into() } else { self.format() },
            "--write-info-json".into(),
            "--write-description".into(),
            "--write-thumbnail".into(),
        ];
        // An MKV video gets its chapters, tags, cover and subtitles from tubekeep in one pass after the download
        // (tubekeep_jobs `bundle`): yt-dlp's own steps would each rewrite the whole file.
        if !self.bundles() {
            a.push("--embed-chapters".into());
        }
        if s.embed_metadata && !self.bundles() {
            a.extend(["--embed-metadata".into(), "--embed-thumbnail".into()]);
            // The whole info.json as an attachment: Matroska only (yt-dlp skips it with a warning elsewhere).
            if !self.audio_only && s.container == tubekeep_core::Container::Mkv {
                a.push("--embed-info-json".into());
            }
        }
        // Audio only: `-x` keeps the stream as it is (no re-encoding) in its own audio container, so the file is
        // .m4a or .opus, never a .webm that could be mistaken for a video.
        if self.audio_only {
            a.push("-x".into());
        }
        // Video choices (merging, sort order, extra audio tracks) mean nothing for a single audio stream.
        if !self.audio_only {
            a.extend(["--merge-output-format".into(), s.container.ext().into()]);
            // A format that comes as one file (video and audio together) is not merged: put it in the chosen
            // container too (`-c copy`, no re-encoding), so it never waits for the background job to be remuxed.
            if s.container == tubekeep_core::Container::Mkv {
                a.extend(["--remux-video".into(), "mkv".into()]);
            }
            if !s.format_sort.is_empty() {
                a.extend(["-S".into(), s.format_sort.clone()]);
            }
            if !self.dub_langs.is_empty() || s.dubs == Dubs::All {
                a.push("--audio-multistreams".into());
                // The original audio comes first (`ba` prefers it); only it is the default track, or players
                // pick a dub at random (the merge marks every track default).
                a.extend(["--postprocessor-args".into(), "Merger+ffmpeg_o:-disposition:a 0 -disposition:a:0 default".into()]);
            }
        }
        if let Some(kib) = s.rate_limit_kib {
            a.extend(["--limit-rate".into(), format!("{kib}K")]);
        }
        if let Some(kib) = s.throttled_rate_kib {
            a.extend(["--throttled-rate".into(), format!("{kib}K")]);
        }
        if let Some(url) = &s.pot_provider_url {
            a.extend(["--plugin-dirs".into(), BGUTIL_PLUGIN_DIRS.into()]);
            a.extend(["--extractor-args".into(), format!("youtubepot-bgutilhttp:base_url={url}")]);
            // The provider only helps a client that asks for tokens: mweb (every format, with tokens).
            a.extend(["--extractor-args".into(), "youtube:player_client=default,mweb".into()]);
        }
        let langs: Vec<&str> = self.manual_langs.iter().chain(&self.auto_langs).map(String::as_str).collect();
        if !langs.is_empty() {
            a.push("--write-subs".into());
            if !self.auto_langs.is_empty() {
                a.push("--write-auto-subs".into());
            }
            // Originals with timing detail first (json3/srv3), anything else otherwise.
            a.extend(["--sub-format".into(), "json3/srv3/vtt/best".into()]);
            a.extend(["--sub-langs".into(), langs.join(",")]);
            if let Some(secs) = self.subtitle_sleep(langs.len()) {
                a.extend(["--sleep-subtitles".into(), secs.to_string()]);
            }
        }
        if s.comments.max > 0 {
            a.extend(comment_args(&s.comments, s.comments.max, self.comment_count));
        }
        if let Some(c) = cookies {
            a.extend(["--cookies".into(), c.display().to_string()]);
        }
        match &self.info_json {
            Some(p) => a.extend(["--load-info-json".into(), p.display().to_string()]),
            None => a.push(watch_url(&self.video)),
        }
        a
    }
}

/// A comment pass to run with a metadata call: the limits, the cap for this pass, the count YouTube gave.
#[derive(Debug, Clone, Copy)]
pub struct CommentPass<'a> {
    pub limits: &'a CommentLimits,
    pub cap: u32,
    pub known: Option<u64>,
}

/// yt-dlp's arguments for a comment pass capped at `cap`: the extractor limits, and a pause between requests
/// (`--sleep-requests` applies to every request of the extraction, the comment pages included).
pub fn comment_args(limits: &CommentLimits, cap: u32, known: Option<u64>) -> Vec<String> {
    let mut a = vec!["--write-comments".to_owned(), "--extractor-args".to_owned(), limits.extractor_value(cap, known)];
    if limits.pause_ms > 0 {
        a.extend(["--sleep-requests".to_owned(), format!("{:.3}", f64::from(limits.pause_ms) / 1000.0)]);
    }
    a
}

/// The marker in front of each progress line (see `--progress-template`).
const PROGRESS_TAG: &str = "tkprog ";

/// One progress report from a running download.
#[derive(Debug, Clone, PartialEq)]
pub struct Progress {
    /// `downloading`, `finished`, … as yt-dlp says it.
    pub status: String,
    pub downloaded_bytes: u64,
    /// Exact or estimated total, when yt-dlp knows it.
    pub total_bytes: Option<u64>,
    /// Bytes per second.
    pub speed: Option<f64>,
    pub eta_seconds: Option<u64>,
    /// The file being written (video stream, audio stream, subtitle, …).
    pub filename: Option<String>,
    /// The format being fetched, when yt-dlp said (a merged download is one stream after the other).
    pub stream: Option<Stream>,
    /// A step after the download (`Merger`, `FFmpegEmbedSubtitle`, …) with `status` started/finished.
    pub postprocessor: Option<String>,
    /// With [`SLEEPING`]: why yt-dlp waits (its own spacing, or "as required by the site").
    pub note: Option<String>,
}

/// [`Progress::status`] of yt-dlp's "Sleeping N seconds" line: `eta_seconds` says how long.
pub const SLEEPING: &str = "sleeping";

/// Which piece of a download a progress report is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    /// A video-only stream (merged with the audio afterwards).
    Video,
    /// An audio-only stream.
    Audio,
    /// One file with both.
    VideoAudio,
    Subtitles,
    Thumbnail,
    Other,
}

/// One format of a download, as yt-dlp names it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Stream {
    pub format_id: Option<String>,
    /// `none` for an audio-only stream (yt-dlp's word).
    pub vcodec: Option<String>,
    /// `none` for a video-only stream.
    pub acodec: Option<String>,
    pub height: Option<u32>,
}

impl Progress {
    /// Parses one `--progress-template` line; `None` for any other output line.
    pub fn parse_line(line: &str) -> Option<Progress> {
        let all: Value = serde_json::from_str(line.strip_prefix(PROGRESS_TAG)?).ok()?;
        // `[progress, stream]`; a bare progress object is accepted too (older template).
        let (v, stream) = match all {
            Value::Array(mut a) if !a.is_empty() => {
                let stream = a.get(1).cloned().and_then(|s| serde_json::from_value::<Stream>(s).ok());
                (a.swap_remove(0), stream)
            }
            v @ Value::Object(_) => (v, None),
            _ => return None,
        };
        let stream = stream.filter(|s| s.format_id.is_some() || s.vcodec.is_some() || s.acodec.is_some());
        let u = |k: &str| v.get(k).and_then(Value::as_f64).map(|f| f.max(0.0) as u64);
        Some(Progress {
            status: v.get("status").and_then(Value::as_str).unwrap_or("").to_owned(),
            downloaded_bytes: u("downloaded_bytes").unwrap_or(0),
            total_bytes: u("total_bytes").or_else(|| u("total_bytes_estimate")),
            speed: v.get("speed").and_then(Value::as_f64),
            eta_seconds: u("eta"),
            filename: v.get("filename").and_then(Value::as_str).map(str::to_owned),
            stream,
            postprocessor: v.get("postprocessor").and_then(Value::as_str).filter(|p| !p.is_empty() && *p != "NA").map(str::to_owned),
            note: None,
        })
    }

    /// yt-dlp's `[download] Sleeping 15.00 seconds ...` (its spacing between subtitle files or downloads) or
    /// `... as required by the site...` (YouTube asked it to wait): a [`SLEEPING`] report; `None` for any other line.
    pub fn parse_sleep(line: &str) -> Option<Progress> {
        let rest = line.split_once("[download] Sleeping ")?.1;
        let (secs, after) = rest.split_once(" seconds")?;
        let secs: f64 = secs.trim().parse().ok()?;
        let why = after.trim().trim_end_matches('.').trim();
        Some(Progress {
            status: SLEEPING.into(),
            downloaded_bytes: 0,
            total_bytes: None,
            speed: None,
            eta_seconds: Some(secs.ceil().max(0.0) as u64),
            filename: None,
            stream: None,
            postprocessor: None,
            note: (!why.is_empty()).then(|| why.to_owned()),
        })
    }

    /// What is being fetched: from the stream's codecs (`vcodec: none` is audio; YouTube's HLS audio has no
    /// `acodec` at all), else from the file name (subtitle tracks and thumbnails carry no format).
    pub fn part(&self) -> Part {
        let has = |c: &Option<String>| c.as_deref().map(|c| c != "none");
        if let Some(s) = &self.stream {
            match (has(&s.vcodec), has(&s.acodec)) {
                (Some(false), _) => return Part::Audio,
                (Some(true), Some(false)) => return Part::Video,
                (Some(true), Some(true)) => return Part::VideoAudio,
                (Some(true), None) => return Part::Video,
                (None, Some(true)) => return Part::Audio,
                _ => {}
            }
        }
        let ext = self.filename.as_deref().and_then(|f| f.rsplit('.').next()).unwrap_or("").to_ascii_lowercase();
        match ext.as_str() {
            "vtt" | "srt" | "json3" | "srv1" | "srv2" | "srv3" | "ttml" | "ass" | "lrc" => Part::Subtitles,
            "jpg" | "jpeg" | "webp" | "png" => Part::Thumbnail,
            _ => Part::Other,
        }
    }

    /// A step after the download in words ("Putting the video and audio together"); `None` for a download report.
    pub fn step_text(&self) -> Option<String> {
        let p = self.postprocessor.as_deref()?;
        Some(
            match p {
                "Merger" => "Putting the video and audio together (no re-encoding)",
                "FFmpegEmbedSubtitle" => "Putting the subtitles into the file (the whole file is rewritten)",
                "FFmpegMetadata" => "Writing the title, chapters and tags into the file (the whole file is rewritten)",
                "EmbedThumbnail" => "Putting the cover into the file (the whole file is rewritten)",
                "FFmpegExtractAudio" => "Keeping only the audio",
                "FFmpegSubtitlesConvertor" => "Converting the subtitles",
                "SponsorBlock" | "ModifyChapters" => "Marking the SponsorBlock segments",
                "FFmpegFixupM3u8" | "FFmpegFixupM4a" | "FFmpegFixupTimestamp" | "FFmpegFixupDuration" | "FFmpegFixupStretched" => {
                    "Fixing up the file"
                }
                other => return Some(format!("Finishing the file ({other})")),
            }
            .to_owned(),
        )
    }

    /// 0.0–1.0 when the total is known.
    pub fn fraction(&self) -> Option<f64> {
        self.total_bytes.filter(|t| *t > 0).map(|t| (self.downloaded_bytes as f64 / t as f64).min(1.0))
    }
}

/// The progress of one of yt-dlp's ffmpeg steps (merge, metadata, cover, …), which report only their start and
/// end. Each copies every stream into `<id>.temp.<ext>` beside its input, so the temp file's size against the
/// input's is how far it is. The input is every media file of the work folder: the streams before the merge,
/// the merged file after it.
#[derive(Debug, Default)]
struct StepWatch {
    /// The running step: its name, the input's size, when it started.
    step: Option<(String, u64, std::time::Instant)>,
    last: Option<(std::time::Instant, u64)>,
}

impl StepWatch {
    fn see(&mut self, p: &Progress, work_dir: &Path) {
        let Some(pp) = &p.postprocessor else { return };
        self.last = None;
        self.step = (p.status == "started").then(|| (pp.clone(), media_bytes(work_dir), std::time::Instant::now()));
    }

    /// A report at most every half second while a step runs and its temp file grows.
    fn tick(&mut self, work_dir: &Path) -> Option<Progress> {
        let (pp, total, started) = self.step.as_ref()?;
        let now = std::time::Instant::now();
        if self.last.is_some_and(|(at, _)| now.duration_since(at) < Duration::from_millis(500))
            || now.duration_since(*started) < Duration::from_millis(500)
        {
            return None;
        }
        let written = temp_bytes(work_dir)?;
        let speed = match self.last {
            Some((at, before)) => Some(written.saturating_sub(before) as f64 / now.duration_since(at).as_secs_f64()),
            None => Some(written as f64 / now.duration_since(*started).as_secs_f64()),
        };
        self.last = Some((now, written));
        // The copy is about the input's size (a cover adds a little): never past 99 % before yt-dlp says done.
        let total = (*total > 0).then_some((*total).max(written + written / 100));
        let eta_seconds = match (total, speed) {
            (Some(t), Some(v)) if v > 1.0 => Some((t.saturating_sub(written) as f64 / v) as u64),
            _ => None,
        };
        Some(Progress {
            status: STEP_RUNNING.into(),
            downloaded_bytes: written,
            total_bytes: total,
            speed,
            eta_seconds,
            filename: None,
            stream: None,
            postprocessor: Some(pp.clone()),
            note: None,
        })
    }
}

/// [`Progress::status`] of a report made from the size of an ffmpeg step's output ([`StepWatch`]).
pub const STEP_RUNNING: &str = "running";

const MEDIA_EXTS: &[&str] = &["mkv", "mp4", "webm", "m4a", "opus", "mov", "m4v", "ogg", "mp3", "aac", "flac"];

fn media_ext(name: &str) -> bool {
    name.rsplit('.').next().is_some_and(|e| MEDIA_EXTS.contains(&e.to_ascii_lowercase().as_str()))
}

/// The media files of the work folder (not ffmpeg's temp file, not the `.part` of a download), in bytes.
fn media_bytes(dir: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(dir) else { return 0 };
    rd.flatten()
        .filter(|e| e.file_name().to_str().is_some_and(|n| media_ext(n) && !n.contains(".temp.")))
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .sum()
}

/// The size of the file an ffmpeg step is writing (`<id>.temp.<ext>`), when there is one.
fn temp_bytes(dir: &Path) -> Option<u64> {
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(|n| media_ext(n) && n.contains(".temp.")))
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .max()
}

/// The canonical watch URL for an id (tracking parameters never reach yt-dlp).
pub fn watch_url(id: &YtVideoId) -> String {
    format!("https://www.youtube.com/watch?v={id}")
}

/// The dubs the settings ask for. `Human` keeps only tracks YouTube names "dubbed" (people's work), never its
/// AI's "dubbed-auto" nor an unlabelled one; `All` keeps every one but audio descriptions. `dub_langs`, when set,
/// narrows either to those languages.
fn pick_dubs(info: &VideoInfo, s: &DownloadSettings) -> Vec<String> {
    let policy = s.dubs;
    wanted_dubs(info, s)
        .filter(|d| match policy {
            Dubs::Off => false,
            Dubs::Human => d.auto == Some(false),
            Dubs::All => true,
        })
        .map(|d| d.lang.clone())
        .collect()
}

/// The dubs in the languages the settings name (all when none), audio descriptions left out.
fn wanted_dubs<'a>(info: &'a VideoInfo, s: &'a DownloadSettings) -> impl Iterator<Item = &'a info::AudioDub> {
    let wanted = |lang: &str| {
        s.dub_langs.is_empty()
            || s.dub_langs.iter().any(|w| w.trim().eq_ignore_ascii_case(lang) || w.trim().eq_ignore_ascii_case(base_lang(lang)))
    };
    info.dubs.iter().filter(move |d| !d.descriptive && wanted(&d.lang))
}

/// With "made by people", the wanted dubs YouTube's answer did not label this time (the label is only on some
/// copies of a track): left out, and worth telling.
pub fn unlabelled_dubs(info: &VideoInfo, s: &DownloadSettings) -> Vec<String> {
    if s.dubs != Dubs::Human {
        return Vec::new();
    }
    wanted_dubs(info, s).filter(|d| d.auto.is_none()).map(|d| d.lang.clone()).collect()
}

/// `en-US` → `en`, `de-orig` → `de`.
fn base_lang(l: &str) -> &str {
    l.split(['-', '_']).next().unwrap_or(l)
}

impl YtDlp {
    /// Fetches the metadata of one video without downloading it.
    pub fn probe(&self, video: &YtVideoId) -> Result<Probe, YtError> {
        self.dump_json(video, &[])
    }

    /// The probe before a download: with `comments`, the same page load also fetches them, so the download can
    /// run from this JSON alone ([`DownloadPlan::info_json`]).
    pub fn probe_for_download(&self, video: &YtVideoId, comments: Option<CommentPass<'_>>) -> Result<Probe, YtError> {
        let extra = comments.map(|c| comment_args(c.limits, c.cap, c.known)).unwrap_or_default();
        let extra: Vec<&str> = extra.iter().map(String::as_str).collect();
        self.dump_json(video, &extra)
    }

    /// Like [`probe`](Self::probe), for a refresh: only the metadata matters, so a missing format (or an
    /// unsolved JS challenge, which only hides formats) must not fail it. With `comments`, the same call also
    /// fetches comments (the JSON then has a `comments` array): one page load instead of two.
    pub fn probe_metadata(&self, video: &YtVideoId, comments: Option<CommentPass<'_>>) -> Result<Probe, YtError> {
        let mut extra = vec!["--ignore-no-formats-error".to_owned()];
        if let Some(c) = comments {
            extra.extend(comment_args(c.limits, c.cap, c.known));
        }
        let extra: Vec<&str> = extra.iter().map(String::as_str).collect();
        self.dump_json(video, &extra)
    }

    fn dump_json(&self, video: &YtVideoId, extra: &[&str]) -> Result<Probe, YtError> {
        match self.dump_json_once(video, extra) {
            Err((_, stderr)) if self.set_aside_rotated_cookies(&stderr) => self.dump_json_once(video, extra).map_err(|(e, _)| e),
            r => r.map_err(|(e, _)| e),
        }
    }

    fn dump_json_once(&self, video: &YtVideoId, extra: &[&str]) -> Result<Probe, (YtError, String)> {
        let mut args: Vec<String> = ["-J", "--no-playlist"].iter().chain(extra).map(|s| (*s).to_owned()).collect();
        if let Some(ck) = self.cookie_file() {
            args.extend(["--cookies".to_owned(), ck.display().to_string()]);
        }
        args.push(watch_url(video));
        let out = self
            .command_with(args)
            .output()
            .map_err(|e| (YtError::NotInstalled(format!("{}: {e}", self.program.display())), String::new()))?;
        let stderr = String::from_utf8_lossy(&out.stderr);
        if !out.status.success() {
            return Err((failed(&format!("-J {video}"), &stderr), stderr.into_owned()));
        }
        let json: Value = serde_json::from_slice(&out.stdout)
            .map_err(|e| (YtError::BadOutput(format!("yt-dlp -J did not print JSON: {e}")), String::new()))?;
        let info = VideoInfo::from_json(&json).map_err(|e| (e, String::new()))?;
        Ok(Probe { json, info })
    }

    /// Downloads one video with every sidecar into `work_dir` (created if missing), calling `on_progress`
    /// for each progress line. On failure the error is classified from yt-dlp's own messages.
    ///
    /// `cancelled` is polled about ten times a second; when it turns true yt-dlp is killed and
    /// [`YtError::Cancelled`] returned. The partial files stay in `work_dir`, and yt-dlp resumes them on the
    /// next attempt (`.part` files are continued by default). An ffmpeg yt-dlp started (the merge) is killed
    /// with it.
    pub fn download(
        &self,
        plan: &DownloadPlan,
        work_dir: &Path,
        cancelled: &dyn Fn() -> bool,
        mut on_progress: impl FnMut(Progress),
    ) -> Result<(), YtError> {
        std::fs::create_dir_all(work_dir).map_err(|e| YtError::Io(format!("{}: {e}", work_dir.display())))?;
        let mut child = self
            .command_with(plan.args(work_dir, self.cookie_file().as_deref()))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| YtError::NotInstalled(format!("{}: {e}", self.program.display())))?;

        // Both pipes are drained on their own threads, so a chatty yt-dlp never blocks on a full pipe and
        // this thread stays free to watch `cancelled`. Progress lines come back over a channel.
        let mut stderr = child.stderr.take().ok_or_else(|| YtError::Io("no stderr pipe".into()))?;
        let err_thread = std::thread::spawn(move || {
            let mut s = String::new();
            let _ = stderr.read_to_string(&mut s);
            s
        });
        let stdout = child.stdout.take().ok_or_else(|| YtError::Io("no stdout pipe".into()))?;
        let (tx, rx) = mpsc::channel();
        let out_thread = std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Some(p) = Progress::parse_line(&line).or_else(|| Progress::parse_sleep(&line))
                    && tx.send(p).is_err()
                {
                    break;
                }
            }
        });

        // yt-dlp says nothing while its ffmpeg steps run (each rewrites the whole file): their progress is read
        // from the size of the file ffmpeg is writing.
        let mut watch = StepWatch::default();
        let status = loop {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(p) => {
                    watch.see(&p, work_dir);
                    on_progress(p);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if let Some(p) = watch.tick(work_dir) {
                        on_progress(p);
                    }
                }
                // stdout closed: yt-dlp is exiting; wait for it below.
                Err(mpsc::RecvTimeoutError::Disconnected) => break child.wait().map_err(|e| YtError::Io(e.to_string()))?,
            }
            if cancelled() {
                // The ffmpeg yt-dlp started (the merge) first, or it would finish on its own.
                let _ = Command::new("pkill").args(["-KILL", "-P", &child.id().to_string()]).status();
                let _ = child.kill();
                let _ = child.wait();
                let _ = out_thread.join();
                let _ = err_thread.join();
                return Err(YtError::Cancelled);
            }
        };
        let _ = out_thread.join();
        let stderr = err_thread.join().unwrap_or_default();
        if status.success() {
            return Ok(());
        }
        // The probe before it would have met stale cookies first; should the download, the next try goes without.
        self.set_aside_rotated_cookies(&stderr);
        Err(failed(&format!("download {}", plan.video), &stderr))
    }
}

impl YtDlp {
    /// Fetches only the plan's subtitle tracks into `work_dir` ([`DownloadPlan::subtitle_args`]).
    pub fn fetch_subtitles(&self, plan: &DownloadPlan, work_dir: &Path) -> Result<(), YtError> {
        std::fs::create_dir_all(work_dir).map_err(|e| YtError::Io(format!("{}: {e}", work_dir.display())))?;
        let out = self
            .command_with(plan.subtitle_args(work_dir, self.cookie_file().as_deref()))
            .output()
            .map_err(|e| YtError::NotInstalled(format!("{}: {e}", self.program.display())))?;
        if out.status.success() { Ok(()) } else { Err(failed(&format!("subtitles {}", plan.video), &String::from_utf8_lossy(&out.stderr))) }
    }
}

/// A failed call: yt-dlp's own words go to the server's log (the classified error alone says what to do, not
/// what YouTube answered), then the failure is classified.
pub(crate) fn failed(what: &str, stderr: &str) -> YtError {
    let err = classify(stderr);
    let lines: Vec<&str> = stderr.lines().map(str::trim).filter(|l| l.starts_with("ERROR:") || l.starts_with("WARNING:")).collect();
    let tail = &lines[lines.len().saturating_sub(12)..];
    // Refused caption files are handled where they happen (the video is kept, the refresh adds them later, a
    // note says so): the log keeps them, the Problems page does not.
    if matches!(err, YtError::Subtitles(_)) {
        eprintln!("[yt-dlp] {what}: {err}");
        return err;
    }
    tubekeep_core::problems::report(
        "yt-dlp",
        format!("{what} failed: {err}"),
        tail.iter().map(|l| l.chars().take(400).collect()).collect(),
    );
    err
}

/// Re-exported for callers that only hold a channel id from elsewhere.
pub fn channel_url(id: &YtChannelId) -> String {
    format!("https://www.youtube.com/channel/{id}")
}

/// Kept public for the store and the CLI, which map yt-dlp's words to tubekeep's types.
pub fn availability_of(json: &Value) -> Availability {
    Availability::from_ytdlp(json.get("availability").and_then(Value::as_str))
}

pub fn kind_of(json: &Value) -> VideoKind {
    info::kind_of(json)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan_of(info: &VideoInfo, settings: DownloadSettings) -> DownloadPlan {
        DownloadPlan::new(&info.id.youtube().expect("a YouTube video"), info, settings)
    }

    #[test]
    fn long_videos_get_a_lower_limit_or_only_their_audio() {
        let info = VideoInfo::from_json(&info::tests::fixture()).expect("fixture"); // 19 s long
        let s = |sort: &str, minutes: u32, height: u32, audio: bool| DownloadSettings {
            format_sort: sort.into(),
            long_video_minutes: minutes,
            long_video_max_height: height,
            long_video_audio_only: audio,
            ..DownloadSettings::default()
        };
        let off = plan_of(&info, s("vcodec:av01,acodec:opus", 0, 1080, false));
        assert_eq!((off.settings.format_sort.as_str(), off.long_cap, off.long_audio), ("vcodec:av01,acodec:opus", None, false));
        let short = plan_of(&info, s("", 1, 1080, true));
        assert_eq!((short.long_cap, short.long_audio), (None, false), "19 s is not over a minute");
        let mut long = info.clone();
        long.duration_seconds = Some(3 * 3600);
        let p = plan_of(&long, s("vcodec:av01,acodec:opus,res:1440", 60, 1080, false));
        assert_eq!((p.settings.format_sort.as_str(), p.long_cap), ("vcodec:av01,acodec:opus,res:1080", Some(1080)));
        assert!(p.args(Path::new("/w"), None).join(" ").contains("-S vcodec:av01,acodec:opus,res:1080"));
        let lower = plan_of(&long, s("res:720", 60, 1080, false));
        assert_eq!((lower.settings.format_sort.as_str(), lower.long_cap), ("res:720", None), "already lower: kept");
        let audio = plan_of(&long, s("res:1440", 60, 1080, true));
        assert_eq!((audio.long_cap, audio.long_audio, audio.settings.format_sort.as_str()), (None, true, "res:1440"));
    }

    #[test]
    fn steps_after_the_download_are_named() {
        let p = Progress::parse_line(r#"tkprog [{"status":"started","postprocessor":"Merger"},{}]"#).expect("step");
        assert_eq!(
            (p.status.as_str(), p.step_text().as_deref()),
            ("started", Some("Putting the video and audio together (no re-encoding)"))
        );
        assert_eq!(
            Progress::parse_line(r#"tkprog [{"status":"started","postprocessor":"Odd"},{}]"#).and_then(|p| p.step_text()).as_deref(),
            Some("Finishing the file (Odd)")
        );
        assert_eq!(Progress::parse_line(r#"tkprog [{"downloaded_bytes": 1}, {}]"#).and_then(|p| p.step_text()), None);
        let plan = plan_of(&VideoInfo::from_json(&info::tests::fixture()).expect("f"), DownloadSettings::default());
        let a = plan.args(Path::new("/w"), None);
        assert!(
            a.iter()
                .any(|x| x == r#"postprocess:tkprog [{"status":"%(progress.status)s","postprocessor":"%(progress.postprocessor)s"},{}]"#),
            "{a:?}"
        );
    }

    #[test]
    fn sleep_lines() {
        let p = Progress::parse_sleep("[download] Sleeping 15.00 seconds ...").expect("sleep");
        assert_eq!((p.status.as_str(), p.eta_seconds, p.note), (SLEEPING, Some(15), None));
        let p = Progress::parse_sleep("[download] Sleeping 4.20 seconds as required by the site...").expect("site");
        assert_eq!((p.eta_seconds, p.note.as_deref()), (Some(5), Some("as required by the site")));
        assert_eq!(Progress::parse_sleep("[download] Destination: x.vtt"), None);
    }

    #[test]
    fn progress_lines() {
        let p = Progress::parse_line(
            r#"tkprog {"status":"downloading","downloaded_bytes":512,"total_bytes_estimate":2048,"speed":100.5,"eta":15,"filename":"/w/x.f137.mp4"}"#,
        )
        .expect("a progress line");
        assert_eq!(p.downloaded_bytes, 512);
        assert_eq!(p.total_bytes, Some(2048));
        assert_eq!(p.fraction(), Some(0.25));
        assert_eq!(p.eta_seconds, Some(15));
        assert_eq!(p.stream, None, "the older bare object");
        // What yt-dlp prints with tubekeep's template (taken from a real run, shortened).
        let p = Progress::parse_line(
            r#"tkprog [{"status": "downloading", "downloaded_bytes": 3072, "total_bytes": 185292, "eta": 0, "speed": 2820070.4}, {"format_id": "278", "vcodec": "vp9", "acodec": "none", "height": 144}]"#,
        )
        .expect("a progress line with its stream");
        let s = p.stream.expect("the stream");
        assert_eq!(
            (s.format_id.as_deref(), s.vcodec.as_deref(), s.acodec.as_deref(), s.height),
            (Some("278"), Some("vp9"), Some("none"), Some(144))
        );
        let p = Progress::parse_line(r#"tkprog [{"downloaded_bytes": 1}, {}]"#).expect("no stream fields");
        assert_eq!(p.stream, None, "an empty stream is none");
        assert_eq!(p.part(), Part::Other);
        let part = |line: &str| Progress::parse_line(line).expect("line").part();
        // From a real run: YouTube's HLS audio (233) names no acodec; a subtitle track has no format at all.
        assert_eq!(part(r#"tkprog [{"filename": "/w/x.f233.mp4"}, {"format_id": "233", "vcodec": "none", "height": 144}]"#), Part::Audio);
        assert_eq!(
            part(r#"tkprog [{"filename": "/w/x.f602.mp4"}, {"format_id": "602", "vcodec": "vp09.00.10.08", "acodec": "none"}]"#),
            Part::Video
        );
        assert_eq!(part(r#"tkprog [{"filename": "/w/x.mp4"}, {"vcodec": "avc1", "acodec": "mp4a.40.2"}]"#), Part::VideoAudio);
        assert_eq!(part(r#"tkprog [{"filename": "/w/x.en.vtt"}, {}]"#), Part::Subtitles);
        assert_eq!(part(r#"tkprog [{"filename": "/w/x.webp"}, {}]"#), Part::Thumbnail);
        assert!(Progress::parse_line("[download] 25% of 2KiB").is_none());
        assert!(Progress::parse_line("tkprog not json").is_none());
    }

    #[test]
    fn js_runtime_is_always_explicit() {
        let y = YtDlp::default();
        assert_eq!(y.common_args()[..3], ["--no-js-runtimes", "--js-runtimes", "quickjs"]);
        let y = YtDlp { js_runtime: JsRuntime::QuickJs { path: Some("/usr/bin/qjs".into()) }, fetch_solver: false, ..YtDlp::default() };
        assert_eq!(y.common_args(), ["--no-js-runtimes", "--js-runtimes", "quickjs:/usr/bin/qjs", "--sleep-requests", "1"]);
    }

    #[test]
    fn extractor_args_are_merged_per_extractor() {
        let a = merge_extractor_args(
            [
                "-J",
                "--extractor-args",
                "youtube:player_client=default,mweb",
                "--extractor-args",
                "youtubepot-tubekeep:key=k",
                "--extractor-args",
                "YouTube:max_comments=5",
                "url",
            ]
            .map(String::from),
        );
        assert_eq!(
            a,
            [
                "-J",
                "--extractor-args",
                "youtube:player_client=default,mweb;max_comments=5",
                "--extractor-args",
                "youtubepot-tubekeep:key=k",
                "url"
            ]
        );
    }

    #[test]
    fn cache_plugin_and_broker_args() {
        let pot = PotBroker::new("http://127.0.0.1:8090/pot".into(), "k".into());
        let y = YtDlp {
            cache_dir: Some("/l/.tubekeep/yt-dlp-cache".into()),
            plugin_dir: Some("/p".into()),
            pot: Some(pot.clone()),
            ..YtDlp::default()
        };
        let a = y.common_args().join(" ");
        assert!(a.contains("--cache-dir /l/.tubekeep/yt-dlp-cache") && a.contains("--plugin-dirs /p"), "{a}");
        assert!(a.contains("youtubepot-tubekeep:base_url=http://127.0.0.1:8090/pot;key=k"), "{a}");
        assert!(!a.contains("mweb"), "no browser standing by: no client that needs a token");
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("clock").as_secs() as i64;
        pot.browser_seen.store(now, std::sync::atomic::Ordering::Relaxed);
        assert!(
            y.common_args().join(" ").contains("youtube:player_client=default,mweb;fetch_pot=always"),
            "every request a token can go on gets one"
        );
        pot.browser_seen.store(now - POT_BROWSER_FRESH_SECS - 1, std::sync::atomic::Ordering::Relaxed);
        assert!(!y.common_args().join(" ").contains("mweb"), "the browser went quiet");
    }

    #[test]
    fn plan_args() {
        let info = VideoInfo::from_json(&info::tests::fixture()).expect("fixture");
        let plan = plan_of(&info, DownloadSettings::default());
        assert_eq!(plan.manual_langs, ["en", "live_chat"]);
        assert_eq!(plan.auto_langs, ["fr-orig"], "orig-language auto captions, none duplicating a manual one");
        let args = plan.args(Path::new("/w"), None);
        let joined = args.join(" ");
        assert!(joined.contains("--merge-output-format mkv") && joined.contains("--remux-video mkv"));
        assert!(joined.contains("--sub-langs en,live_chat,fr-orig"));
        assert!(joined.contains("--write-auto-subs"));
        assert!(joined.contains("youtube:max_comments=1000,all,all,10;comment_sort=top"), "comment count unknown: capped per thread");
        assert!(joined.contains("--sleep-requests 0.500"));
        assert_eq!(args.last().map(String::as_str), Some("https://www.youtube.com/watch?v=jNQXAC9IVRw"));
        assert!(!joined.contains("--cookies"));

        let loaded = DownloadPlan { info_json: Some("/w/x.probe.json".into()), ..plan.clone() }.args(Path::new("/w"), None);
        assert_eq!(loaded[loaded.len() - 2..], ["--load-info-json", "/w/x.probe.json"], "the saved probe, not the URL");
        assert!(!loaded.iter().any(|a| a.contains("youtube.com/watch")));
        let subs =
            DownloadPlan { info_json: Some("/w/x.probe.json".into()), ..plan.clone() }.subtitle_args(Path::new("/w"), None).join(" ");
        assert!(
            subs.starts_with("--skip-download") && subs.contains("--write-subs") && subs.ends_with("--load-info-json /w/x.probe.json"),
            "{subs}"
        );
        let audio = DownloadPlan { audio_only: true, ..plan.clone() }.args(Path::new("/w"), None).join(" ");
        assert!(audio.contains(&format!("-f {AUDIO_ONLY_FORMAT}")), "{audio}");
        assert!(
            !audio.contains("--merge-output-format") && !audio.contains(" -S ") && !audio.contains("--remux-video"),
            "nothing to merge or sort"
        );
        assert!(audio.contains(" -x "), "extracted into an audio container");
        assert!(audio.contains("--sub-langs en,live_chat,fr-orig"), "subtitles, comments and the rest are kept as usual");
    }

    #[test]
    fn dubs_and_more_caption_languages() {
        let info = VideoInfo::from_json(&info::tests::fixture()).expect("fixture");
        let plan = |s: DownloadSettings| plan_of(&info, s);
        let off = plan(DownloadSettings::default());
        assert!(off.dub_langs.is_empty());
        let a = off.args(Path::new("/w"), None).join(" ");
        assert!(a.contains("-f bv*+ba/b ") && !a.contains("--audio-multistreams"), "{a}");

        let human = plan(DownloadSettings { dubs: Dubs::Human, ..DownloadSettings::default() });
        assert_eq!(human.dub_langs, ["fr-FR", "ja"], "people's dub only: not the AI's, not an unlabelled one, no audio description");
        let a = human.args(Path::new("/w"), None).join(" ");
        assert!(
            a.contains("-f bv*+ba+ba[language=fr-FR]+ba[language=ja]/bv*+ba/b ")
                && a.contains("--audio-multistreams")
                && a.contains("Merger+ffmpeg_o:-disposition:a 0 -disposition:a:0 default"),
            "{a}"
        );

        let all = plan(DownloadSettings { dubs: Dubs::All, dub_langs: vec!["es".into(), "de".into()], ..DownloadSettings::default() });
        assert_eq!(all.dub_langs, ["es-US", "de"], "a bare language matches its regions");
        assert_eq!(unlabelled_dubs(&info, &human.settings), ["de"], "unlabelled, so not known to be people's");
        let only_fr = DownloadSettings { dubs: Dubs::Human, dub_langs: vec!["fr".into()], ..DownloadSettings::default() };
        assert!(unlabelled_dubs(&info, &only_fr).is_empty(), "a language not asked for is no news");
        assert!(unlabelled_dubs(&info, &all.settings).is_empty(), "\"all\" keeps unlabelled ones anyway");
        let single = plan(DownloadSettings { dubs: Dubs::Human, format: "best".into(), ..DownloadSettings::default() });
        let sa = single.args(Path::new("/w"), None);
        let f = sa.iter().position(|x| x == "-f").map(|i| sa[i + 1].as_str());
        assert_eq!(f, Some("best"), "a format that merges nothing is left alone");

        let subs = plan(DownloadSettings {
            auto_caption_langs: vec!["en".into(), "de".into(), "pt-BR".into(), "fr".into(), "xx".into()],
            ..DownloadSettings::default()
        });
        assert_eq!(
            subs.auto_langs,
            ["fr-orig", "de", "pt"],
            "en has a manual track, fr is the original, pt-BR falls back to pt, xx is not offered"
        );
        assert_eq!(subs.translated_langs, ["de", "pt"], "machine translations of the original track");
        assert_eq!(subs.wanted_tracks(), ["en", "fr.auto", "de.auto", "pt.auto"], "stored labels; live chat is no track");
        let now = subs.clone().without_translations();
        assert_eq!(now.auto_langs, ["fr-orig"], "a download fetches the original track only");
        assert_eq!(now.wanted_tracks(), subs.wanted_tracks(), "the translations are still wanted, later");
        let only = DownloadSettings { subtitle_langs: vec!["de".into()], ..DownloadSettings::default() };
        assert_eq!(plan(only.clone()).manual_langs, ["en", "live_chat"], "en is the video's own language: kept");
        let foreign = VideoInfo { original_audio: None, language: None, ..info.clone() };
        assert_eq!(plan_of(&foreign, only).manual_langs, ["live_chat"], "a language not asked for is left out");
        let subs = plan(DownloadSettings { auto_caption_langs: vec!["de".into(), "pt".into()], ..DownloadSettings::default() });
        let a = subs.args(Path::new("/w"), None).join(" ");
        assert!(
            a.contains("--sub-langs en,live_chat,fr-orig,de,pt") && a.contains("--sleep-subtitles 5"),
            "half the pause between two caption files: {a}"
        );
    }
}
