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

- **Watch**: chapters, the "most replayed" graph and SponsorBlock on one seek bar, YouTube's keyboard
  shortcuts, captions, speed, picture in picture, audio only, and resuming where you stopped.
- **Find**: search titles, channels and tags, and the **words said** in videos. History, playlists
  and *Continue watching*.
- **Add**: paste links, use the [browser extension](docs/EXTENSION.md), a phone's share menu, the
  API or the command line. [Your own videos](docs/MANUAL.md), not from YouTube, too: drop a folder on
  the page and it becomes a channel.
- **Subscribe** to channels and playlists, checked on a [schedule](docs/SUBSCRIPTIONS.md).
- **On Android**, [an app](docs/ANDROID.md): share a video from YouTube to save it, watch in the background or in a
  small window, and keep videos on the phone for when there is no network.
- **Share** single videos or channels with people [outside](docs/SHARING.md).
- **Several people**, each with their own progress, history and lists. Its own sign-in, or your
  single sign-on proxy.
- **Jellyfin and Kodi** read the library as it is, and [watched marks sync](docs/JELLYFIN.md).
- **Coming from TubeArchivist?** The [import](docs/MIGRATION.md) takes over everything without copying
  or downloading the videos again.

| | |
|---|---|
| ![The library](docs/img/library.png) | ![Watching a video](docs/img/watch.png) |

## Quick start

```sh
docker run -d --name tubekeep -p 8090:8090 -v /srv/tubekeep:/library \
  -e TUBEKEEP_YTDLP_UPDATE=release ghcr.io/alneb/tubekeep:1
docker exec -it tubekeep tubekeep user add alice --admin
```

Open `http://localhost:8090`. The folder must be writable by uid 1000. A compose file, running it from
source, HTTPS and backups are in [docs/INSTALL.md](docs/INSTALL.md).

## Documentation

| | |
|---|---|
| [Install and update](docs/INSTALL.md) | containers, source, reverse proxy, single sign-on, backups |
| [Subscriptions and schedule](docs/SUBSCRIPTIONS.md) | new videos, notifications |
| [Your own videos](docs/MANUAL.md) | adding files that are not from YouTube |
| [Browser extension and phone](docs/EXTENSION.md) | adding videos from YouTube itself |
| [Android app](docs/ANDROID.md) | installing it, what it does, building it |
| [Getting along with YouTube](docs/YOUTUBE.md) | what its errors mean, cookies, quality, comments |
| [Sharing](docs/SHARING.md) | public pages and links |
| [Jellyfin](docs/JELLYFIN.md) | the library in Jellyfin, watched sync |
| [Moving from TubeArchivist](docs/MIGRATION.md) | the import |
| [The library on disk](docs/LAYOUT.md) | every file, and rebuilding the index |
| [API](docs/API.md) | for scripts and apps, search syntax |
| [Credits](docs/CREDITS.md) | what came from other projects |
| [Contributing](CONTRIBUTING.md) | building, tests, where things are |

## Good to know

- Download only what you are allowed to keep. The laws and YouTube's terms where you live apply.
- tubekeep is made for a household, not for a public site. Put it behind HTTPS if it is reachable from
  outside.
- Keep backups of what you cannot download again.

## Thanks

tubekeep stands on [yt-dlp](https://github.com/yt-dlp/yt-dlp) and [FFmpeg](https://ffmpeg.org/), and learned a
lot from [TubeArchivist](https://github.com/tubearchivist/tubearchivist), whose behaviour it follows where that
makes moving over painless. [SponsorBlock](https://sponsor.ajay.app/) and
[Return YouTube Dislike](https://returnyoutubedislike.com/) provide the community data.

## License

[AGPL-3.0-or-later](LICENSE).
