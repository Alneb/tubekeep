# Refresh: looking at archived videos again

An archive exists for the day YouTube stops serving a video. Refresh is how tubekeep notices that day, and
the edits before it: it asks YouTube for the metadata of a video it already has, records what changed, and
never overwrites the past. File formats are in [LAYOUT.md](LAYOUT.md#history); the code is
`crates/tubekeep-jobs/src/refresh.rs` (schedule + runner) and `crates/tubekeep-files/src/history.rs` (files).

```
tubekeep refresh                 every video the schedule says is due (each one printed with its reason)
tubekeep refresh <id|url>...     these videos, now
tubekeep history <id|url>        what refreshes have recorded for a video
```

## What one refresh does

1. `yt-dlp -J --ignore-no-formats-error`: metadata only. A missing format or an unsolved JS challenge only
   hides formats, so it can never fail a refresh.
2. **Answered** (the video is served): compare title, description, tags and availability with the files.
   Fetch the thumbnail yt-dlp would write today and compare its bytes with the stored original.
   - Something changed: snapshot the old `info.json`, archive the old thumbnail, write the new files
     (`info.json`, `.description`, `.nfo`, thumbnail), then append the history line. That order means a
     crash leaves at worst an extra snapshot, never a lost old version.
   - Nothing changed: `info.json` gets the fresh counters (views, likes), and nothing else is written.
   - Every subtitle track the settings want that YouTube serves is fetched again from that same JSON
     (`--skip-download --load-info-json`: no second page load, 2 s between tracks). A track the video lacked is
     added ("subtitles added: es, fr.auto"). A track it has is compared by its cues: when YouTube now serves it
     differently (auto captions are regenerated, people fix their tracks, mostly while a video is young), the new
     version takes its place and the old original is **kept** as `<stem>.was-<stamp>.<label>.<ext>.zst`, named in
     the history line ("subtitles changed"). Nothing is deleted: a track YouTube no longer offers stays.
     Rationed: at most `subtitles_per_night` videos per run (60), the ladder first, which covers the daily slice of
     a library of ~4,500 videos, so every video's tracks are looked at again once per interval.
   - Then SponsorBlock and Return YouTube Dislike are fetched again (third-party services, not YouTube).
3. **Gone** (private, deleted, members-only, region-blocked, age-gated without cookies): see below.
4. **No answer** (network, an unknown error): nothing is written, and the video stays due.
   **Bot wall, JS runtime missing**: the run stops (`NeedsFix`). **Throttled**: the run stops (`BackOff`).

File names never change on refresh (names are frozen); the title change lives in the `.nfo`, the index and
the history.

## "Gone" needs two answers

TubeArchivist's reindex deactivates a video whenever its extract returns nothing (`video.deactivate()` on
any failed `build_json`), so a network failure or throttle at night quietly marks healthy videos as inactive.
tubekeep separates three cases by type:

- **Throttle.** YouTube's session-level rate limit reads *"Video unavailable. This content isn't available,
  try again later."* It starts with the same words as a deletion. `classify` checks for it **before** the
  deleted check (curly apostrophes folded) and maps it to `RateLimited`, which ends the run. This was a real
  bug in the download path too; there it would have failed a queued video as "deleted".
- **First gone answer.** Stored as a *suspect* (`refresh` table: availability, time). The index still shows
  the old availability. The event says when the second look happens.
- **Second gone answer**, at least `recheck` (20 h) later and saying the same thing: confirmed. The history
  line is written and the index changes. A different gone answer restarts the wait.

A video that comes back (served again) is believed at once: being served is not ambiguous.

**Gone is looked at again weekly** (`gone_days`, 7). Two answers a day apart can both be wrong: a longer
outage, a region block from the server's exit, or TubeArchivist's import, whose "inactive" flag is set on any
failed extract. A gone video therefore leaves the ladder and the 90-day slice and gets its own weekly check;
when YouTube serves it again, the index says so at the next look. A library has few gone videos (tens), so this
costs a handful of requests a day.

## Schedule

Chosen 2026-12-07: the plan's ladder plus TA's slice. `due()` is a pure function of the index and the clock,
so it is tested without one.

| Order | Which videos | Why |
|---|---|---|
| 1 | suspects whose `recheck` wait is over | confirm or clear a gone answer |
| 2 | videos held as gone, last checked `gone_days` (7) ago or more | a wrong verdict heals |
| 3 | the ladder: +1 d, +7 d, +30 d after publication, when no check (or the download) covers that step | creators edit titles and thumbnails early |
| 4 | the slice: the least recently checked videos not checked for `interval_days` (90), at most `(n / 90 + 1) · 1.2` per day | TA's formula: every video comes round about once per interval |

The download counts as the first check. The last-check times live in the index (`refresh` table), not on
disk. A lost database therefore only makes some videos due early, which is harmless, and so they don't need
a file of their own.

## Staying polite to YouTube (read from TA's source)

| TA (`appsettings/src/reindex.py`, `download/src/yt_dlp_base.py`) | tubekeep |
|---|---|
| one item at a time, `rand_sleep` = `sleep_interval` (10 s) × [0.5, 1.5) after each | the same pause (`Config::pause`, `Jitter`) between refreshes |
| bot message → sleep, then abort the whole task | bot wall → `NeedsFix`, the run ends |
| cookie validated before a reindex; invalid → exit | cookies are used when present (SUBSCRIPTIONS.md); not validated first |
| `socket_timeout` 10, `extractor_retries` 3 | yt-dlp defaults (20 s, 3) |
| reindex and downloads are separate Celery tasks, so they can overlap | refresh and download share the library's `RunLock`: one yt-dlp at a time |
| thumbnail: 3 tries, sleep `(i+1)^i`, 404 → fallback image | 3 tries, 1 s and 2 s pauses, 404 → try the next size; a status other than 404 is not retried |
| daily slice capped at 9999 | the same formula. At 10 k videos that is ~134 a day, or about 22 min of pauses |
| comments re-fetched on every reindex (`rand_sleep` between pages) | once per video, with the refresh ≥ 7 days after publication, capped and paced, merged so nothing kept is dropped (COMMENTS.md) |

## Thumbnails: compare like with like (found on real data)

The first live refresh, minutes after a download, reported the thumbnail as changed. yt-dlp's
`--write-thumbnail` walks `thumbnails[]` from the **last** entry and keeps the first that downloads (for
jNQXAC9IVRw: id 37, `vi_webp/…/hqdefault.webp`). The top-level `thumbnail` field is a different image (id 36,
a JPEG with signed `sqp`/`rs` query parameters). So refresh now asks for the same image yt-dlp would write,
walking the list the same way (at most 5 URLs). Two fetches of the webp 20 minutes apart were byte-identical,
and two live refreshes in a row then reported "nothing new". The regression test
`refresh_compares_the_thumbnail_yt_dlp_would_write_not_the_top_level_one` reproduces the real JSON's shape.

Known limits: if YouTube re-encodes an unchanged image, a refresh records one spurious thumbnail change. The
old file is kept, so nothing is lost. If the best size changes format (webp ↔ jpg), the comparison sees new
bytes too. Neither has been measured on a large library yet.

The server runs the refresh daily at `schedule.refresh_at_hour` (default 03:00; SUBSCRIPTIONS.md). Without the
server, `tubekeep refresh` from cron does the same.

## Channels and playlists

Like TA's channel and playlist reindex, once per refresh interval (90 days), never-checked ones first and a
day's share at a time (the same share formula as videos), after the day's videos:

- **A channel**: one flat listing of its videos tab, first entry only (it carries the channel's own data). The
  name and description go into `tvshow.nfo`, the avatar and banner into `poster.jpg` / `banner.jpg`; each file
  is rewritten only when it differs.
- **A YouTube playlist** not subscribed to (subscriptions are read by the scan, far more often): listed in full;
  entries, title and description replace the kept ones. An empty answer never empties a kept playlist.

## Not yet

- Showing the history in the UI: a timeline on the watch page, and **Gone** as a filter (UI.md).


Comments: the first refresh at least 7 days after publication also runs the deeper comment pass, merged into what was kept — see [COMMENTS.md](COMMENTS.md).
