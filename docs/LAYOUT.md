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

## Rebuilding the index

`tubekeep rebuild` walks the library and trusts only the bracketed ids: a folder whose name ends in
`[UC…]` is a channel, a file whose stem ends in `[<11-character id>]` belongs to that video. Anything that
does not match is reported and left alone — never guessed.

## History

A refresh (docs/REFRESH.md) never overwrites the past. When it finds a new title, description, tags,
thumbnail or availability, it appends one JSON line to `<stem>.history.jsonl`:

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

