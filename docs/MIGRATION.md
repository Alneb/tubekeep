# Moving from TubeArchivist

The import takes over your videos, metadata, comments, subtitles, watched marks, playlists,
subscriptions and queue. TubeArchivist's own data is only read, and both can run side by side until
you are happy.

## 1. Export the index

```sh
TA_ES_PASSWORD=… tubekeep ta-export --es http://<elasticsearch>:9200 ta-dump
```

The password is TubeArchivist's `ELASTIC_PASSWORD`.

## 2. Try it

```sh
tubekeep ta-import ta-dump --media <TA's youtube folder> --cache <TA's cache folder> --dry-run
```

This reads everything, says what would happen, and changes nothing.

## 3. Import

The same command without `--dry-run`. It can be repeated: what is already there is skipped.

| option | |
|---|---|
| `--watched-by NAME` | give the watched marks only to this account; repeatable. Default: every account |
| `--copy` | copy the videos instead of linking them |
| `--no-settings` | keep tubekeep's settings, do not take over TubeArchivist's |

## Hard links

The videos are not copied. Each gets a second name in tubekeep's library (a hard link), which takes
seconds and no space. When you delete TubeArchivist's folder later, tubekeep's files stay.

This needs both folders on **one filesystem**. In a container they must also be in **one mount**, so
mount the disk that holds both:

```sh
docker run --rm -v /disk:/disk -v /path/to/ta/cache:/ta-cache:ro ghcr.io/alneb/tubekeep:1 \
  --library /disk/tubekeep ta-import /disk/ta-dump \
  --media /disk/youtube --cache /ta-cache --dry-run
```

With two filesystems, use `--copy`.

## Afterwards

- Files keep their MP4 form until TubeArchivist's copy is deleted, see
  [LAYOUT.md](LAYOUT.md#changes-to-the-video-files).
- Metadata comes from TubeArchivist at first, and is replaced by YouTube's over about three months.
- If you use TubeArchivist's Jellyfin plugin, turn off its progress sync before you turn on
  [tubekeep's](JELLYFIN.md).

**Not taken over:** positions in half-watched videos, and the comment and subtitle language settings.
Set those in tubekeep.
