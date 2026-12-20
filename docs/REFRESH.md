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
   - The subtitle tracks the settings want that YouTube serves are fetched again from that same JSON
     (`--skip-download --load-info-json`: no second page load, 2 s between tracks). A track the video lacked is
     added ("subtitles added: es, fr.auto"). A track it has is compared by its cues: when YouTube now serves it
     differently (auto captions are regenerated, people fix their tracks, mostly while a video is young), the new
     version takes its place and the old original is **kept** as `<stem>.was-<stamp>.<label>.<ext>.zst`, named in
     the history line ("subtitles changed"). Nothing is deleted: a track YouTube no longer offers stays.
     Rationed: at most `subtitles_per_night` videos per run (60), the ladder first, which covers the daily slice of
     a library of ~4,500 videos, so every video's tracks are looked at again once per interval.
     **Machine-translated captions** (an automatic track in a language the video is not in: YouTube's translation of
     its own automatic track) are fetched only while they are missing. They follow the original track, which is
     fetched each time, and they are what YouTube refuses first (HTTP 429): asking for six languages of every video
     each night is what filled the server's log with refusals (2026-12-20: up to 12 caption requests per video).
   - What the video still lacks afterwards is recorded (next section).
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
| 0 | the queue: videos someone put in it (the Refresh button), longest waiting first, at most `subtitles_per_night` | asked for |
| 1 | suspects whose `recheck` wait is over | confirm or clear a gone answer |
| 2 | videos held as gone, last checked `gone_days` (7) ago or more | a wrong verdict heals |
| 3 | the ladder: +1 d, +7 d, +30 d after publication, when no check (or the download) covers that step | creators edit titles and thumbnails early |
| 4 | the missing, soon lane: videos lacking subtitle tracks or comments the settings want, oldest gap first, at most `subtitles_per_night` minus the ladder | a refused caption or comment fetch is tried again, a few a night |
| 4b | the missing, slow lane: older videos that never had a track the settings now want, at most `slow_per_night` (10) | filled bit by bit over months, never a flood |
| 5 | the slice: the least recently checked videos not checked for `interval_days` (90), at most `(n / 90 + 1) · 1.2` per day | TA's formula: every video comes round about once per interval |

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

## The "missing" group

A video can lack what the settings want: YouTube refused a caption file (HTTP 429) or the comments, or the
machine-translated captions, which a **download no longer fetches** (they come later, from the refresh). TA has
nothing like it: a TA video that lost its subtitles to a 429 keeps that gap until its full reindex, about 90 days
later.

- The gap is a row in `wanted_missing` (schema step 19): the missing track labels (`es`, `fr.auto`), whether the
  comments are missing, and since when. A download records it when it ends; a refresh records it again after each
  video (so a filled gap leaves the group, and a gap never ages out).
- Which tracks are wanted is decided by the same rule as a download (`DownloadPlan::wanted_tracks`) from the
  tracks YouTube offered (the info.json). Comments count as missing when the settings want some, YouTube shows
  some (`comment_count > 0`) and none are kept.
- Videos from before the group existed, and every video after a change of the subtitle languages or the comment
  setting, get their gap worked out from their **saved** info.json by the background pass "Missing subtitles and
  comments" (files only, no YouTube): once, then again only when `missing_fingerprint` of the settings changes.
  The settings page wakes that pass.
- A video whose comments are missing gets the deeper comment pass at its refresh, whatever its age, within
  `deep_per_night`.
- **Two lanes** (schema step 21, user's choice 2026-12-20: "only for videos recently that actually failed, the rest
  very slowly over a long time"). *Soon*: what failed lately (YouTube refused a track or the comments, at a download
  or a refresh) and a new download's translations. *Slow*: what the library-wide pass finds in videos downloaded
  more than 30 days ago, the never-fetched translations of the old library above all. Recording a gap as slow never
  moves one out of the soon lane.
- A regular refresh (ladder, slice) asks for a missing machine translation only when the video is there for its gap
  (either lane), was put in the queue or asked for by hand; otherwise it would spend the night's budget on
  translations as fast as the slice goes.
- A gap a refresh tried and could not fill goes to the back of its lane, so gaps YouTube never fills cannot hold
  up the others.

## The report

Each refresh sends its numbers after every video (`refresh_report` events) and keeps the last run's in the index
(`meta`, `refresh_last_report`), so a restart does not lose it: per group how many were due and how many it looked
at, how many changed on YouTube, tracks added and replaced, subtitle fetches spent and whether YouTube refused one,
comment passes, gaps filled, "gone" answers waiting, videos without an answer, and how it ended.
`GET /api/v1/schedule` adds what a refresh would take now, the whole gap, the nightly limits and when the scan,
the refresh and the backup run next. The Background page shows it as the **Refresh** card, in numbers rather
than sentences: tiles (due now, the last run's looked-at and subtitle fetches, tracks still missing, and only the
non-zero results), a table of the groups (due now, and looked at / due in the last run; each row's full wording in
its tooltip), and tiles for when the scan, refresh and backup run next. Downloads shows that last part as one line.

## The queue

`PUT /api/v1/videos/<id>/refresh {queued}` (the watch page's **Refresh**, the library's selection bar) puts a video
in `refresh_asked` (schema step 20); the next nightly refresh takes it first, whatever its other state (a "gone"
answer waiting, a recent check), and the row goes once the video has been looked at (an answer, even a doubtful
"gone"). A whole library put in at once still comes a night's share at a time. Queued videos bring their own subtitle
fetch, outside the ladder's budget.

## Settings

Settings → Schedule: `interval_days` (90), `gone_days` (7), `subtitles_per_night` (60), `slow_per_night` (10)
(`schedule.refresh` in settings.json). The ladder (1, 7, 30 days) and the 20-hour recheck stay fixed.

In the UI, the watch page lists a video's history (what changed, when), and the **Gone** page lists what YouTube
no longer serves (UI.md).


Comments: the first refresh at least 7 days after publication also runs the deeper comment pass, merged into what was kept — see [COMMENTS.md](COMMENTS.md).
