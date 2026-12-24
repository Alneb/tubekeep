# Your own videos

Videos that did not come from YouTube (recordings, courses, downloads from other sites) can live in the archive beside
the others. A folder becomes a channel, its files become the videos. Everything is guessed first and can be changed
afterwards. tubekeep never changes the picture or the sound of what you add: nothing is re-encoded.

## Adding videos

Pick whichever is easiest. All three do the same thing with the files.

### 1. In the browser

**Add** → **Add your own videos**, then drop a folder (or some files) on the page. tubekeep fills in the channel from the
folder's name and the titles and dates from the files. Look it over, press **Add**, and keep the page open while it
uploads. If the connection breaks, or the page is closed, choose the same files again: it goes on where it stopped.

### 2. The folder "Add videos here"

For big files that are already on the server, or on a network share of it. The library has a folder named
**`Add videos here`**. Put a folder in it:

```
Add videos here/
  Rosa Delgado/                     becomes the channel "Rosa Delgado"
    The lake at dawn [40318].mp4    becomes the video "The lake at dawn"
    The lake at dawn [40318].srt    its subtitles
    The lake at dawn [40318].jpg    its thumbnail
    cover.jpg                       the channel's picture
```

That is all. Once nothing in the folder has changed for a minute (so a copy still running is left alone), tubekeep moves
the videos into the library and takes the empty folder away. On the same disk this is instant and needs no extra space.
A video put straight into `Add videos here`, in no folder, goes to a channel named "My videos".

A folder named exactly like a channel you already have adds to that channel.

Whatever could not be taken stays where it is, and **Add your own videos** says why.

### 3. The command line

```
tubekeep add-files <folder> --library <library> --dry-run    # shows what it would do
tubekeep add-files <folder> --library <library>              # does it; your files stay where they are
```

`--channel "Name"` chooses the channel. The files are hard-linked when they are on the library's disk, copied otherwise.

## What is guessed

| | From, in this order |
|---|---|
| Channel | `--channel` or the form; the folder's name |
| Title | a `.info.json` or `.nfo` beside the file; the file's name without ids in brackets, `1080p`, `x264` and the like |
| Date | a `.info.json` or `.nfo`; a date in the name (`2024-05-03`, `20240503`, `03.05.2024`); the file's own tags; its last change |
| Description | a `.info.json`, `.nfo` or `.description` or `.txt` with the same name; the file's own tags |
| Thumbnail | a picture with the same name; the cover inside the file; a frame of the video |
| Subtitles | `.srt`, `.vtt` or `.ass` with the same name; a language before the ending is kept (`name.es.srt`) |
| Channel picture | a picture named `poster`, `cover`, `folder`, `avatar`, `channel` or `logo`; the only loose picture |

**A video that is on YouTube.** When the name holds a YouTube id in brackets (`Title [dQw4w9WgXcQ].mp4`), or the
`.info.json` says so, the file is taken as that YouTube video. Without an `.info.json` YouTube is asked once for the title,
the date and the channel. If the video is gone from there, it is kept under your channel's name. In the browser you can
say that it is not from YouTube.

## Changing things afterwards

On the video's page: menu → **Edit details** changes the title, the date, the description, the thumbnail and the channel. On
the channel's page, **Edit** changes its name and picture. This needs an administrator, as deleting does. Files keep the
name they got when they were added; only a change of channel moves them, to that channel's folder.

## What cannot go wrong

- A file is never overwritten. The original goes away only from `Add videos here`, and only after the video is in the
  library.
- The same file added twice is noticed, whatever its name, and left alone.
- Links that point elsewhere (symbolic links) and hidden files are not followed or taken.
- tubekeep stops taking videos when the disk would fall under the free space kept in Settings.
- Nothing is ever asked of YouTube, SponsorBlock or Return YouTube Dislike about your own videos, and they are never
  listed as gone from YouTube.

An unfinished upload is kept for 14 days, then its partial copy is removed.

## How it works

- **Ids.** An own video is `own-` and 16 hexadecimal digits, taken from the file's size and contents (SHA-256 of the size and of
  three samples), so the same file always gets the same id. An own channel is `ownc-` and 16 random ones. A YouTube video
  id has 11 characters and a channel id starts with `UC`, so neither can be taken for the other.
- **Types.** `VideoId` and `ChannelId` are any video or channel of the library. `YtVideoId` and `YtChannelId` are those YouTube knows,
  and everything that asks YouTube, the download queue and the refresh take only these: passing an own video there does
  not compile.
- **On disk** an own video looks like every other ([LAYOUT.md](LAYOUT.md)), its `info.json` written by tubekeep with
  `"_tubekeep_source": "own"`. `tubekeep rebuild` brings it back like the rest.
- **One path.** The crate `tubekeep-own` plans (names → channel, titles, companions) and takes in (checks, link or copy into
  the work folder, `Library::finalize`, the index, and only then the original goes). The folder watcher, the uploads
  and the command are thin callers.
- **Uploads** go in pieces of 8 MiB (smaller when a proxy refuses them), each appended at a stated offset, to
  `.tubekeep/uploads/<id>/`. A piece at the wrong offset is refused with the right one, so a retry can never damage a file.
- `Add videos here` holds a `.ignore` file, so Jellyfin does not show what is waiting in it.

### Prior art

What their documentation says, read before this was finished; no code was reused.

| | Taken | Avoided |
|---|---|---|
| [TubeArchivist's import](https://docs.tubearchivist.com/settings/actions/) | an import folder; companions by the same name; a YouTube id in brackets | every video needs a YouTube id; no subfolders; started by hand; other formats converted to MP4; `.info.json` files deleted |
| [Jellyfin](https://jellyfin.org/docs/general/server/media/shows/) | the folder is the show; pictures by well-known names | file names that must follow a scheme |
| [Stash](https://docs.stashapp.cc/in-app-manual/tasks/) | a file is known by a quick hash of its contents, so a renamed copy is noticed | |
| [Pinchflat](https://github.com/kieraneglin/pinchflat/wiki/Frequently-Asked-Questions) | | has no way in for files it did not download |
| [tus](https://tus.io/protocols/resumable-upload) (resumable uploads) | pieces that name their offset, 409 when it is wrong | a protocol library for three requests |
