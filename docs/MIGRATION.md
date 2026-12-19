# Moving from TubeArchivist

tubekeep imports a TubeArchivist (TA) library in two steps. TA keeps running throughout: nothing is written to
it, its Elasticsearch index or its files.

```sh
# 1. TA's index → a dump folder (read-only: Elasticsearch's search API, nothing else)
TA_ES_PASSWORD=… tubekeep ta-export --es http://<elasticsearch>:9200 ta-dump

# 2. Check first: everything is read and counted, nothing is written
tubekeep ta-import ta-dump --media <TA's /youtube> --cache <TA's /cache> --dry-run

# 3. Import
tubekeep ta-import ta-dump --media <TA's /youtube> --cache <TA's /cache>
```

`TA_ES_PASSWORD` is TA's `ELASTIC_PASSWORD`; the user is `elastic` unless `--es-user` says otherwise.
The password is read from the environment only, never from the command line, and never printed.

## What comes over

| TubeArchivist | tubekeep |
|---|---|
| video file `<channel id>/<video id>.mp4` | `<Channel> [<channel id>]/<date> <title> [<id>].mp4` (docs/LAYOUT.md), a **hard link** by default |
| title, description, tags, category, published date, duration, views, likes, chapters, streams | `<stem>.info.json.zst`, `.nfo`, `.description`: an info.json built from TA's document, marked `"_tubekeep_source": "tubearchivist"` |
| subtitles `<id>.<lang>.vtt` (user and automatic) | `<stem>.<lang>[.auto].vtt.zst` (the original) + `.srt` / `.vtt` |
| thumbnail `/cache/videos/<c>/<id>.jpg` | `<stem>-thumb.jpg` |
| comments (`ta_comment`) | `<stem>.comments.json.zst`, in yt-dlp's comment format |
| SponsorBlock segments, dislikes and rating (RYD) | `<stem>.community.json` and the index |
| `active: false` (no longer on YouTube) | gone: a history line marks it `deleted` at TA's last refresh; tubekeep's refresh tells private from deleted later |
| watched (one flag per video in TA) | watched for each tubekeep user (all of them, or the ones named with `--watched-by`) |
| channel description and art (`_thumb`, `_banner`, `_tvart`) | `tvshow.nfo`, `poster.jpg`, `banner.jpg`, `fanart.jpg` in the channel folder (Jellyfin's names) |
| subscribed channels (with their own sizes) and playlists | subscriptions |
| download queue: pending / ignored | queue: pending / ignored |
| settings: sizes, format, format sort, `sleep_interval`, `throttledratelimit`, `limit_speed`, PO-token URL | the library's settings (each change is printed; `--no-settings` skips them). The format string comes over as it was; TA's own suggestion never selected AV1 (docs/YOUTUBE.md "TubeArchivist's format string") |
| YouTube playlists | playlists, with their videos in order |
| custom playlists | the own playlists of the first `--watched-by` user (left out without one) |
| everything else (per-user settings) | the dump itself, kept in `.tubekeep/import/tubearchivist/` |

Imported files are MP4s with nothing inside; *File updates* later turns them into MKVs (when the settings say MKV), bundles the subtitles and tags in and writes SponsorBlock's chapters, slowly and in the background (docs/LAYOUT.md "Files brought in line").

`date_downloaded` becomes the video's "added" time; like every download, an imported video is kept until someone deletes it.

**Not carried over** (the import prints each one): TA's subtitle language list and comment limits, because
tubekeep's model is different. tubekeep keeps every manual subtitle and the automatic captions in the video's
own language. Comments get a deeper pass later (docs/COMMENTS.md). Watch progress is not carried over either:
TA keeps it in Redis, with an expiry.

## Hard links, and why

A hard link is a second name for the same bytes: the import takes seconds per thousand videos and no extra
space, and TA's files stay exactly where TA expects them. Both can run side by side. Deleting a video in one
leaves the other's copy intact. Space is freed when the last of the two names is removed: once TA is retired,
its `/youtube` folder can be deleted and nothing in tubekeep's library goes with it.

Hard links need the library and TA's media folder on **one filesystem** (and, in a container, under one
mount: docs/DOCKER.md). If they are on different ones, the
import stops at the first video and says so; `--copy` copies instead (as much free space again). Thumbnails and
channel art come from TA's cache, which may be on another disk: those small files are copied.

While TubeArchivist's folder is kept, the hard-linked files are also left out of *File updates* (no MKV,
nothing bundled in; SponsorBlock's `.edl` is written): rewriting a file with two names would store it twice
(docs/LAYOUT.md "Files brought in line"). Deleting TubeArchivist's folder ends that, and the next pass of the
job takes them up.

## Running it again

The import is safe to repeat. A video already in the library is skipped, and so are its comments, a
subscription that exists and a queue item that exists. A failed video is listed with its reason and is tried
again next time. The work happens under the library's run lock, so no download runs at the same time.

## Afterwards

- The imported `info.json` is TA's view of each video, not yt-dlp's. The refresh (docs/REFRESH.md) replaces
  it with the real one at its usual pace. That pace is the daily slice of the least recently checked videos
  (about 1/90 of the library a day), so a big import is refreshed over about three months. Until then the
  imported metadata is what the library shows. The TA version is kept as the first dated
  snapshot.
- Folders in TA's media folder that are not channels (no `UC…` name), and video files TA's index does not
  list, are reported and left alone.

## How long it takes

Measured on a real library of a few thousand videos and about two terabytes: the export took about four
minutes and peaked at about 330 MiB of memory, and most of its dump was comments. The dry run took under a
minute and peaked at about 150 MiB, because comments are streamed rather than loaded. An import with hard
links costs about as much as writing the sidecars.
