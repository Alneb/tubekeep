# tubekeep docs index

- [../README.md](../README.md) — what tubekeep is, quick start.
- [LAYOUT.md](LAYOUT.md) — the library on disk: folder and file names, every sidecar, and how the index is rebuilt from it.
- [REFRESH.md](REFRESH.md) — refresh: what it records, why "gone" needs two answers, the schedule, rate limits (vs TA), the thumbnail finding.
- [COMMENTS.md](COMMENTS.md) — comments: what each one costs in requests (measured), the download pass and the deeper pass, merging without dropping, the settings.
- [YOUTUBE.md](YOUTUBE.md) — how tubekeep talks to YouTube (yt-dlp options, pacing, sessions and PO tokens, every error and what it does), side by side with TubeArchivist.
- [SUBSCRIPTIONS.md](SUBSCRIPTIONS.md) — subscriptions and scans (compared with TA), the schedule, backups, notifications (Apprise), cookies.
- [JELLYFIN.md](JELLYFIN.md) — Jellyfin: the library as a TV library, and the two-way watched/position sync (pairs of users, how it decides, compared with TA's plugin).
- [DOCKER.md](DOCKER.md) — the container image: what is in it, running it, the library volume, updating yt-dlp by rebuilding, importing from TubeArchivist in a container.
- [MIGRATION.md](MIGRATION.md) — moving from TubeArchivist: the read-only export, the dry run, the import (hard links), what comes over and what does not, how long it takes.
- [API.md](API.md) — the server: API v1 routes and shapes, who is asking (built-in login or Remote-User), search syntax (TA's, with notes), live events (SSE), the runner thread.
- [EXTENSION.md](EXTENSION.md) — getting videos in: the browser extension (bar, context menu, popup), signing in with the browser's own session (sign-in proxy or built-in login), permissions, install, tests; the phone's share sheet.
- [SHARING.md](SHARING.md) — the public pages under /s/: what a visitor sees, the allow/deny rules, share links, why it is safe to open to the world, the proxy.
- [UI.md](UI.md) — the web UI: principles, technology, design tokens, the shell, every page, the add dialog and the player, with wireframes.
- `../web/` — the Svelte 5 UI (`npm run build` → `web/dist`, embedded in the binary; `npm run shots` renders review screenshots).
- `../extension/` — the browser extension (Manifest V3, Firefox and Chrome).
- [CREDITS.md](CREDITS.md) — what tubekeep took from other projects, and how.
