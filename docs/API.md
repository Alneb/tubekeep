# API v1

`tubekeep serve` exposes the API the web UI and the browser extension use. JSON in and out, snake_case. Every
error is `{"error": "<text for a human>"}` with a fitting status. Every response carries `X-Start-Timestamp`
(unix seconds of the server's start): when it changes, the UI reloads itself (an upgrade happened).

```
tubekeep serve [--listen 127.0.0.1:8090] [--auth login|proxy] [--library DIR] [--db FILE]
               proxy mode only: [--proxy-admin NAME]... [--dev-user NAME]
tubekeep user add <name> [--admin] | passwd <name> | rm <name> | ls | admin <name> on|off
tubekeep token add <user> <label…> | ls | rm <id>
```

The code is `crates/tubekeep-server` (`api.rs` routes, `worker.rs` runner thread, `media.rs` files, `auth.rs`).

## Who is asking

One mode per server, chosen with `--auth`. The two modes are never mixed, because accepting a proxy header on a
server that anyone can reach would let anyone claim any name.

**`--auth login` (the default)**: tubekeep's own accounts, like TubeArchivist's login page. Use it when no
authenticating proxy sits in front.

- Accounts are made with the CLI (`tubekeep user add <name> --admin`, the password asked twice, or read from
  stdin for scripts and `docker exec`) or by an administrator through `/api/v1/users`. A fresh server with no
  accounts says so in its startup log.
- Passwords: at least 8 characters, stored as argon2id hashes (crate defaults: 19 MiB, 2 passes).
- Sign-in sets `tubekeep_session` (`HttpOnly; SameSite=Lax`, 30 days, `Secure` when the proxy sends
  `X-Forwarded-Proto: https`). The index keeps only the token's SHA-256, so a copied database lets nobody sign
  in. A new password ends every session of that account; sign-out ends the current one server-side.
- Guessing: the 5th wrong password for a name locks that name for 1 minute, doubling per further failure up to
  1 hour (in memory). Known trade-off: someone can lock *your* name out for a while by guessing on purpose. An
  unknown name costs the same hashing time as a known one, so timing does not reveal which names exist.
- Any `Remote-User` header is ignored.

**`--auth proxy`**: a reverse proxy authenticates (for example Authelia behind nginx) and passes the user
name in `Remote-User`. Give the addresses the proxy connects from with `--trusted-proxy CIDR` (repeatable:
`--trusted-proxy 10.88.0.0/16`, `--trusted-proxy ::1`): the header from any other address is refused with 401,
so a service on the same network cannot claim a name. Without it the header is believed from anyone (the
startup log says so), and **tubekeep must then only be reachable through the proxy**; it binds to loopback by
default. A request without the header gets 401. `--dev-user` fills in a name when the header is
missing, for local development only. Administrators are the `--proxy-admin` names; with none, every user is an
administrator (a single-user setup). The account routes answer 409 in this mode.

**API tokens, in both modes**: for the browser extension and scripts, which can neither fill in a form nor pass
an authenticating proxy. Sent as `Authorization: Bearer tk_…`; TubeArchivist's `Authorization: Token tk_…` is
accepted too, so its extension's setting carries over.

- Made by a signed-in user (`POST /api/v1/tokens {label, scope?}`) or with
  `tubekeep token add <user> <label> [--scope queue]`. The secret (`tk_` + 64 hex) is shown **once**; the
  index keeps its SHA-256 only.
- **Scope**: `full` (the default) acts as its owner everywhere; `queue` may only add to the queue and read the
  queue, the runner's state, `/api/v1/me` and the counts (`/api/v1/stats`; 403 elsewhere). Give a plugin that
  only sends links, or a dashboard tile, a `queue` token: leaked, it cannot delete or download anything.
- A token acts as its owner with the owner's rights *as they are at each request*. In login mode the account
  must still exist (deleting it removes its tokens); in proxy mode no account is needed and `--proxy-admin`
  decides who is an administrator.
- A request carrying a tubekeep token (a value starting with `tk_`) is judged by the token alone: a bad token is
  401 even next to a good cookie or `Remote-User`, and a good one wins over both. Any other `Authorization` value
  is not tubekeep's and is ignored: an OpenID bearer token that the proxy checked itself (Authelia's
  `HeaderAuthorization`) reaches tubekeep with the proxy's `Remote-User`, which then decides.
- A token cannot make tokens (403): a leaked one must not be able to mint successors that outlive its
  revocation. A new password keeps tokens; each is revoked on its own (by its owner or an administrator). A token cannot change a password.
- The last use is recorded (to the minute) so forgotten tokens can be spotted and revoked.
- No CORS headers are sent: an extension with host permission for the server is not bound by CORS.
- With Authelia in front, a client that cannot sign in through it reaches tubekeep through a bypass rule (a
  path rule, or a key header the proxy checks) and authenticates with its token; the proxy must still overwrite
  `Remote-User`, and tubekeep ignores it whenever a token is present. A client that can sign in (an OpenID
  bearer, the portal's cookie) needs no token at all in proxy mode.

`GET /api/v1/auth` (public) answers `{"mode": "login" | "proxy"}` so the UI knows what to do with a 401.

Progress and watched state are **per user** (TubeArchivist keeps watched globally), keyed by name in both modes.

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
| POST | `/api/v1/settings/cookies/check` | admin | one request to YouTube (the Liked videos playlist, which answers only a signed-in account, as TA checks): `{signed_in, message}`; stale cookies are set aside on the way; 503 while YouTube's hold-off lasts |
| GET | `/api/v1/pot` | admin | the PO-token broker: `{browser_ready, browser_seen_at, browser_user, minted, last_minted_at, last_error {at, message}, fresh_seconds}`; 404 when the server runs without tubekeep's yt-dlp plugin |
| GET | `/api/v1/pot/next[?wait=false]` | admin | a browser's long poll (~25 s): `{id, content_binding, binding_type, context, client, video_id}` to mint, or 204; asking marks the browser as standing by for 90 s |
| POST | `/api/v1/pot/{id}` `{po_token}` or `{error}` | admin | the browser's answer (204; 404 when yt-dlp stopped waiting) |
| POST | `/pot/mint` | yt-dlp's plugin, with the key made at start (`X-Tubekeep-Key`) | `{content_binding, …}` → `{po_token}`; 503 at once when no browser stands by (yt-dlp then goes on without) |
| GET | `/api/v1/jellyfin` | admin | the Jellyfin sync: `{token, token_env, running, last}` (`token`: whether the API key is in the environment; the key itself is never sent); `last` is the last sync's `{at, dry_run, pairs \| error}` |
| GET | `/api/v1/jellyfin/users` | admin | Jellyfin's user names `{users}` (502 when Jellyfin cannot be reached or is not set up) |
| POST | `/api/v1/jellyfin/sync` `{dry_run}` | admin | syncs now and answers `{at, dry_run, pairs: [{tubekeep, jellyfin, items, matched, to_tubekeep, to_jellyfin, failed, error}]}`; a dry run changes nothing; 409 while one runs ([JELLYFIN.md](JELLYFIN.md)) |
| GET | `/api/v1/subscriptions` | user | `{subscriptions: [{id, kind, name, keep, limits, active, added_at, added_by, scanned_at, last_added, last_error}], defaults}` (SUBSCRIPTIONS.md) |
| POST | `/api/v1/subscriptions` `{target, limits?, scan?}` | admin | subscribes to a channel URL, `@handle`, playlist, or a video's channel (one request to YouTube to resolve it; 502 when YouTube does not answer); scans it at once unless `scan: false`: `{subscription, existed, scan_refused}` |
| PATCH | `/api/v1/subscriptions/{id}` `{limits?, active?}` | admin | changes one; answers it |
| DELETE | `/api/v1/subscriptions/{id}` | admin | unsubscribes (204); its videos stay |
| POST | `/api/v1/subscriptions/scan` `{ids?}` | admin | scans these, or every active one (202) |
| GET | `/api/v1/schedule` | user | what runs next and how the refresh goes: `{upcoming: {scan_at, refresh_at, backup_at}` (unix, null = off)`, last_refresh, due_now: {recheck, still_gone, ladder, missing, oldest, asked}, missing: {videos, tracks, videos_without_comments}, subtitles_per_night, comment_passes_per_night}`; `last_refresh` is the running refresh's report or the last one (docs/REFRESH.md "The report"); `due_now` also has `slow` and `queued`, `missing` has `slow`, and `slow_per_night` comes with the limits |
| GET | `/api/v1/stats/library` | user | the Statistics page: `{videos, seconds, bytes, files_read, without_file, video_codecs, audio_codecs, resolutions, containers, years: [{key, videos, bytes, seconds}], channels: [{id, name, videos, bytes, seconds}], with_subtitles, with_manual_subtitles, subtitle_tracks, languages: [{lang, manual, auto}], with_comments, with_live_chat, missing}`; sizes cover the `files_read` files |
| GET | `/api/v1/files/big?above=1080&min_gib=2&min_minutes=0` | admin | kept files whose smaller side is above `above`, bigger and at least that long, biggest first: `{above, files: [{id, title, channel_name, bytes, res, seconds, queued}], bytes, unread}` |
| POST | `/api/v1/files/big?…` (same query) | admin | queues each (not already queued) for a replacement at most `above` high: `{queued, above}` (docs/LAYOUT.md "Replacing a file") |
| PUT | `/api/v1/videos/<id>/refresh` `{queued}` | admin | into (or out of) the next nightly refresh's queue (docs/REFRESH.md "The queue"); 204, 404 when not in the library |
| GET | `/api/v1/shares` | admin | the share links: `[{token, kind, target, label, created_by, created_at, expires_at, views, path, working}]` |
| POST | `/api/v1/shares` `{target, expires_days?}` | admin | a share link to a video, channel or playlist (id or YouTube link) in the library: 201 with the link; docs/SHARING.md |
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
| GET | `/api/v1/problems` | admin | what failed in the background since the server started, newest first, at most 200: `[{seq, at, source, text, detail[]}]` (refresh, notifications, backups, Jellyfin, yt-dlp, subtitles, a run stopped by YouTube). The server's log has the same lines |
| POST | `/api/v1/tasks/download` | admin | drain the queue (202; 409 while YouTube's back-off holds) |
| POST | `/api/v1/tasks/refresh` `{ids?}` | admin | refresh these videos, or whatever is due (see REFRESH.md) |
| POST | `/api/v1/tasks/stop` | admin | stop the running task (yt-dlp killed, partial files kept and resumed later) |
| DELETE | `/api/v1/tasks/holdoff` | admin | end YouTube's hold-off now (`{lifted}`): the next run asks YouTube again; uploading cookies does the same |
| GET | `/api/v1/events` | user | server-sent events (below) |
| GET, HEAD | `/media/{id}` | user | the video file, with Range (206, 416) |
| GET | `/thumb/{id}` | user | `<stem>-thumb.jpg` |
| GET | `/subs/{id}/{lang}[.auto].vtt` | user | a subtitle track as WebVTT (the `url` of each entry in `subtitles`); 404 when only the original could be kept |
| GET | anything else | anyone | the web UI: `/assets/…` (hashed, cached a year) or `index.html` (never cached); unknown `/api/`, `/media/`, `/thumb/`, `/subs/` paths stay JSON 404s |

Pages: `page` from 1, `size` 1–200 (default 48). The answer is `{items, total, page, size}`. `total` counts
every match, not just the page.

**Card** (a video in a list): `id, title, channel_id, channel_name, upload_date (YYYY-MM-DD), duration_s, kind
(video|short|live), availability (public|unlisted|private|deleted|members_only|age_restricted|region_blocked|unknown),
keep (archive|watch-later:N), media_url (null without a file), thumb_url`.

**Full video** = the card plus `description, tags, language, channel_handle, subtitles [{lang, auto, url}],
has_comments, has_live_chat, added_at, availability_since, me {position_s, watched_at}, sponsorblock
{fetched_at, segments} | null, votes {likes, dislikes, rating, fetched_at} | null, history [...]` (the lines of
`<stem>.history.jsonl`, see LAYOUT.md).

**Adding** answers `{queued: [ids], skipped: [{target, reason}], run_refused: null | text}`. A channel or
playlist is skipped with the reason "subscribe to it": its videos come in through a subscription.

## Deleting

TubeArchivist's two buttons: **delete** and **delete and ignore** (`?ignore=true`; CLI `tubekeep delete <id>...
[--ignore]`). It cannot be undone; there is no trash folder, as in TA.

1. The files go first: every file of the channel folder named `<stem>.…` or `<stem>-…` (media, subtitles,
   sidecars, thumbnails, history, the `.was-` versions a refresh kept). The channel folder and its `tvshow.nfo`
   stay. If a file cannot be removed the deletion stops with an error and the index is left as it was, so a
   rescan shows exactly what remains.
2. Then the index forgets the video: its row, subtitles, history, search entry, SponsorBlock, votes, refresh
   schedule, every user's progress, and its queue item.
3. With *ignore*, a queue item in state `ignored` takes its place. Adding the video again (by hand now, by a
   subscription later) is refused with that reason, until someone retries it in the queue
   (`POST /queue/{id}/retry`, `tubekeep retry <id>`). The state export is rewritten at once, so the ignore
   survives losing the database.

The server refuses (409) to delete the video its runner is working on; the CLI holds the library's run lock
while it deletes, so it waits for no one and collides with nothing.

## Search

TubeArchivist's syntax, so habits carry over (`tubekeep_core::query`):

- A scope as the first word: `video:`, `channel:`, `playlist:`, `full:`. No scope searches videos and channels.
- Keys `key:value` per scope. `video:` takes `channel:` and `active:yes|no`. `channel:` takes `subscribed:`. `full:` takes `lang:`, `source:manual|auto` and `channel:`. A key is sticky:
  the words after it belong to it until the next key, so `video: rust channel:linus tech tips` means the term
  "rust" in channel "linus tech tips".
- Videos (SQLite FTS5): every word must be there, each also as the start of a longer word (`elephant` finds
  "elephants"), best match first. Channel and playlist names match any part (`jaw` finds "jawed"); playlists
  also by their channel and description. `fuzzy:` is accepted and reported as having no effect.
- `full:` searches what is said: every line of the subtitles (per video and language the written track, else
  the automatic one), with `lang:` (`en` also finds `en-GB`), `source:manual|auto` and `channel:`. The answer
  has `transcripts`: `{video (a card), start_s, text, lang, auto}` per line, best first; `/watch/<id>?t=<s>`
  opens the video there. The index follows the subtitle files on a thread of its own: at start (the first
  time it reads them all), after every run that brought or refreshed videos, and in `tubekeep rebuild`;
  until the first pass is done the answer's notes say how far it is.
- `subscribed:yes|no` keeps the channels that are (not) subscribed. `playlist:` searches the YouTube
  playlists and the asking user's own; the answer has `playlists` beside `videos` and `channels`.

What the query asked for but cannot be used comes back in `notes`, never dropped silently. Examples: a bad
`active:` value, `active:` on channels, `subscribed:` outside channels, and a transcript index still being
built.

Differences from TA: a word with a colon that is not a key stays a search term (TA splits on every colon and
fails on two), and `active:no` means *gone from YouTube* (private, deleted, members-only).

## Live events

`GET /api/v1/events` is an SSE stream. It starts with `event: status` (the same snapshot as `/tasks`), then sends
every runner event as `event: job`. The data is the runner's `Event` as JSON, tagged by `event`:
`run_started, item_started, described, stage, progress, wait, note, item_done, item_waiting, item_failed, pause, refreshed,
suspect, skipped, scan_started, scanned, run_finished`. `described` brings the title and channel once the metadata is
read (a video queued by id has neither before); `progress` comes at most four times a second with `part`, `stream`,
`downloaded_bytes` and `total_bytes`. `progress` also comes during the filing steps (the merge, the one pass), from the size of the file being written.
The web UI applies `described`, `stage`, `progress`, `wait` and `note` to its copy
of the snapshot at once and re-reads `/tasks` for the rest. A client that falls behind receives `event: lagged`
and should re-read `/tasks`.

## The runner inside the server

One background thread runs downloads, refreshes and subscription scans one at a time, under the same library
lock as the CLI. A scan that queued something is followed by a download run when `subscriptions.auto_start` is
on. A
`tubekeep run` in a shell and the server therefore never download at once; the second one reports the lock in
`status.problem`. Requests that arrive during a run are coalesced: several "download" clicks become one run,
and refresh ids are merged. When YouTube throttles (`run_end: back_off`), new tasks are refused with 409 until
`blocked_until`. After each task the state export is rewritten, and a notification is sent if the settings ask for one.

A second thread, the scheduler, looks at the clock once a minute: it asks for a scan every
`schedule.scan_every_hours`, a refresh of what is due once a day at `schedule.refresh_at_hour`, and makes the
daily index backup at `schedule.backup_at_hour` (`VACUUM INTO .tubekeep/backups/index-<date>.db`, the newest
`backups.keep` kept). When each last ran is kept in the index, so a restart repeats nothing.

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

## Privacy

Comment avatars and chat emoji images are left out of the answers on purpose: they live on Google's servers, and
drawing them would tell Google who watches what. The UI draws a local avatar from the name instead.

## Public pages

`/s/…` (docs/SHARING.md) is HTML, not API: no sign-in, no `Remote-User`, a strict CSP, one "not found" for every
refusal. A video's answer (`GET /api/v1/videos/<id>`) also carries `counts: {views, likes, comments}` (YouTube's, from
the saved info.json) and `refresh: {checked_at, queued}`; a queue item carries `replace_height`. Problems
(`GET /api/v1/problems`) are kept in `.tubekeep/problems.json` and survive a restart.

