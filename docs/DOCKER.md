# Running tubekeep in a container

One image holds everything tubekeep runs:

- tubekeep itself, a static binary with the web UI built in
- yt-dlp with its YouTube challenge solver (`yt-dlp-ejs`), from PyPI
- quickjs-ng, the JavaScript runtime the solver needs (about 1 MB; deno would be about 100 MB)
- ffmpeg and ffprobe
- apprise, for notifications

Only yt-dlp is ever updated while it runs, and only when asked to ([Updating yt-dlp](#updating-yt-dlp)).

Released images are on GitHub's registry: `ghcr.io/alneb/tubekeep:<version>` (for example `0.1.0`), `:<major>.<minor>`
and `:latest`. A `v*` tag builds and publishes them (`.github/workflows/release.yml`). Or build it yourself:

```sh
podman build --format docker -t tubekeep .          # --format docker keeps the HEALTHCHECK
podman run -d --name tubekeep -p 8090:8090 -v /srv/tubekeep:/library tubekeep   # or ghcr.io/alneb/tubekeep:0.1.0
podman exec -it tubekeep tubekeep user add <name> --admin   # the first account
```

- **The library** is the `/library` volume: the videos, their sidecars, and `.tubekeep/` (the index, settings,
  cookies, backups). The container runs as uid 1000, so the folder must be writable by it.
- **Commands** run in the container the same way: `podman exec tubekeep tubekeep scan`, `… tubekeep ta-import …`.
  The entrypoint already passes `--js-runtime quickjs:/usr/bin/qjs --no-fetch-solver`.
- **Behind a sign-in proxy**: `… tubekeep serve --listen 0.0.0.0:8090 --auth proxy --trusted-proxy <proxy's address>`
  (docs/API.md).
- **Jellyfin sync** (optional): pass the API key as an environment variable, `-e TUBEKEEP_JELLYFIN_TOKEN=…` or better
  `--env-file`, never in the settings ([JELLYFIN.md](JELLYFIN.md)).
- **Health**: `GET /health` answers `ok`; the image's `HEALTHCHECK` uses it.

## Updating yt-dlp

YouTube changes often, and yt-dlp follows within days. Like TubeArchivist's `TA_AUTO_UPDATE_YTDLP`, set
**`TUBEKEEP_STATE=/state`** (with `-v /ssd/tubekeep:/state`) puts the index database, its daily copies and every
cache (thumbnails, yt-dlp's cache and its updated copy, the session cookie jar) on a fast disk; the library keeps
the media, the sidecars and its portable records (settings, cookies, playlists, the state export). Without it they
live in `<library>/.tubekeep`. The first start with it set moves the index there (a consistent copy; the old file
is kept as `index.db.moved`, and a note makes tubekeep refuse to start later without the variable rather than
begin on an empty index). The copy is written as `index.db.partial` and renamed when complete, so a restart in
the middle redoes it instead of opening half a copy; while it runs (a large index on a busy disk can take an hour),
the server's address answers every request with a "moving the index, n of m MB" page (503, `Retry-After`).

**`TUBEKEEP_YTDLP_UPDATE=release`** (or `nightly` for pre-releases) and the server installs the newest yt-dlp,
with its challenge solver, at start and then once a day:

```sh
podman run -d --name tubekeep -e TUBEKEEP_YTDLP_UPDATE=release -p 8090:8090 -v /srv/tubekeep:/library tubekeep
```

The copy goes into `.tubekeep/yt-dlp/` in the library (so it survives restarts and is not fetched again at each
start), installed beside the previous one and switched to in one step: a download already running keeps its
yt-dlp, and a failed update (`.tubekeep/yt-dlp/last-update.log`) leaves the previous copy, or the image's own,
in use. To go back to the image's yt-dlp, unset the variable and delete `.tubekeep/yt-dlp/`.

Without the variable, the image is the unit of update: **rebuild it** (weekly is a good rhythm) and restart the
container. `--build-arg YTDLP_SPEC="yt-dlp[default]==2026.12.12"` pins the image's version.

## Moving from TubeArchivist

Hard links need the library and TA's media folder on **one filesystem**, and also on **one mount**: Linux
refuses a link between two bind mounts, even of the same disk. So mount the disk that holds both once, and
name both paths inside it (docs/MIGRATION.md):

```sh
podman run --rm -v /disk:/disk -v <TA cache>:/ta/cache:ro tubekeep \
  --library /disk/tubekeep ta-import /disk/tubekeep/ta-dump --media /disk/youtube --cache /ta/cache --dry-run
```

The server itself then needs only its library: `-v /disk/tubekeep:/library`.

## The binary

`cargo build --release` optimises the whole program at link time (`lto = "fat"`, one codegen unit) and strips
symbols. The static (musl) build uses mimalloc instead of musl's slow allocator. In the image the binary is
10 MB; idle, the server uses about 3 MB of memory.
