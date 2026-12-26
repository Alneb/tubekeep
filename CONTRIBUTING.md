# Contributing

Bug reports and pull requests are welcome. For a bug, include `tubekeep --version`, what you did, and
the log lines around it. Problems with one video: its id. Please report security problems with
[GitHub's private form](https://github.com/Alneb/tubekeep/security/advisories/new).

## Building and testing

```sh
(cd web && npm ci && npm run build)      # the web app is built into the program
cargo fmt --all
cargo clippy --workspace --all-targets
cargo test --workspace
(cd web && npm run check && npm test)
```

`cd web && npm run dev` shows changes to the web app at once, against a running `tubekeep serve`. The
browser tests (`npm run smoke`, `player`, `own`, `extension`) need Chromium, and say what else they need when
started without arguments. No test contacts YouTube.

## Where things are

| | |
|---|---|
| `web/` | the web app (Svelte 5) |
| `extension/` | the browser extension |
| `crates/tubekeep` | the command line |
| `crates/tubekeep-server` | the API, sign-in, schedule, notifications |
| `crates/tubekeep-jobs` | downloads, subscription checks, refreshes, one at a time |
| `crates/tubekeep-ytdlp` | running yt-dlp and reading its answers |
| `crates/tubekeep-files` | names and files of the library |
| `crates/tubekeep-own` | taking in and editing videos that are not from YouTube ([MANUAL.md](docs/MANUAL.md)) |
| `crates/tubekeep-store` | the index (SQLite) |
| `crates/tubekeep-net` | SponsorBlock and Return YouTube Dislike |
| `crates/tubekeep-jellyfin`, `crates/tubekeep-ta` | the Jellyfin sync, the TubeArchivist import |

## Releases

A `v*` tag builds the image and attaches the extension to a GitHub release. The version in
`Cargo.toml`, `web/package.json` and `extension/manifest.json` must match the tag. The Firefox file is
signed by Mozilla when the repository has the secrets `AMO_JWT_ISSUER` and `AMO_JWT_SECRET`
(addons.mozilla.org, *Manage API Keys*); a fork without them gets only the zip. The Android app is built and signed
when the secrets of its key are there ([docs/ANDROID.md](docs/ANDROID.md)).

## Two rules

The files are the truth, so anything about a video must survive `tubekeep rebuild`. And
nothing may ask YouTube for more than it needs.

By contributing you agree that your work is published under the [AGPL-3.0-or-later](LICENSE).
