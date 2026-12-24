# The library on disk

Everything tubekeep knows about a video lies next to it in ordinary files. The database is only an
index, and `tubekeep rebuild` makes it again without asking YouTube.

```
Channel Name [UC…]/
  2024-05-03 Title [videoId].mkv                 the video, in its original streams
  2024-05-03 Title [videoId].nfo                 for Jellyfin and Kodi
  2024-05-03 Title [videoId]-thumb.jpg           the thumbnail
  2024-05-03 Title [videoId].info.json.zst       everything yt-dlp said about it
  2024-05-03 Title [videoId].description
  2024-05-03 Title [videoId].comments.json.zst
  2024-05-03 Title [videoId].en.srt / .vtt       subtitles, for players
  2024-05-03 Title [videoId].en.json3.zst        subtitles, as YouTube sent them
  2024-05-03 Title [videoId].live_chat.json.zst  a stream's chat
  2024-05-03 Title [videoId].community.json      SponsorBlock segments and votes
  2024-05-03 Title [videoId].edl                 segments to skip, for Kodi and mpv
  2024-05-03 Title [videoId].history.jsonl       what changed on YouTube since
  2024-05-03 Title [videoId].tubekeep.json       when it was added, and similar
  tvshow.nfo, poster.jpg, banner.jpg             the channel
Add videos here/                                 your own videos go in here (MANUAL.md)
.tubekeep/
  index.db                                       the index
  settings.json, playlists/, state/, backups/
  uploads/                                       own videos still being uploaded
```

- A video of your own ([MANUAL.md](MANUAL.md)) looks the same, with an id tubekeep made: `own-` and 16
  hexadecimal digits, its channel `ownc-` and 16. Its `info.json` is written by tubekeep and says
  `"_tubekeep_source": "own"`.
- `.zst` files are compressed with [zstd](https://facebook.github.io/zstd/): `zstdcat FILE.zst`.
- Automatic captions have `.auto` after the language (`.en.auto.srt`).
- Files are **never renamed** after the download (moving an own video to another channel moves its files
  to that folder), so links and other programs keep working. A new
  title shows in tubekeep and in the `.nfo`.
- You can add files of your own beside a video. tubekeep recognises its own by the `[id]` and leaves
  the rest alone. Deleting a video deletes the files that start with its name.

## Changes to the video files

tubekeep keeps the streams YouTube sent and never re-encodes them. A slow background job rewrites
the container around them when needed:

- to MKV, when **Settings → Downloads → File type** says so and the file is an MP4;
- to put SponsorBlock's segments in as chapters, so other players show them;
- to bundle subtitles, tags and cover, when you turn that on.

Each new file is checked before it replaces the old one. The job works at low priority, at 20 MiB/s
on average, and keeps 20 GiB free. **Settings → Existing files** changes this or turns it off.

A file with a second hard link, as after an [import from TubeArchivist](MIGRATION.md), is left as it
is until the other copy is deleted. Rewriting it would store it twice.

## When a video changes on YouTube

tubekeep looks at each video again after a day, a week and a month, and then every three months. A
new title, description, tag list or thumbnail is recorded in the history, and the old version is
kept as `….was-<date>.…`.

A video counts as gone only after two answers at least 20 hours apart, so an outage does not mark
half of your library. **Gone from YouTube** lists these videos. Your copy is not touched.
