# The library on disk

The library is a plain folder tree. Everything tubekeep knows about a video can be rebuilt from these files
without contacting YouTube; the SQLite database is only an index of them.

```
<library>/
  <Channel Name> [<channel id>]/
    <YYYY-MM-DD> <Title> [<video id>].mkv        the video: original streams, merged (MKV by default)
    <stem>.nfo                                   Jellyfin/Kodi episode metadata
    <stem>-thumb.jpg                             the largest thumbnail, as JPEG (players)
    <stem>.thumb.<ext>                           the original thumbnail as served (webp, …), when not JPEG
    <stem>.info.json.zst                         yt-dlp's complete metadata, zstd-compressed (comments removed)
    <stem>.description                           the description as plain text
    <stem>.comments.json.zst                     comment threads with replies (yt-dlp's comment objects)
    <stem>.<lang>.<fmt>.zst                      a subtitle track in its original format (json3, srv3, vtt, …)
    <stem>.<lang>.srt / <stem>.<lang>.vtt        the same track converted, for players
    <stem>.live_chat.json.zst                    the live-chat replay of a stream
    <stem>.tubekeep.json                         tubekeep's own facts: how it is kept, when it was added
    <stem>.community.json                        SponsorBlock segments and RYD votes, as last fetched
    <stem>.history.jsonl                         one line per refresh that changed something (see below)
    <stem>.was-<stamp>.info.json.zst             the complete info.json a refresh replaced
    <stem>.was-<stamp>.thumb.<ext>               the thumbnail a refresh replaced
    tvshow.nfo                                   channel metadata (written once per channel)
    poster.jpg, banner.jpg, fanart.jpg           channel art (Jellyfin's names): avatar and banner fetched with the channel's
                                                 first download or scan; fanart from a TubeArchivist import
  .tubekeep/
    index.db                                     the index (rebuildable from everything here)
    playlists/<playlist id>.json                 a YouTube playlist: title, channel, description, and every entry
                                                 in YouTube's order with its title, archived or not
    state/state.json                             what is not YouTube's: watching, Watch later, own playlists,
                                                 the queue, subscriptions
```

`<stem>` is `<YYYY-MM-DD> <Title> [<video id>]` — the upload date, the title as it was at download time, and
the id. Automatic captions are marked in the language part: `<lang>.auto`.

An `info.json` that says `"_tubekeep_source": "tubearchivist"` was built from TubeArchivist's index at import
(docs/MIGRATION.md), not written by yt-dlp; the first refresh replaces it.

## Names are frozen

A file is **never renamed** after download. When a title changes on YouTube, the `.nfo` and the index change;
the path does not. This keeps links, players' watch state and backups stable.

Names are sanitized: no `/`, NUL or control characters, no trailing dots or spaces, Unicode NFC, and at most
180 bytes. Only the title is shortened (on a character boundary); the date and the `[id]` are always intact.

## Files brought in line

Settings change and SponsorBlock's segments change after a video was downloaded, and a library imported from
TubeArchivist arrives as MP4s with nothing inside. A background job, *File updates*, brings each media file in line
with the settings, one file at a time and slowly. A file is rewritten at most once per change, and nothing is
re-encoded (`ffmpeg -c copy`):

- **the container** the download settings name: an MP4 becomes an MKV when *File type* says MKV. An MKV is never
  made into an MP4, because MP4 cannot always hold what an MKV holds (Opus in old players, some subtitle kinds);
- **what goes inside**, when *Bundle everything* is on: the subtitles as tracks, the title, channel, date,
  description and thumbnail as tags and cover, and in an MKV the info.json as an attachment. An MP4 and an MKV get
  the same, except the info.json attachment, which MP4 has no place for;
- **SponsorBlock's segments as chapters**, always: YouTube's chapters with each segment cut out as a chapter of
  its own (titled `[SponsorBlock]: Sponsor`, …), so Jellyfin, VLC, Kodi and mpv show them. Beside the file, a
  `<stem>.edl` lists the segments to skip in Kodi's and mpv's format (action 3, a commercial break). The file is
  rewritten again when the segments change.

The rewrite is made beside the file, checked with ffprobe (the same video and audio streams, the same length,
the chapters there), and only then swapped in. The original's modification time is kept, so Jellyfin does not
take it for a new item. Anything wrong leaves the original as it was.

**Gentle on the disk.** The rewrite runs at idle I/O priority (`ionice -c 3`) and the lowest CPU priority
(`nice -n 19`). BFQ and mq-deadline (since Linux 5.14) honour the idle class; with the `none` scheduler (usual
for NVMe) it is ignored and the pacing below alone keeps the job gentle. It never runs while the runner downloads or refreshes, and it rests after each
file so the average traffic stays under *Existing files → Disk traffic, on average* (`files.max_mib_per_s`, 20 MiB/s by default,
reading and writing counted). A file that would leave less than *Keep free* (`files.reserve_gib`, 20 GiB) on the disk waits.

**Hard links.** A file whose data has another name (the TubeArchivist import makes hard links by default,
docs/MIGRATION.md) is never rewritten: the swap replaces only tubekeep's name, so the old data would stay under
the other name and the file would be stored twice. On a library imported from TubeArchivist that would be the
whole library again (1.8 TB in the case it was measured on). Such files only get their `.edl`; the Background page
counts them and says why. Once the other copy is deleted (TubeArchivist's folder, when you no longer need it), the
next pass updates them like any other file.

**Failing gracefully.** A file that fails is left as it was and tried again later: after an hour, then 4, 16 and
so on up to a week. Three failures in a row pause the job for an hour; a full disk pauses it for six. What was
done, and what each file was made from (a key over the settings and the segments), is kept in the index
(`file_conform`), so a restart goes on where it stopped and an unchanged file is never rewritten. *Existing files
→ Update existing files* turns it off.

The web UI's **Background** page shows this job next to the transcript index and the small pictures: what each is
doing, how far it is, when a pause ends and the last error (`GET /api/v1/background`).

## Replacing a file

A queued item with `replace_height` (Statistics → Big files) downloads a kept video's media again, at most that high
(yt-dlp's `res`, the smaller side, so a portrait 1080×1920 video counts as 1080p), with no subtitles, comments or
community data (the video has them). The new file is moved into the video's folder as `<stem>.<ext>.replacing`, then
renamed over the old one (same extension: there is never a moment without a file) or next to it, and the old one
removed (another extension). Every sidecar stays byte for byte as it was; the name stays (names are frozen). The
download log says "file replaced: 1440p AV1, 3.1 GiB → 1080p AV1, 1.4 GiB". A file that is a hard link (an import
from TubeArchivist) frees its space only once the other link is gone.

## Rebuilding the index

`tubekeep rebuild` walks the library and trusts only the bracketed ids: a folder whose name ends in
`[UC…]` is a channel, a file whose stem ends in `[<11-character id>]` belongs to that video. Anything that
does not match is reported and left alone — never guessed.

## History

A refresh (docs/REFRESH.md) never overwrites the past. When it finds a new title, description, tags,
thumbnail, availability, subtitles or SponsorBlock segments, it appends one JSON line to `<stem>.history.jsonl`:

```json
{"at":"2027-01-03T12:00:00Z","changes":{"title":{"was":"Old","now":"New"},"thumbnail":"<stem>.was-20270103T120000Z.thumb.webp"},"snapshot":"<stem>.was-20270103T120000Z.info.json.zst"}
```

- Only changed fields appear; a refresh that found nothing new writes nothing.
- `snapshot` names the complete previous `info.json`, kept whenever title, description, tags or availability
  changed. `info.json` itself always holds the newest metadata, but keeps the keys that describe the downloaded
  file (`format_id`, `ext`, codecs, …) so it still matches the media on disk.
- `<stamp>` is `YYYYMMDDTHHMMSSZ` (UTC). Snapshots are read only through the log; `rebuild` skips them.
- **Availability**: the newest availability change in the log wins over `info.json`. A video that is gone
  cannot be probed, so its `info.json` keeps saying `public` while the log says `private` or `deleted`.
- The file is append-only; a torn last line (a crash mid-write) is reported by `rebuild` and skipped.
- **SponsorBlock**: when a refresh gets a different list of segments than the last one, the line records which
  segments appeared and which went away. It records what each segment covers (category, start and end), not its
  votes, which move all the time. Times are compared to a tenth of a second. The first answer for a video is not a change.

  ```json
  {"at":"2027-01-03T12:00:00Z","changes":{"sponsorblock":{"added":[{"category":"outro","start_s":598.0,"end_s":612.0}],"removed":[{"category":"sponsor","start_s":50.0,"end_s":60.0}]}}}
  ```

  The current segments themselves are in the index and in `<stem>.community.json`; the file updates job then
  rewrites the chapters and the `.edl` to match.

