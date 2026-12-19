# Talking to YouTube: yt-dlp, pacing, errors, compared with TubeArchivist

Everything tubekeep asks YouTube goes through `yt-dlp`, run as a separate program (`crates/tubekeep-ytdlp`). This
page sets tubekeep's use side by side with TubeArchivist's, read from TA's source
(`download/src/yt_dlp_base.py`, `yt_dlp_handler.py`, `queue.py`, `subscriptions.py`, `common/src/helper.py`,
`appsettings/src/config.py`, `appsettings/src/reindex.py`; 2026-12-07 and 2026-12-18). Where we differ, it says why.
The refresh and comment details are in REFRESH.md and COMMENTS.md; the scan in SUBSCRIPTIONS.md.

## One request at a time, paced

| | TubeArchivist | tubekeep |
|---|---|---|
| concurrency | one Celery worker per task type; a download and a reindex can overlap | one runner per library (OS file lock): downloads, refreshes and scans never overlap, CLI or server |
| pause | `rand_sleep`: `sleep_interval` (default 10 s) × [0.5, 1.5), between videos, URLs and reindexed items | the same formula between videos, refreshes and listings |
| within one video | yt-dlp's own pacing | the same, plus `--sleep-requests` (default 0.5 s) between comment pages |
| speed | `limit_speed` → `ratelimit`; `throttledratelimit` → re-extract below it | `downloads.rate_limit_kib` → `--limit-rate`; `downloads.throttled_rate_kib` → `--throttled-rate` |

## Sessions and tokens

| | TubeArchivist | tubekeep |
|---|---|---|
| user cookie | uploaded in the UI (or by the browser extension), kept in Redis, written back after every call (YouTube rotates them); validated against the Liked list | uploaded in Settings → Cookies or `--cookies FILE`, kept as a file that yt-dlp reads and writes back itself |
| no user cookie | `cookie_temp`: yt-dlp's jar kept for 30 minutes between calls | the same: `.tubekeep/session-cookies.txt`, renewed after 30 minutes |
| PO token | `pot_provider_url` → bgutil HTTP provider (`youtubepot-bgutilhttp:base_url`); disabled otherwise | two ways. **From your browser** (no TA equivalent): tubekeep's own yt-dlp plugin asks the server, which hands the job to a browser running the extension; YouTube's own code on a youtube.com page mints the token (its WebPoClient, as yt-dlp-getpot-wpc does). **Or** `downloads.pot_provider_url` → a bgutil HTTP server, the same extractor argument (the bgutil plugin is in the image, as in TA's). Either way yt-dlp then also asks as `mweb`, which with tokens gives every format |
| yt-dlp's cache | `cachedir` = `/cache/ytdlp`, kept | `--cache-dir <library>/.tubekeep/yt-dlp-cache`, kept. **Until 0.1.8 there was none**: the image's user has no writable home, so every call fetched YouTube's ~2.5 MB player script again and solved its challenges again |
| JavaScript challenge | the image's yt-dlp with its bundled runtime | `--js-runtimes` passed explicitly (QuickJS by default, Deno or Node by choice), so the runtime never depends on what happens to be installed |
| yt-dlp updates | `TA_AUTO_UPDATE_YTDLP` installs a nightly at start | pinned in the Docker image and updated by rebuilding it (DOCKER.md); a failure names yt-dlp as the fix |

## Options per call

| | TubeArchivist | tubekeep |
|---|---|---|
| timeouts, retries | `socket_timeout` 10, `extractor_retries` 3, `retries` 10 | yt-dlp's defaults (the same retries; a longer socket timeout) |
| format | user string, else yt-dlp's; **merged into MP4** | `-f` and `-S` (default `bv*+ba/b`, yt-dlp's order), **merged into MKV**, so AV1/VP9 + Opus stay as served. Settings → *Video quality* writes them from two choices: a largest size (`-S res:N`: the largest at or under it, a bigger one only when nothing smaller exists) and a codec order (`-S vcodec:av01,acodec:opus` or `vcodec:h264,acodec:aac`, put **before** the size, so the codec wins: a 720p AV1 stream beats a 1080p VP9 one, and another codec is taken only when there is no AV1 at all). Everything is said in `-S`, which never fails to match; *Custom* edits the raw strings |
| check formats | `check_formats: "selected"` on download | yt-dlp's default |
| subtitles | the languages of a list, manual or automatic as chosen; a reindex downloads them all again | the tracks by people in `downloads.subtitle_langs` and the video's own language (every one when the list is empty); automatic captions in the video's own language, plus `downloads.auto_caption_langs` (YouTube's translations) where no manual track exists; `--sleep-subtitles 2` when more than two tracks. A refresh fetches only the wanted tracks still missing |
| audio languages | yt-dlp's choice (the original) | the original; with `downloads.dubs` also the dubs: `human` keeps tracks YouTube names "dubbed" and leaves out its AI's "dubbed-auto", `all` keeps both; `downloads.dub_langs` narrows to some languages. YouTube says who made a track in each stream URL (`xtags=acont=dubbed` or `acont=dubbed-auto`, also in the HLS track names), so tubekeep reads it there and fetches the matching audio (`+ba[language=…]`, `--audio-multistreams`), falling back to the plain format. The original stays the first and only default track |
| inside the file | `add_metadata`: tags and art written in with mutagen (MP4), so its index can be restored from the files | chapters always; with `downloads.embed_metadata` the tags and thumbnail (`--embed-metadata --embed-thumbnail`) and, in MKV, the whole info.json as an attachment (`--embed-info-json`); with `downloads.embed_subtitles` the subtitles as tracks, put in by ffmpeg after the download (streams copied, attachments kept). The index never needs them: the sidecars are the source |
| what is written | the media, one thumbnail; subtitles fetched as json3 and converted, the original discarded; comments into Elasticsearch | the media, info.json, description, every thumbnail size, subtitles in their original format plus SRT/VTT, comments and live chat as compressed sidecars |

### TubeArchivist's format string

TubeArchivist's suggested format, `bestvideo[height<2160][codec^=av01]+bestaudio/bestvideo[height<2160]+bestaudio/…`,
never selects by codec: yt-dlp has no `codec` field (it is `vcodec`), and a filter on a missing field matches
nothing, so the AV1 choices are always skipped and the result is "the best under 2160p" in yt-dlp's order. That
order already puts AV1 first at the same size, which is why such libraries are mostly AV1 anyway. The import keeps
the string as it was; the Settings page shows it under *Custom* with a warning, and *AV1 + Opus first* with *Up to
1440p* says what it meant.

## When YouTube says no

The text of yt-dlp's errors is read once, in `tubekeep_ytdlp::classify`, into a type; the queue then decides by
`match`. TA reads the same texts in each place that calls yt-dlp.

| Answer | TubeArchivist | tubekeep |
|---|---|---|
| "Sign in to confirm you're not a bot" | sleep, then abort the whole task | the task stops (`needs_fix`), the item untouched; nothing is retried until a human acts (PO tokens or cookies, update). Only an `ERROR:` line counts: one client meeting the wall is a warning while another goes on, and read as the cause it stopped the runner over a different failure. The web UI says so on every page (it said nothing before 0.1.8), and yt-dlp's own lines go to the server's log |
| HTTP 429 / "This content isn't available, try again later" | the item fails; on a reindex, **the video is marked inactive** | the task stops and nothing starts for 30 minutes (`back_off`); never read as "gone" |
| no DNS answer, no route ("Temporary failure in name resolution") | abort the task ("lost the internet") | the task stops for 5 minutes, the item untouched, **no attempt spent** |
| a timeout, a reset connection | the item fails | the item waits 5 minutes; failed after 3 attempts |
| private, deleted, members-only, region-blocked | the item fails; a reindex marks the video inactive at the first answer | the item fails; a refresh believes "gone" only when a second answer at least 20 hours later agrees (REFRESH.md) |
| age gate | the item fails | the item fails with "add a cookies file" |
| JS challenge unsolved, yt-dlp missing | the item fails | the task stops (`needs_fix`), naming the runtime or yt-dlp |
| live or upcoming | skipped when found | postponed 6 hours without spending an attempt; a scan leaves it for later |

## Request counts, per action

| Action | TubeArchivist | tubekeep |
|---|---|---|
| add one video | extract (+ thumbnail), then the download's own extract | 1 extract (the probe, comments included); the download runs from its JSON (`--load-info-json`) |
| scan a channel tab | 1 listing per ~30–100 entries, + 1 channel metadata extract, + 1 extract per new video (unless `extract_flat`) | 1 listing per ~30–100 entries |
| refresh a video | 1 extract, plus every comment page and every subtitle again | 1 extract; comments once, at most, a week after publication (COMMENTS.md); subtitles only where one is missing |

## The bot wall of December 2026, and what TA did differently

Downloads on the server stopped with "Sign in to confirm you're not a bot" days after tubekeep replaced TA on the
same address, while TA had run there for months without it. The settings were TA's (30 s between videos, the same
comment and subtitle choices, no cookies, no PO token), so the request *volume* per video was about the same. What
was not the same:

- **No yt-dlp cache.** TA keeps `cachedir`; tubekeep's container had no writable home, so each yt-dlp call (every
  probe, download, listing and refresh) downloaded the player script anew and solved its challenge anew. A real
  client caches that script for days; a visitor that fetches it hundreds of times a day looks like what it is.
  Fixed: `--cache-dir` in the library.
- **Refresh of the imported library.** A video imported from TA has no record of a deep comment pass, so the first
  refresh of each one fetches up to `comments.deep_max` comments (5,000 by default): ~47 videos a night with the
  default slice. TA's reindex re-fetched comments too, but this came on top, all at once after the import. The
  server's log agrees: the first night's refresh ran 45 minutes, and the next download met the bot wall. Fixed:
  imported videos skip the deeper pass (`comments.deep_imported`), and a run does at most `deep_per_night` (2).
- **The error was read too eagerly**: a bot-wall *warning* from one of yt-dlp's clients was taken as the cause.

YouTube's verdict is about the address and the session, and it fades on its own over hours to days. To get past it
now: PO tokens from your browser (the extension's options), or a cookies file (fewer formats unless tokens are on).
