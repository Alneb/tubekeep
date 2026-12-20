# tubekeep

A self-hosted YouTube archive and watch-later library, written in Rust.

Add a video, a channel or a playlist; tubekeep downloads it with [yt-dlp](https://github.com/yt-dlp/yt-dlp),
keeps everything that comes with it next to the video as plain files, and gives you a fast web UI to watch it,
on a computer or a phone, alone or as a household.

- **One process, one SQLite file.** No Elasticsearch, no Redis, no job broker.
- **The files are the truth.** The database is only an index: delete it and `tubekeep rebuild` recreates it
  from the library on disk.
- **Keeps everything yt-dlp can give**: the original streams (no forced remux), the full `info.json`, every
  manual subtitle in its original format plus SRT/VTT, automatic captions in the video's own language,
  comment threads, live-chat replays, thumbnails, chapters, SponsorBlock segments and dislike counts.
- **Readable file names, never renamed**: `Channel Name [UC…]/2024-05-03 Title [videoId].mkv`, with
  Jellyfin/Kodi `.nfo` sidecars, so the library plays in Jellyfin as it is.
- **Nothing is deleted behind your back**: every download is kept until someone deletes it. *Watch later* is
  each person's own list.
- **Notices what YouTube takes down**: a refresh records changes and tells a private or deleted video from a
  network hiccup; *Gone from YouTube* lists what only your archive still has.

## What it does

- **Watching**: its own player with chapters, the "most replayed" heatmap and SponsorBlock on one seek bar
  (skip, mute, ask or just show, per category), YouTube's keyboard shortcuts, captions, speed, picture in
  picture, an audio-only mode, resume where you left off, and *Continue watching*.
- **Finding**: search in TubeArchivist's syntax (`channel:`, `playlist:`, `full:` for words said in a video,
  and more), suggestions as you type, history, playlists (YouTube's and your own).
- **Adding**: paste links in the UI, a browser extension for Firefox and Chrome (a bar on YouTube's pages and
  a right-click menu), the phone's share sheet (tubekeep installs as a web app), the API, or the command line.
- **Subscriptions**: channels and playlists checked on a schedule, with limits per tab (videos, shorts,
  streams), polite pacing, cookies and PO-token support for when YouTube pushes back.
- **People**: several accounts with their own progress, history and lists. Sign in with tubekeep's own login,
  or behind a sign-in proxy such as Authelia. API tokens for apps and scripts.
- **Jellyfin** (optional): watched state and positions synced both ways.
- **Moving from TubeArchivist**: a read-only export and an import that hard-links your videos (no copies, no
  re-downloads) and brings watched state, playlists and subscriptions across.

## Quick start

### With a container

```sh
podman run -d --name tubekeep -p 8090:8090 -v /srv/tubekeep:/library \
  -e TUBEKEEP_YTDLP_UPDATE=release ghcr.io/alneb/tubekeep:latest      # or docker run …
podman exec -it tubekeep tubekeep user add <name> --admin
```

Then open `http://<host>:8090`. The image holds yt-dlp, ffmpeg and a JavaScript runtime; with
`TUBEKEEP_YTDLP_UPDATE` it keeps yt-dlp current by itself. Pin a version (`ghcr.io/alneb/tubekeep:1.0.0`, or `:1` for every 1.x
release) on a server you do not want to change under you, or build the image yourself (`podman build --format docker -t tubekeep .`).
See [docs/DOCKER.md](docs/DOCKER.md).

### From source

Needs Rust 1.99 or newer and Node.js 20 or newer to build; `yt-dlp` and `ffmpeg` on `PATH` to run.

```sh
(cd web && npm ci && npm run build)   # the web UI, embedded into the binary by the next step
cargo build --release                  # target/release/tubekeep

export TUBEKEEP_LIBRARY=/srv/tubekeep
tubekeep user add <name> --admin       # the first account
tubekeep serve --listen 0.0.0.0:8090
```

`tubekeep` without arguments lists every command: adding and downloading, subscriptions, refresh, search,
accounts, tokens, settings, the TubeArchivist import and the Jellyfin sync.

## Documentation

| | |
|---|---|
| [docs/LAYOUT.md](docs/LAYOUT.md) | the library on disk: every file, and how the index is rebuilt from it |
| [docs/DOCKER.md](docs/DOCKER.md) | the container image |
| [docs/API.md](docs/API.md) | signing in (built-in login or a proxy), API tokens, every route, search syntax |
| [docs/UI.md](docs/UI.md) | the web UI and the player |
| [docs/EXTENSION.md](docs/EXTENSION.md) | the browser extension and the phone's share sheet |
| [docs/SUBSCRIPTIONS.md](docs/SUBSCRIPTIONS.md) | subscriptions, the schedule, backups, notifications, cookies |
| [docs/YOUTUBE.md](docs/YOUTUBE.md) | how tubekeep talks to YouTube: yt-dlp options, pacing, errors |
| [docs/REFRESH.md](docs/REFRESH.md) | refresh: what changed, what is gone |
| [docs/COMMENTS.md](docs/COMMENTS.md) | comments: what is fetched and when |
| [docs/MIGRATION.md](docs/MIGRATION.md) | moving from TubeArchivist |
| [docs/JELLYFIN.md](docs/JELLYFIN.md) | the optional Jellyfin sync |

## Status

1.0: everything above works and is covered by tests (Rust unit and API tests, and browser tests of the UI,
player and extension in headless Chromium), and it runs a library of a few thousand videos every day. Within 1.x,
a newer version opens an older index by itself (its schema steps run once, at start) and the files on disk
keep their names and layout; the API under `/api/v1` only grows. `tubekeep rebuild` recovers the index from the
files whatever happens to it. Keep backups of anything you cannot download again.

## Development

```sh
cargo fmt --all && cargo clippy --workspace --all-targets && cargo test --workspace
(cd web && npm run check && npm test)   # svelte-check and the UI's unit tests
(cd web && npm run dev)                 # the UI with hot reload, against a running `tubekeep serve`
```

The browser tests (`npm run smoke`, `npm run player`, `npm run extension` in `web/`) drive a headless
Chromium against the real binary; each script says what it needs when started without arguments.

## Thanks

tubekeep stands on [yt-dlp](https://github.com/yt-dlp/yt-dlp) and [FFmpeg](https://ffmpeg.org/), and learned a
lot from [TubeArchivist](https://github.com/tubearchivist/tubearchivist), whose behaviour it follows where that
makes moving over painless. [SponsorBlock](https://sponsor.ajay.app/) and
[Return YouTube Dislike](https://returnyoutubedislike.com/) provide the community data.

## License

[AGPL-3.0-or-later](LICENSE).
