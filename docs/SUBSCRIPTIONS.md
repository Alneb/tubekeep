# Subscriptions, the schedule, notifications, backups

A **subscription** is a channel or a playlist that tubekeep looks at again and again. Each look (a
**scan**) queues the videos the library does not have yet. The code: `crates/tubekeep-jobs/src/scan.rs` (the
scan), `crates/tubekeep-store/src/subs.rs` (the table), `crates/tubekeep-server/src/{subs,schedule,notify}.rs`
(API, scheduler, messages).

```
tubekeep sub add <channel URL | @handle | playlist URL | any video URL>
                 [--limit videos=N|all|off] [--limit shorts=…] [--limit streams=…] [--limit playlist=…]
tubekeep sub ls | rm <id> | pause <id> | resume <id>
tubekeep scan [<id>...] [--queue-only]      list, queue what is new, then download it
```

In the web UI: **Subscriptions** in the left column, a **Subscribe** button on each channel page, and
**Settings → Subscriptions / Schedule / Notifications / Downloads / Cookies**.

## Subscribing

The target is resolved with one request to YouTube: a handle becomes its channel id, a video URL means *its
channel* (as in TubeArchivist), and the name is taken from YouTube's answer. A subscription stores:

- **limits**: its own sizes, per tab for a channel (`videos`, `shorts`, `streams`) or `playlist` for a
  playlist. A size is a number (the newest N), `all`, or `off` (that tab is not looked at). A missing size uses
  the library's (`subscriptions.videos` etc., default 50 each, as TA's defaults).
- **active**: a paused subscription is left out of scans.

**A subscription takes what comes out next, not the back catalogue.** Its first scan only notes the videos the
channel (or playlist) already lists, in `sub_seen`, and queues nothing; later scans queue the entries not seen
before. The older videos are one deliberate step away: *Download older videos* on the channel's page (or *Download
all* in the browser extension) sends `{"target": …, "all": true}`, which sets the subscription's `backfill` flag
and scans it once: every listed entry not in the library is queued, uncapped by the sizes, and the flag clears. A
subscription created that way is **paused**: it downloads the catalogue, it does not follow the channel.
An upcoming premiere is not noted, so it is queued once it is out. Subscriptions that existed before this
(scanned already, nothing noted) queue what their listing holds that is not in the library, as before.

Each queued item remembers the subscription that brought it (`queue.subscription`). **Unsubscribing** takes that
subscription's waiting and failed items out of the queue (ignored ones stay: they keep a rescan from re-adding
them); items queued before the column existed are matched by channel name and the person who subscribed.

Subscriptions are not YouTube's data and live in no sidecar. They are in the index (they survive `rebuild`), and
the state export (`.tubekeep/state/state.json`) carries them, so losing the database does not lose them.

## A scan

For each active subscription, each tab that is not `off` is listed with a **flat** extraction (`yt-dlp -J
--flat-playlist --playlist-items 1:N https://www.youtube.com/channel/<id>/videos`, the same for `/shorts`,
`/streams`, and `playlist?list=<id>`). Each entry that is not in the index and not in the queue in any state
(pending, failed, **ignored**) is queued with its title and channel already filled in.
The runner opens each video when it downloads it.

Left out of a scan, on purpose:

- **Upcoming and live-now entries**: there is nothing final to download yet; the next scan sees them again.
- **Private or deleted playlist entries** (`[Private video]`, `[Deleted video]`).
- **Ignored videos**: a video deleted with *delete and ignore* is never brought back by a subscription.
- **A tab the channel does not have** ("This channel does not have a shorts tab"): an empty list, not an error.

What happens when YouTube says no:

| Answer | Effect |
|---|---|
| The channel or playlist is gone, private, or an unknown error | written on that subscription (`last_error`); the scan goes on with the next |
| Bot wall, missing JS runtime, yt-dlp missing | the scan stops (`needs_fix`); fix the setup, then scan again |
| Throttled (429, "content isn't available, try again later") | the scan stops; nothing starts for 30 minutes |
| No network (no DNS answer, no route) | the scan stops; nothing starts for 5 minutes; nothing is marked failed |

Between two listings the scan pauses like the download runner: 10 s × a random factor in [0.5, 1.5).

After a scan that queued something, the server downloads it at once when `subscriptions.auto_start` is on (the
default). The CLI's `tubekeep scan` does the same unless `--queue-only`.

## Compared with TubeArchivist

Read from TA's source (`download/src/subscriptions.py`, `download/src/queue.py`, `channel/src/remote_query.py`,
`download/src/yt_dlp_base.py`, `appsettings/src/config.py`), 2026-12-18.

| TubeArchivist | tubekeep |
|---|---|
| per-tab sizes `channel_size`, `shorts_channel_size`, `live_channel_size`, `playlist_size` (default 50), `0` = off; per-channel overwrites | the same sizes with the same meaning, plus `all`; per-subscription sizes |
| lists with `extract_flat` and `playlist_items ":N:1"` on `/channel/<id>/<tab>`, to the full N every scan (~17 requests per tab for N = 500: YouTube pages hold 30) | the same for a first scan and a backfill. **A routine scan (0.2.3) asks for the first page only** (`--playlist-items 1:30`, one request): everything older was seen by earlier scans. Only when the whole page is new is the listing asked again to N. 11 channels × 2 tabs: ~370 requests a scan before, ~22 now |
| unless `extract_flat` is set, opens **every new video** (one more request each, plus its thumbnail) before queueing | queues from the flat entry; the runner opens the video once, when it downloads it |
| also builds each channel's metadata on every scan (one more request per channel) | the name comes from the listing itself |
| `rand_sleep(sleep_interval)` between URLs and between videos | the runner's pause between listings |
| skips what is indexed, pending or ignored | the same (any queue state) |
| upcoming streams are queued | left for a later scan |
| "This channel does not have a … tab" → nothing | the same |
| bot message → sleep, abort the task; DNS failure → abort | stop the scan (`needs_fix` / `back_off`) |
| `auto_start`: queue at the top and download (default off); scheduled `download_pending` otherwise | `auto_start` default on: tubekeep has no separate download schedule, so a scan that finds something downloads it |
| subscribing via a video URL subscribes to its channel | the same |
| Celery beat cron per task (`update_subscribed`, `check_reindex`, `run_backup`, …) | three settings (below) |

## The schedule

Settings → Schedule (`schedule` in `settings.json`):

| Setting | Default | What |
|---|---|---|
| `scan_every_hours` | 8 | scan every active subscription this often; 0 = only by hand |
| `refresh_at_hour` | 3 | refresh what is due (REFRESH.md) once a day at this local hour; none = by hand |
| `backup_at_hour` | 4 | the daily index backup; none = never |

The scheduler checks once a minute. When each task last ran is kept in the index (`meta`), so restarting the
server neither repeats today's refresh nor forgets that a scan is due. While YouTube's back-off holds, the
runner refuses new tasks and the scheduler simply asks again a minute later. Times are the server's local time
(`TZ`).

## Backups

The videos and every sidecar are plain files, and `tubekeep rebuild` recreates the index from them. What only the
index holds (accounts, tokens, watch progress, the queue, subscriptions) is also exported to
`.tubekeep/state/state.json` after every task. On top of that, a **daily copy of the index**
(`.tubekeep/backups/index-YYYY-MM-DD.db`, made with SQLite's `VACUUM INTO`, consistent while the server runs) is
kept, the newest `backups.keep` (default 7). To restore one, stop the server and copy it over `index.db`.

TA needs Elasticsearch snapshots because its index is opaque; tubekeep's backup is one small file.

## Notifications

Through [Apprise](https://github.com/caronc/apprise), as TA does: install the `apprise` program next to tubekeep
and put one URL per service in Settings → Notifications (`ntfy://host/topic`, `tgram://token/chat`,
`mailto://…`). Messages:

- **downloads finished** (`on_downloads`): "3 videos downloaded, 1 failed";
- **a scan found videos** (`on_scan`): "the subscriptions brought 4 new videos";
- **something needs you** (`on_problems`): a stopped task (bot wall, broken setup, YouTube slowing us down),
  failed downloads, subscriptions that could not be listed.

They are sent from a thread of their own: a slow or missing `apprise` never holds up the runner; a failure is a
line in the server's log.

## Cookies

Settings → Cookies takes a Netscape `cookies.txt` (exported from a browser signed in to a spare YouTube account).
It is stored as `.tubekeep/cookies.txt` (mode 0600), and yt-dlp uses it for every call from then on and writes
rotated cookies back into it, as TA does with its stored cookie. `serve --cookies FILE` names another path.

Without a cookies file, tubekeep keeps a short-lived jar of its own (`.tubekeep/session-cookies.txt`, renewed
after 30 minutes, TA's `cookie_temp`), so consecutive requests look like one visitor rather than a new one
each time.
