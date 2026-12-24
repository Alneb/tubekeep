# Install and update

## Container

`ghcr.io/alneb/tubekeep` has everything inside: tubekeep, yt-dlp, a JavaScript runtime, ffmpeg and
apprise for notifications.

```yaml
# compose.yaml
services:
  tubekeep:
    image: ghcr.io/alneb/tubekeep:1
    ports: ["8090:8090"]
    environment:
      TUBEKEEP_YTDLP_UPDATE: release     # keep yt-dlp current
      TZ: Europe/Madrid                  # for the times in the schedule
    volumes:
      - /srv/tubekeep:/library
    restart: unless-stopped
```

```sh
docker compose up -d
docker compose exec tubekeep tubekeep user add alice --admin
```

Open `http://<host>:8090` and sign in. The commands are the same with podman.

- **The library folder** must be writable by uid 1000, the user in the container.
- **Tags**: `:1` follows every 1.x version, `:1.0` its fixes only, `:1.0.5` never changes, `:latest`
  is the newest.
- **Updating**: pull the image and recreate the container. The index is upgraded at start.
- **Every command** works inside: `docker compose exec tubekeep tubekeep scan`.
- **Health**: `GET /health` answers `ok`.

### Environment

| variable | |
|---|---|
| `TUBEKEEP_YTDLP_UPDATE` | `release` or `nightly`: install the newest yt-dlp at start and once a day. Recommended, as YouTube changes often. A failed update keeps the previous one |
| `TUBEKEEP_STATE` | a folder for the index and caches, for example on an SSD while the videos are on a hard disk. To move an existing index, stop tubekeep and copy `.tubekeep/index.db*` there first |
| `TUBEKEEP_JELLYFIN_TOKEN` | the API key for the [Jellyfin sync](JELLYFIN.md) |
| `TZ` | your time zone |

## From source

Building needs Rust and Node.js 20 or newer. Running needs `yt-dlp`, `ffmpeg` and a JavaScript
runtime (quickjs-ng, Deno or Node), and `apprise` for notifications.

```sh
(cd web && npm ci && npm run build)
cargo build --release

export TUBEKEEP_LIBRARY=/srv/tubekeep
target/release/tubekeep user add alice --admin
target/release/tubekeep serve --listen 0.0.0.0:8090
```

`tubekeep` without arguments lists every command.

## Behind a reverse proxy

tubekeep speaks plain HTTP. For HTTPS, put a proxy in front:

```nginx
location / {
    proxy_pass http://127.0.0.1:8090;
    proxy_http_version 1.1;
    proxy_set_header Host $host;
    proxy_set_header X-Forwarded-Proto $scheme;
    proxy_buffering off;               # live progress
    client_max_body_size 32m;          # your own videos arrive in pieces and as pictures; smaller works, slower
}
```

### Single sign-on

If the proxy signs people in (Authelia, Authentik, oauth2-proxy and similar), tubekeep can take the
user name from its `Remote-User` header instead of using its own accounts:

```sh
tubekeep serve --listen 0.0.0.0:8090 --auth proxy \
  --trusted-proxy 172.18.0.0/16 --proxy-admin alice
```

`--trusted-proxy` names the network the proxy connects from. The header is refused from anywhere
else. Without `--proxy-admin`, everyone is an administrator.

In compose, set it as the service's `command:`, starting with `serve`.

## Backups

The videos and everything about them are plain files, so any backup program works. tubekeep also
makes a daily copy of its index in `.tubekeep/backups/`, and exports accounts' progress, lists and
subscriptions to `.tubekeep/state/state.json`.

If the index is lost, `tubekeep rebuild` makes it again from the files. To restore a copy, stop
tubekeep and put it in place of `index.db`.
