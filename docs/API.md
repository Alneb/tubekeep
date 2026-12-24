# API

The web app and the browser extension use this API, and so can you. Requests and answers are JSON. An
error is `{"error": "a sentence"}` with a fitting status. Within version 1.x, routes and fields are
only added.

```sh
curl -H "Authorization: Bearer tk_…" https://tube.example.com/api/v1/queue \
  --json '{"targets": ["https://youtu.be/jNQXAC9IVRw"]}'
```

## Tokens

Make one in **Settings → API tokens** or with `tubekeep token add NAME LABEL`. It is shown once.

- A `full` token can do what its owner can. A `queue` token (`--scope queue`) can only add videos and
  read the queue and counts, which is enough for scripts and dashboards.
- Send it as `Authorization: Bearer tk_…`.
- It works in both sign-in modes. Behind a sign-in proxy, the proxy must let these requests through.
- A token cannot make other tokens or change a password.

"admin" in the table means an administrator, "user" anyone signed in.

## Routes

| Method | Path | Who | What |
|---|---|---|---|
| GET | `/health` | anyone | `ok` |
| GET | `/api/v1/auth` | anyone | `{mode}`: `login` or `proxy` |
| POST | `/api/v1/login` `{name, password}` | anyone | login mode: sets the session cookie, answers `{name, admin}`; 401 wrong, 429 locked |
| POST | `/api/v1/logout` | anyone | ends the session, clears the cookie (204) |
| GET | `/api/v1/users` | admin | accounts `[{name, admin, created_at}]` |
| POST | `/api/v1/users` `{name, password, admin?}` | admin | creates an account (201; 409 taken) |
| DELETE | `/api/v1/users/{name}` | admin | deletes an account, not your own (watch progress stays) |
| PUT | `/api/v1/users/{name}/password` `{password}` | self or admin | new password; signs that account out everywhere |
| GET | `/api/v1/tokens[?all=true]` | user | your API tokens (`all`: everyone's, administrators) `[{id, user, label, created_at, last_used_at, scope}]` |
| POST | `/api/v1/tokens` `{label, scope?}` | user, not by token | a new token (`scope`: `full` or `queue`): `{id, label, scope, token}` (201), the secret shown once |
| DELETE | `/api/v1/tokens/{id}` | owner or admin | revokes it (204) |
| GET | `/api/v1/me` | user | `{name, admin}` |
| GET | `/api/v1/settings` | admin | the library's settings (`<library>/.tubekeep/settings.json`, defaults filled in): `{downloads: {format, container, rate_limit_kib, throttled_rate_kib, pot_provider_url, comments {max, replies_per_thread, deep_max, deep_after_days, pause_ms, sort}, …}, subscriptions {videos, shorts, streams, playlist, keep, auto_start}, schedule {scan_every_hours, refresh_at_hour, backup_at_hour}, notifications {urls, on_downloads, on_scan, on_problems}, backups {keep}}` |
| PUT | `/api/v1/settings` | admin | replaces them (missing keys: defaults); 400 for values that look like mistakes (see COMMENTS.md); the runner reads them at its next task |
| GET | `/api/v1/settings/cookies` | admin | the cookies file yt-dlp uses: `{present, bytes, modified, youtube_cookies}` |
| PUT | `/api/v1/settings/cookies` (body: the file) | admin | replaces it (Netscape format with youtube.com cookies, else 400); written with mode 0600 |
| DELETE | `/api/v1/settings/cookies` | admin | removes it (204); tubekeep's own short-lived session takes over |
| POST | `/api/v1/settings/cookies/check` | admin | one request to YouTube (the Liked videos playlist, which answers only a signed-in account): `{signed_in, message}`; stale cookies are set aside on the way; 503 while YouTube's hold-off lasts |
| GET | `/api/v1/pot` | admin | the PO-token broker: `{browser_ready, browser_seen_at, browser_user, minted, last_minted_at, last_error {at, message}, fresh_seconds}`; 404 when the server runs without tubekeep's yt-dlp plugin |
| GET | `/api/v1/pot/next[?wait=false]` | admin | a browser's long poll (~25 s): `{id, content_binding, binding_type, context, client, video_id}` to mint, or 204; asking marks the browser as standing by for 90 s |
| POST | `/api/v1/pot/{id}` `{po_token}` or `{error}` | admin | the browser's answer (204; 404 when yt-dlp stopped waiting) |
| POST | `/pot/mint` | yt-dlp's plugin, with the key made at start (`X-Tubekeep-Key`) | `{content_binding, …}` → `{po_token}`; 503 at once when no browser stands by (yt-dlp then goes on without) |
| GET | `/api/v1/own` | user | your own videos on their way ([MANUAL.md](MANUAL.md)): `{folder, uploads, piece}`; `folder` (admin) is `{name, settle_s, folders: [{name, state, videos, left: [{file, why}]}]}`, `uploads` yours (admin: everyone's) `[{id, user, started_at, into, files: [{name, size, have}], videos: [{file, title, outcome}]}]`; `outcome` is null, `{state: "added" or "already", id, title}` or `{failed}` |
| POST | `/api/v1/own/plan` `{files: [{name, size, modified}]}` | user | what the names would become, one group per top folder; keeps nothing |
| POST | `/api/v1/own/uploads` `{into, files, wishes}` | user | starts an upload (201). `into`: `{channel: id}` or `{name}`; `wishes`: `{file: {title, date, not_youtube}}` |
| PUT | `/api/v1/own/uploads/{id}/{n}?offset=` (body: bytes) | owner or admin | a piece (16 MiB at most) of file `n`: `{have}`; 409 with `have` when that is not where the file ends: go on there |
| POST | `/api/v1/own/uploads/{id}/again` `{not_youtube?}` | owner or admin | tries what failed once more (202) |
| DELETE | `/api/v1/own/uploads/{id}` | owner or admin | stops it and removes what arrived (204) |
| POST | `/api/v1/own/folder/look` | admin | looks into "Add videos here" now (202) |
| PATCH | `/api/v1/own/videos/{id}` `{title?, date?, description?, into?}` | admin | changes an own video (204); 400 for a YouTube one |
| PUT | `/api/v1/own/videos/{id}/picture` (body: JPEG, PNG or WebP) | admin | its thumbnail (204) |
| POST | `/api/v1/own/videos/{id}/frame` `{at}` | admin | the frame at that second becomes its thumbnail (204) |
| PATCH | `/api/v1/own/channels/{id}` `{name}` | admin | an own channel's name (204) |
| PUT | `/api/v1/own/channels/{id}/picture` (body: a picture) | admin | an own channel's picture (204) |
| GET | `/api/v1/jellyfin` | admin | the Jellyfin sync: `{token, token_env, running, last}` (`token`: whether the API key is in the environment; the key itself is never sent); `last` is the last sync's `{at, dry_run, pairs \| error}` |
| GET | `/api/v1/jellyfin/users` | admin | Jellyfin's user names `{users}` (502 when Jellyfin cannot be reached or is not set up) |
| POST | `/api/v1/jellyfin/sync` `{dry_run}` | admin | syncs now and answers `{at, dry_run, pairs: [{tubekeep, jellyfin, items, matched, to_tubekeep, to_jellyfin, failed, error}]}`; a dry run changes nothing; 409 while one runs |
| GET | `/api/v1/subscriptions` | user | `{subscriptions: [{id, kind, name, keep, limits, active, added_at, added_by, scanned_at, last_added, last_error}], defaults}` |
| POST | `/api/v1/subscriptions` `{target, limits?, scan?}` | admin | subscribes to a channel URL, `@handle`, playlist, or a video's channel (one request to YouTube to resolve it; 502 when YouTube does not answer); scans it at once unless `scan: false`: `{subscription, existed, scan_refused}` |
| PATCH | `/api/v1/subscriptions/{id}` `{limits?, active?}` | admin | changes one; answers it |
| DELETE | `/api/v1/subscriptions/{id}` | admin | unsubscribes (204); its videos stay |
| POST | `/api/v1/subscriptions/scan` `{ids?}` | admin | scans these, or every active one (202) |
| GET | `/api/v1/schedule` | user | what runs next and how the refresh goes: `{upcoming: {scan_at, refresh_at, backup_at}` (unix, null = off)`, last_refresh, due_now: {recheck, still_gone, ladder, missing, oldest, asked}, missing: {videos, tracks, videos_without_comments}, subtitles_per_night, comment_passes_per_night}`; `last_refresh` is the running refresh's report or the last one; `due_now` also has `slow` and `queued`, `missing` has `slow`, and `slow_per_night` comes with the limits |
| GET | `/api/v1/stats/library` | user | the Statistics page: `{videos, seconds, bytes, files_read, without_file, video_codecs, audio_codecs, resolutions, containers, years: [{key, videos, bytes, seconds}], channels: [{id, name, videos, bytes, seconds}], with_subtitles, with_manual_subtitles, subtitle_tracks, languages: [{lang, manual, auto}], with_comments, with_live_chat, missing}`; sizes cover the `files_read` files |
| GET | `/api/v1/files/big?above=1080&min_gib=2&min_minutes=0` | admin | kept files whose smaller side is above `above`, bigger and at least that long, biggest first: `{above, files: [{id, title, channel_name, bytes, res, seconds, queued}], bytes, unread}` |
| POST | `/api/v1/files/big?…` (same query) | admin | queues each (not already queued) for a replacement at most `above` high: `{queued, above}` |
| PUT | `/api/v1/videos/<id>/refresh` `{queued}` | admin | into (or out of) the next nightly refresh's queue; 204, 404 when not in the library |
| GET | `/api/v1/shares` | admin | the share links: `[{token, kind, target, label, created_by, created_at, expires_at, views, path, working}]` |
| POST | `/api/v1/shares` `{target, expires_days?}` | admin | a share link to a video, channel or playlist (id or YouTube link) in the library: 201 with the link |
| DELETE | `/api/v1/shares/<token>` | admin | removes it (204) |
| GET | `/api/v1/stats` | user | counts: videos, channels, shorts, live, gone, seconds, queue_pending, queue_failed |
| GET | `/api/v1/videos?channel=&kind=&gone=&watched=&sort=&page=&size=` | user | the library as a page of cards; `watched=true\|false` narrows to what you did (not) watch; `sort` is newest (default), oldest, added, title, longest or shortest |
| GET | `/api/v1/videos/{id}` | user | one video in full (below) |
| DELETE | `/api/v1/videos/{id}[?ignore=true]` | admin | deletes the video and its files (below): `{removed_files, ignored, warning}` |
| POST | `/api/v1/videos/{id}/progress` `{position_s}` | user | saves the position; `{watched}` says whether it now counts as watched |
| PUT | `/api/v1/videos/{id}/watched` `{watched}` | user | marks watched / unwatched (204) |
| GET | `/api/v1/videos/{id}/timeline` | user | `{chapters [{start_s, end_s, title}], heatmap [{start_s, end_s, value 0–1}]}` from the info.json; both empty when the video has none |
| GET | `/api/v1/videos/{id}/comments` | user | every kept comment, flat, in yt-dlp's order: `[{id, parent, author, text, likes, timestamp, pinned, hearted, by_uploader, verified}]`; `parent` is null for a top-level comment, else the id it answers (a reply may answer a reply). `[]` when none were kept |
| GET | `/api/v1/videos/{id}/live_chat` | user | a stream's chat replay, sorted: `[{at_ms, author, text, paid, member}]`; `[]` when there is none |
| GET | `/api/v1/mine?ids=a,b,…` | user | your `{id: {position_s, watched_at}}` for up to 200 videos (a page of cards); videos you never touched are left out |
| GET | `/api/v1/continue` | user | the user's started, unfinished videos (cards) |
| GET | `/api/v1/history?page=&size=` | user | the user's history: videos they started or marked watched, newest first (page of cards) |
| GET | `/api/v1/later?page=&size=` | user | the user's Watch later list, oldest first (page of cards) |
| PUT | `/api/v1/videos/{id}/later` | user | `{"later": true\|false}`: put the video on your Watch later list or take it off; the video's detail says `later` |
| GET | `/api/v1/playlists` | user | YouTube's playlists and your own (own first): `{id, kind: youtube\|user, mine, title, description, channel_id, channel_name, updated_at, items, held, thumb_url}` |
| POST | `/api/v1/playlists` | user | `{title, videos?}`: a new playlist of yours → `{id}` (ids of your own start with `tk-`) |
| GET | `/api/v1/playlists/{id}` | user | one playlist and its `entries` in order: `{pos, id, title, channel_name, card}`; `card` is null for entries the archive does not hold. Another user's own playlist answers 404 |
| PATCH | `/api/v1/playlists/{id}` | user | `{title?, description?}`, your own only |
| DELETE | `/api/v1/playlists/{id}` | user | your own only; the videos stay |
| PUT | `/api/v1/playlists/{id}/items` | user | `{videos: [id…]}`: the whole new order of your own playlist (add, remove and move are this); every video must be in the library |
| GET | `/api/v1/search?q=&page=&size=` | user | search (syntax below) |
| GET | `/api/v1/suggest?q=` | user | while typing (2+ characters): `{channels: [{id, name}], videos: [{id, name}]}`, up to 5 channels and 8 titles; the last word matches as a prefix |
| GET | `/api/v1/channels?page=&size=` | user | channels by name, with video counts |
| GET | `/api/v1/channels/{id}` | user | one channel |
| GET | `/api/v1/queue` | user | the download queue |
| GET | `/api/v1/videos/{id}/file` | user | what the media file holds, as ffprobe read it (kept in the index while the file's path and size are the same, else read now): `{container, size_bytes, duration_s, bit_rate, video[{codec, profile, width, height, fps, bit_rate, hdr}], audio[{codec, channels, sample_rate, bit_rate, language, default}], subtitles[{codec, language}], cover, attachments[], chapters}` |
| POST | `/api/v1/queue` `{targets, later?, priority?, audio_only?, run?}` | user | queues URLs or ids; starts the runner unless `run: false`. `later`: also on the asking user's Watch later list (it shows there once downloaded; the answer says `later`); the old `keep: "watch-later"` means the same, and every download is kept. `audio_only`: download only the best audio stream (an `.m4a` or `.opus` file; no video fetched, nothing merged). Queue items say `audio_only`; a subscription's `limits.audio_only` queues what it finds that way |
| DELETE | `/api/v1/queue/{id}` | admin | removes an item (204) |
| POST | `/api/v1/queue/{id}/retry` | admin | a failed or ignored item back to pending, attempts reset |
| POST | `/api/v1/queue/{id}/now` | admin | download this item now: first in line (priority), wait and attempts cleared, the runner started; a run already going takes it next. `{run_refused}` says why the runner did not start (YouTube's hold-off) |
| GET | `/api/v1/tasks` | user | the runner's status snapshot: `{running, queued, current, run, pause_until, recent, last_end {reason, message?, until?}, last_end_at, last_end_task, blocked_until, problem, problems_seq}`. `current`: the video being worked on, `{id, title, channel, stage, detail, part, stream, fraction, downloaded_bytes, total_bytes, speed, eta_seconds, notes[], started_at, steps[], wait_until?, wait_why?}`; `steps` are its stages as they began, `{stage, detail, at}` (unix seconds: each lasted until the next began), and `wait_until`/`wait_why` a wait inside the video (yt-dlp's spacing between subtitle files, or YouTube asking for one); `part` is what yt-dlp fetches (`video`, `audio`, `video_audio`, `subtitles`, `thumbnail`, `other`; a merged download fetches the video stream, then the audio) and `stream` its format `{format_id, vcodec, acodec, height}`. `run`: `{total, done, failed, waiting}` of the run going on, or of the last one. `pause_until`: when the pause between two videos ends (unix seconds). `recent`: the last ten videos a run finished with, newest first, `{id, title, outcome: done/failed/waiting, text, notes[], at, until?, started_at?, ended_at, steps[]}`. `problems_seq` is the newest background problem's number (the UI's badge counts the ones newer than the last it showed) |
| GET | `/api/v1/background` | user | the jobs besides the runner (file updates, transcript index, small pictures): `[{id, name, state: running/waiting/resting/paused/idle/off, detail, done?, total?, until?, last_error?, failed, updated_at}]` |
| GET | `/api/v1/problems` | admin | what failed in the background, newest first, at most 200, kept over restarts: `[{seq, at, source, text, detail[], count, first_at, solved_at}]`. `solved_at`: since when it works again (Jellyfin only), `null` when not known (refresh, notifications, backups, Jellyfin, yt-dlp, subtitles, a run stopped by YouTube). The server's log has the same lines |
| POST | `/api/v1/tasks/download` | admin | drain the queue (202; 409 while YouTube's back-off holds) |
| POST | `/api/v1/tasks/refresh` `{ids?}` | admin | refresh these videos, or whatever is due (see REFRESH.md) |
| POST | `/api/v1/tasks/stop` | admin | stop the running task (yt-dlp killed, partial files kept and resumed later) |
| DELETE | `/api/v1/tasks/holdoff` | admin | end YouTube's hold-off now (`{lifted}`): the next run asks YouTube again; uploading cookies does the same |
| GET | `/api/v1/events` | user | server-sent events (below) |
| GET, HEAD | `/media/{id}` | user | the video file, with Range (206, 416) |
| GET | `/thumb/{id}` | user | `<stem>-thumb.jpg` |
| GET | `/thumb/{id}/at/{second}` | user | the picture where a chapter starts (`start_s` rounded down), 320 wide; made from the file with ffmpeg the first time, then kept in the cache. 404 for any other second, and without a file |
| GET | `/subs/{id}/{lang}[.auto].vtt` | user | a subtitle track as WebVTT (the `url` of each entry in `subtitles`); 404 when only the original could be kept |
| GET | anything else | anyone | the web UI: `/assets/…` (hashed, cached a year) or `index.html` (never cached); unknown `/api/`, `/media/`, `/thumb/`, `/subs/` paths stay JSON 404s |

Pages: `page` from 1, `size` 1–200 (default 48). The answer is `{items, total, page, size}`. `total` counts
every match, not just the page.

**Card** (a video in a list): `id, title, channel_id, channel_name, upload_date (YYYY-MM-DD), duration_s, kind
(video|short|live), availability (public|unlisted|private|deleted|members_only|age_restricted|region_blocked|unknown),
keep (archive|watch-later:N), media_url (null without a file), thumb_url, bytes, height, vcodec`; the last three describe the media file and are
null until it has been read (the background job “File details”).

**Full video** = the card plus `description, tags, language, channel_handle, subtitles [{lang, auto, url}],
has_comments, has_live_chat, added_at, availability_since, me {position_s, watched_at}, sponsorblock
{fetched_at, segments} | null, votes {likes, dislikes, rating, fetched_at} | null, history [...]` (the lines of
`<stem>.history.jsonl`, see [LAYOUT.md](LAYOUT.md)).

**Adding** answers `{queued: [ids], skipped: [{target, reason}], run_refused: null | text}`. A channel or
playlist is skipped with the reason "subscribe to it": its videos come in through a subscription.

## Deleting

`DELETE /api/v1/videos/{id}` deletes the video and all files that belong to it. There is no way back.
With `?ignore=true` it is also remembered as ignored, so that no subscription brings it back; retry it
in the queue to lift that. The video being downloaded right now cannot be deleted (409).

## Search syntax

| | |
|---|---|
| `rust talk` | videos and channels with every word; words may be cut short at the end |
| `video: rust channel:some name` | only videos, in this channel |
| `video: active:no` | videos that are gone from YouTube |
| `channel: subscribed:yes` | channels you are (not) subscribed to |
| `playlist: name` | playlists |
| `full: words lang:en source:manual` | what is said in videos: lines of the subtitles, by language, `manual` or `auto`, and `channel:` |

A key such as `channel:` applies to all words up to the next key. The answer's `notes` say when part
of a search could not be used. The syntax is TubeArchivist's.

## Live events

`GET /api/v1/events` is an SSE stream. It starts with `event: status` (the same snapshot as `/tasks`), then sends
every runner event as `event: job`. The data is the runner's `Event` as JSON, tagged by `event`:
`run_started, item_started, described, stage, progress, wait, note, item_done, item_waiting, item_failed, pause, refreshed,
suspect, skipped, scan_started, scanned, run_finished`. `described` brings the title and channel once the metadata is
read (a video queued by id has neither before); `progress` comes at most four times a second with `part`, `stream`,
`downloaded_bytes` and `total_bytes`. `progress` also comes during the filing steps (the merge, the one pass), from the size of the file being written.
A client that falls behind receives `event: lagged`
and should re-read `/tasks`.

## A dashboard tile

[Homepage](https://gethomepage.dev)'s `customapi` widget shows the counts. Make a `queue` token
(`tubekeep token add <user> homepage --scope queue`) and point the widget at tubekeep directly (not through a
sign-in proxy):

```yaml
- tubekeep:
    href: https://tube.example
    widget:
      type: customapi
      url: http://tubekeep:8090/api/v1/stats
      headers:
        Authorization: Bearer {{HOMEPAGE_VAR_TUBEKEEP_TOKEN}}
      mappings:
        - { field: videos, label: Videos, format: number }
        - { field: channels, label: Channels, format: number }
        - { field: queue_pending, label: Queued, format: number }
        - { field: queue_failed, label: Failed, format: number }
```

