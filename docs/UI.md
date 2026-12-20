# UI design

A lean web UI with YouTube's structure, so nothing has to be learned, and a calm, dense, hairline-separated skin.
It is a single-page app served by the tubekeep binary itself.

## What is there

Sign-in, the shell, Home (continue watching, newest), Library and *Gone from YouTube* with type filters,
Channels, a channel's page, Subscriptions, Playlists (YouTube's and your own), Watch later, History, Search
(TubeArchivist's syntax, with suggestions and a search inside what is said), Downloads (add, the runner live
over SSE, the queue), Settings (theme, playback, SponsorBlock per category, password, API tokens, accounts, the
library's settings, Jellyfin, cookies).

tubekeep's own player and the full watch page — see [The player](#the-player) and [Watch page](#watch-page).

On a phone, tubekeep is an installable web app (manifest, icons) with a **share target**: "Share → tubekeep" in
YouTube's app opens [the share sheet](#the-share-sheet).

Checked in headless Chromium against the real binary:
- `web/test/smoke.mjs`: every page at 1440×900 (dark) and 390×844 (light), failing on any console error, failed
  request or missing element, plus "a card opens the watch page and the video's metadata loads from the server",
  the manifest's share target, the share sheet (a kept video, text without a link, signing in mid-share);
- `web/test/player.mjs`: the player on the test video (see [The player](#the-player));
- `npm test` (`web/test/unit.mjs`): the pure logic — SponsorBlock decisions, keys, WebVTT, timestamps in text,
  the first subtitle track, finding the link in what another app shared.

Size: 141 KB of JavaScript, 50 KB gzipped (the budget is 150 KB).

## Principles

- **Lean.** Svelte 5 + Vite, no UI kit, no router library, no icon font. Target: under 150 KB of JavaScript.
- **Familiar.** A top bar with search, a left column with places and channels, 16:9 thumbnails, a watch page with
  the player on the left and what to watch next on the right.
- **Calm and dense.** Surfaces separated by fill, 1 px hairlines at edges, 14 px base type, few colours: one accent.
- **Phone-first where it matters.** The add flow, the player and the watch-later list must work one-handed.
- **One way to do a thing.** A thumbnail and a title open the same watch page; every list uses the same view controls.

## Technology

| Piece | Choice |
|---|---|
| Framework | Svelte 5 (runes), built with Vite |
| Routing | the History API with real paths (`/watch/<id>`, `/channel/<id>`), no hash routes |
| Styling | one `app.css` with design tokens; component classes prefixed (`tk-…`) so nothing leaks |
| Icons | inline SVG paths in one `Icon.svelte` (lucide-style strokes) |
| State | module-level `*.svelte.js` stores; user preferences in one validated localStorage object |
| Live updates | one Server-Sent Events stream for tasks and downloads (no per-page polling) |
| Serving | embedded in the binary; hashed assets cached forever, `index.html` never |

## Design tokens

Dark is the default; `auto` follows the system; `light` and `dim` (slate, between the two) are the alternatives,
chosen in Settings and applied before the first paint.

| Token | Dark | Light | Use |
|---|---|---|---|
| `--bg` | `#101216` | `#eceef2` | page |
| `--bg-pane` | `#16181d` | `#ffffff` | content area |
| `--bg-elev` | `#1c1f26` | `#f4f5f8` | cards, buttons, menus |
| `--txt` / `--txt-dim` / `--txt-faint` | `#dcdfe5` / `#9aa1ad` / `#767e8b` | `#0b0d12` / … | text levels |
| `--accent` | `#8aa4ff` | `#4864dd` | the one colour: links, progress, focus |
| `--danger` / `--ok` | `#f28b8f` / `#86d1a0` | `#d4464f` / `#2f9e5c` | errors, success |
| `--line` | `rgba(255,255,255,.09)` | `rgba(15,23,42,.16)` | hairlines |
| `--radius` / `--radius-sm` | `10px` / `6px` | | cards / controls |
| type | 14 px base; Inter or the system sans | | |

Player-only colours: SponsorBlock categories use SponsorBlock's own palette (sponsor green, self-promotion yellow,
interaction purple, intro/outro cyan…) so they read the same as in the extension people know.

## The shell

```
┌───────────────────────────────────────────────────────────────────────────────────────────┐
│ ≡  tubekeep        [ Search the library…                         / ]    + Add   ◔ 2   (A) │  top bar
├──────────────┬────────────────────────────────────────────────────────────────────────────┤
│ ⌂ Home       │                                                                            │
│ ◷ Watch later│                         content (max 1500 px, centred)                      │
│ ▦ Library    │                                                                            │
│ ≣ Playlists  │                                                                            │
│ ↺ History    │                                                                            │
│ ⊘ Gone       │                                                                            │
│ ⇩ Downloads  │                                                                            │
│ ⚙ Settings   │                                                                            │
│──────────────│                                                                            │
│ CHANNELS     │                                                                            │
│ ◉ Channel A  │                                                                            │
│ ◉ Channel B •│  (dot = unwatched new videos)                                              │
│ …            │                                                                            │
└──────────────┴────────────────────────────────────────────────────────────────────────────┘
```

- **+ Add** opens the add dialog (below). **◔ 2** is the task tray: running downloads and jobs with progress; it
  shows a number while something runs and stays quiet otherwise.
- **≡** collapses the left column to icons (remembered).
- **Gone** lists videos YouTube no longer serves (private, deleted, blocked) — what the archive saved.
- Everyone may add videos and see **Downloads**; running, retrying, removing, deleting and the library's settings are for administrators.

### Phone (narrower than 860 px)

```
┌──────────────────────────────┐
│ tubekeep            🔍   (A) │
├──────────────────────────────┤
│                              │
│           content            │
│                              │
├──────────────────────────────┤
│  ⌂     ▦      ＋     ⇩    ◷  │  bottom tabs: Home · Library · Add · Queue · Watch later
└──────────────────────────────┘
```

Controls that appear on hover on a desktop are always visible on touch screens. Swipes never take over vertical
scrolling.

## Pages

### Home

```
Continue watching                                                         →
[▶ thumb ▬▬▬───] [▶ thumb ▬───────] [▶ thumb ▬▬▬▬▬──] [▶ thumb ▬▬─────]
Watch later  (12)                                                         →
[ thumb ] [ thumb ] [ thumb ] [ thumb ] [ thumb ]
Videos  [Recently uploaded ▾]   (the order: uploaded, archived, oldest, title, longest, shortest; remembered)
[ thumb ] [ thumb ] [ thumb ] [ thumb ]
[ thumb ] [ thumb ] [ thumb ] [ thumb ]          … more load as you scroll
```

A video card: 16:9 thumbnail with duration (bottom right), a progress bar if started, a ✓ when watched, a small
badge for *watch later* and for *gone from YouTube*; under it the title (2 lines), the channel, and
"3 days ago · 12:04".

### Library

The whole collection with one set of **view controls**, the same on every list page and remembered per page:

```
[▦ Grid | ≣ List | ▤ Table]   Type: All ▾   Watched: All ▾   Availability: All ▾   Sort: Uploaded ↓ ▾
```

The table view shows resolution, codecs, size and duration — useful for housekeeping. Selecting items (click the
corner check, shift-click for a range) opens a bar of bulk actions: mark watched, add to playlist, refresh,
Watch later, delete.

### Channel

```
┌───────────────────────── banner ─────────────────────────┐
(◉) Channel name   @handle · 1.2 M subscribers · 214 videos · 93 GB · 61 h      [Subscribed ✓]
Videos   Shorts   Live   Playlists   About   Queue
──────
(grid of the channel's videos, same view controls)
```

*About* holds the description, links and, for administrators, the channel's overrides (format, page sizes per tab,
keep default, auto-delete, SponsorBlock, playlist indexing). *Queue* shows what is waiting or ignored for this channel.

### Watch page

```
┌──────────────────────────────────────────────────────┐  ┌──────────────────────────────┐
│                                                      │  │ Playlist: Series name  3/12  │
│                      player                          │  │ ◀ previous    next ▶   ⟳ auto│
│                                                      │  ├──────────────────────────────┤
│▬▬▬▬▬▬▬▬▬▮▬▬▬|▬▬▬▬▬▬▬▬▬|▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬│  │ Similar                       │
│ ▶  ⏭  🔊─  1:02 / 12:40   · Chapter name   ⚙ CC ▭ ⛶ │  │ [thumb] title                │
└──────────────────────────────────────────────────────┘  │ [thumb] title                │
Title of the video                                         │ …                            │
(◉) Channel · 1.2 M     [Watch later ▾]  ✓ Watched  ＋ Playlist  ⇩  ⟳  🗑                │
2024-05-03 (2 years ago) · 12:40 · downloaded 3 days ago · 1080p60 AV1 · Opus · 1.2 GiB
Description (first lines, "more")  — timestamps are links that seek
Chapters: 0:00 Intro · 1:12 Part one · …
[ Comments 1 204 | Live chat | Transcript ]
```

- The line under the title ends with what the file is (`1080p60 AV1 · Opus · 1.2 GiB`); *More* shows a **File**
  section with every stream (codec, profile, size in pixels, frame rate, HDR, bit rate; audio channels, rate and
  language), the subtitles inside, and whether the cover, the info.json and chapters are in the file. It is read
  from the file itself by ffprobe and kept in the index (`media_info`, with the file's path and size, so a file
  update or a new file is read again): at download, after each file update, and by a background pass that reads
  every file the index has no details of yet (`GET /api/v1/videos/{id}/file`).
- **Transcript** lists the subtitle cues; the current one is highlighted and a click seeks there.
- **Live chat** replays a stream's chat in sync with the video.
- **Comments** are threads, newest or top first; the uploader's comments and hearts are marked. A comment that hides
  a spoiler below a run of blank lines (YouTube's "Read more" trick, often padded with invisible characters or lone
  dots) shows its top and a *Show the spoiler* link instead of the gap; shorter blank runs become one line.
- On a phone the side column moves below the description.

The watch page's line under the title also says the views and YouTube's comment count as of the last download or
refresh, and when the video was last checked on YouTube. Administrators get **Refresh** (into the next nightly
refresh's queue; the library's selection bar has it too) and **Share** (a share link, copied; docs/SHARING.md).

### Search

Typing in the top bar shows a dropdown with the best few videos, channels, playlists and transcript lines; Enter opens
the full results page, grouped by type, with counts and paging. Transcript hits show the line and open the video at
that second. The query syntax (`channel:`, `full:`, `lang:`, `active:no`, …) is explained one click away from the box.

### Downloads

```
Add: [ paste URLs or ids, one per line             ]  ☐ my Watch later  ☐ Download first  ☐ Audio only  [Add]

┌───────────┐ Downloading · Video 4 of 12 · 3 done · 1 failed
│  [cover]  │ Title of the video
│           │ Channel
└───────────┘ ✓ Reading  [Downloading]  Filing  Indexing  SponsorBlock
              Video stream · AV1 1080p
              45 % · 120 MiB of 260 MiB · 4.2 MB/s · 0:35 left
              ▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬▬────────────────────
▾ Just now (3)
  [Done]   Title                                   just now
  [Failed] dQw4w9WgXcY                             2 minutes ago
           YouTube does not serve this video: it was removed, or never existed
[Download the queue] [Refresh what is due] [Stop]

Queue  [All | Waiting | Next | Failed | Ignored]   cards or list
       each item: Now (download it now: first in line, the runner started) · Retry · Ignore · remove;
       the Waiting filter holds everything still to come, items made next first; a held-back item says after when
```

The section on top follows the runner as it works. Progress, stage changes and notes arrive over the event stream
and are drawn at once (no re-read of the snapshot first). A merged download fetches the video stream and then the
audio stream: the line above the bar says which, with its codec, so the bar running twice is explained. Between
two videos it counts down the pause ("Pausing 7 s before the next video, so YouTube is not hurried"). *Just now*
lists the last ten videos a run finished with, with the reason for each failure and for each video held back for
later, and the notes (a subtitle that would not convert, SponsorBlock unreachable). When nothing runs, the line
says how the last run went.

### Settings

One page; an index on the left marks the section in view. Each section is a card of rows, the explanation under
each label and the control on the right. For everyone: Appearance · Playback · Captions · SponsorBlock · Account
· API tokens. For administrators: Accounts · Comments · Subscriptions · Schedule · Notifications · Sharing ·
Jellyfin · Downloads · Existing files · Cookies and PO tokens · Library.

**Schedule** also holds the refresh's pace: how often every video is looked at again (90 days), how often gone
videos are (7), the subtitle fetches a night (60) and the slow lane's videos a night (10) (docs/REFRESH.md).
**Sharing** is the public pages' switch, the public list, what a shared video shows, the *Public* and *Never public*
lists and the share links with their views (docs/SHARING.md).

**Video quality** (Downloads) is two choices: the largest size (Best available, 4K, 1440p, 1080p, 720p, 480p,
360p) and the codec (Largest first, AV1 + Opus first, H.264 + AAC first; a codec chosen there wins over the size).
They are written as yt-dlp's `-f bv*+ba/b` and `-S …` (docs/YOUTUBE.md "Options per call"). *Custom* shows the two
raw strings instead, and a format string that cannot be read as the two choices (one typed by hand, or imported
from TubeArchivist) opens as Custom; a `[codec…]` filter there gets a warning, because yt-dlp has no such field.

### Background

The jobs that run besides downloads: *File updates* (docs/LAYOUT.md "Files brought in line"), the *Transcript
index*, the *Small pictures* and the *File details* (each media file's codecs, resolution and size read
into the index, the whole library the first time, then only new or rewritten files). Each shows its state (running, waiting, resting, paused, idle, off), what it is
doing, how far it is, when a rest or pause ends, and its last error. A job with a count says how long it has
left at its pace since its run began (rests included), once it has run two minutes and done 1 %.

The **Refresh** card: the run going on or the last one (per group what it took, what changed, tracks added,
subtitle fetches used of the night's budget, how it ended), what a refresh would take now, what the library still
lacks (and how much of it waits in the slow lane), and when the scan, the refresh and the backup run next.

### Statistics

The library in numbers (`GET /api/v1/stats/library`): videos, hours, size on disk, the share with subtitles and
with comments; size and hours by video codec, resolution (the smaller side), audio codec, container and upload
year; the 15 biggest channels; subtitle languages (by people, automatic); comments and live chats. Sizes cover the
files whose details the *File details* job has read, and the page says so while it is not done.

**Big files** (administrators): kept files above a resolution (720p, 1080p, 1440p), bigger than some GiB and at
least some minutes long, biggest first; *Download them again* queues each for a new download at most that high.
Only the media file is replaced when the new one is in (docs/LAYOUT.md "Replacing a file"); the queue shows such an
item as "kept already: only its file is downloaded again".

## The add dialog

```
┌ Add videos ───────────────────────────────────────────┐
│ [ https://youtu.be/…                                ] │
│ Recognised: 1 video                                   │
│   ☐ Add to my Watch later                             │
│                                      [Cancel] [Add]   │
└───────────────────────────────────────────────────────┘
```

The same choice appears in the browser extension (on YouTube's own pages) and in the phone's share sheet. Every
download is kept until someone deletes it: tubekeep never deletes on its own.

### The share sheet

Installed on a phone ("Add to home screen" / "Install app" in Chrome, Edge, Samsung Internet), tubekeep appears in
the system's share menu. The manifest's `share_target` opens `/share?title=&text=&url=` (GET: nothing to replay,
and a sign-in in between keeps the address, so the shared link survives it).

```
┌ Add to tubekeep ──────────────────────┐
│ Me at the zoo                         │
│ https://youtu.be/jNQXAC9IVRw?si=…     │
│ [ Add to Watch later ]  [ Just add ]  │   the last choice is the filled one
│ ☐ Download first                      │
└───────────────────────────────────────┘
```

- The link is the first `http(s)` link in `url`, then `text`, then `title` (YouTube's app sends it in `text`,
  often after the title), else a bare video id; trailing sentence punctuation is dropped. The server parses it.
- One tap sends it (`POST /api/v1/queue`). The answer: *Queued*, *Already in the library* (with **Watch it**), or
  the server's reason. Every signed-in user may add.
- No YouTube thumbnail is shown: the browser never contacts Google.
- Behind a sign-in proxy the manifest is fetched `crossorigin="use-credentials"`, so the proxy's cookie goes with
  it. Firefox for Android has no share targets; there, paste into Downloads → Add.
- `videoId` comes from the browser extension's `extension/lib.js` (one copy; see [EXTENSION.md](EXTENSION.md)).
- The icons are drawn by `web/scripts/icons.py` (Pillow).

## The player

Custom controls over the browser's `<video>` element.

- **One seek bar** carries the chapters (gaps), the "most replayed" heatmap (a faint curve above), SponsorBlock
  segments (coloured), what is buffered, and a hover time.
- **SponsorBlock**: each category set to Skip, Mute, Show or Ask. The check runs on every frame and asks "is the
  playhead inside a segment?", so a seek into a segment is handled too. Every skip shows "Skipped sponsor — Undo".
- **Keys** (ignored while typing in a field):

  | Key | Action |
  |---|---|
  | `k` / Space | play / pause |
  | `j` / `l` | −10 s / +10 s |
  | `←` / `→` | −5 s / +5 s |
  | `<` / `>` | slower / faster (0.25–3×, pitch kept) |
  | `0`–`9` | jump to 0–90 % |
  | `,` / `.` | frame back / forward (paused) |
  | `f` · `t` · `m` · `c` | fullscreen · theater · mute · captions |
  | `?` | this list |

- **Progress** is saved every 10 seconds, on pause and when the tab is hidden, per user. A video counts as watched
  at 50 % when it is under a minute long, 3 minutes before the end when it is over 15 minutes, and at 90 % otherwise.
- **On a phone**: double-tap the left or right side for ±10 s; lock-screen controls through Media Session;
  picture-in-picture; an audio-only mode.
- **Captions in picture-in-picture**: the browser's small window shows only the video, never what the player draws
  over it, so while it is open the same cues go into a native caption track that the browser draws there
  (Firefox, Zen and Chrome do); the player's own style does not apply in that window.
- **When the browser cannot play the file** (a codec it lacks), the player says so and offers the download, instead
  of a grey box.

### How it is built

`web/src/lib/player/`: `Player.svelte` (the element, the controls, the commands), `SeekBar.svelte`,
`sponsorblock.js` and `keys.js` (pure, unit-tested). The watch page's panels are in `web/src/lib/watch/`.

- **SponsorBlock.** `skipFrom(segments, t)` answers "where to jump from here": the end of the skip segment the
  playhead is in, chained through overlapping or touching ones (a sponsor running into a self-promotion is one
  jump). It runs on every presented frame (`requestVideoFrameCallback`), and on `seeked` and `timeupdate`
  so it works paused and where frame callbacks are missing. *Undo* seeks back to the segment's start and lets
  that segment play for the rest of the visit. *Mute* silences only while inside; the viewer's own mute is
  separate and survives it. *Ask* shows a "Skip …" button. A highlight (a point) shows "Jump to the highlight"
  until it is passed. Defaults: sponsor, self-promotion and interaction skip; the rest are only drawn.
- **Captions are drawn by the player**, not by the browser's `<track>`: the same WebVTT cues feed the captions Each line has its own box, stacked without overlap (a see-through background showed overlapping boxes as darker stripes); without a background the letters are outlined with shadows, which lie under every letter.
  and the transcript, the style (four sizes, a backdrop or a shadow) works the same in every browser, and the
  captions move up when the controls show. Captions on or off and a list of languages in order (empty: the
  browser's) are settings: a video opens with the first listed language it has, a track written by a person
  before an automatic one, or with none (never a language nobody asked for); a track chosen in the player turns
  captions on and moves its language to the front. The menu lists the wanted languages first, then the rest by
  name ("European Portuguese (auto)"), people's tracks before automatic ones.
- **Settings are per browser** (localStorage, validated like the theme): speed, volume, mute, theater,
  autoplay, captions (on, languages, style), and the nine SponsorBlock actions.
- **No request to Google.** Comment avatars and chat emoji images are not sent by the server; avatars are drawn
  from the name.
- **Comments**: threads with every reply under its top comment (a reply may answer a reply), pinned first,
  *Top* (YouTube's order at download) or *Newest*, 30 threads then 50 more at a time.
- **Live chat** replays beside the video, the messages up to the playhead (the last 150 drawn), following the
  bottom unless the viewer scrolled up.

`web/test/player.mjs` adds four SponsorBlock segments to the test video's JSON on the way to the page (the
19-second test video has none) and checks, in a real browser against the real binary: the custom controls,
chapter gaps, segments and heatmap drawn; `k`, `<`/`>` (pitch kept), `m`, `1`, `l`; a seek into the middle of a
sponsor skips it (paused), playing into one skips it, *Undo* lets it play; filler muted only inside; *Ask* and
the highlight buttons; captions from the WebVTT file; progress saved on pause and the video counted as watched;
the transcript seeks (and a line inside a sponsor lands after it); comments drawn without any request to Google;
theater, the settings menu, the key list; a file the browser cannot decode shows the message and the download;
on a touch phone, double-tap right / left seeks ±10 s.

Not done: an audio-only mode (the library keeps one file with picture and sound, so it would save nothing);
lock-screen controls are wired through Media Session but untested on a real phone.
