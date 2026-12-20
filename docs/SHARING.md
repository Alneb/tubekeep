# Sharing: the public pages under `/s/`

Read-only pages anyone can open without signing in, for videos you choose to share. Off until you turn them on in
**Settings → Sharing**; nothing is public until you list it there or make a share link.

## What a visitor sees

- **`/s/`**, the public list (only when *Public list at /s/* is on): every video the *Public* list makes public,
  newest first, 48 a page.
- **`/s/v/<id>`**, a video's page, when the *Public* list makes it public (whether or not the list is on).
- **`/s/l/<token>`**, a share link: one video's page, or the list of a channel's or playlist's videos, with each
  video under `/s/l/<token>/v/<id>`.

A video's page is the web app's own watch page, read-only: tubekeep's player (SponsorBlock, chapters, the "most
replayed" heatmap, captions, keys), the title, channel, date and length, File and YouTube buttons, and the
transcript. Nothing is saved (no progress, no lists) and nothing else of the library is reachable from it: no
channel page, no "more from", no search. Each setting adds one more thing: the **description**, the **subtitles**
(captions and transcript), and the **comments** (with a stream's live chat). Comments name other people, so they
are off by default. Lists (a channel's or a playlist's link, the public list) are plain pages made by the server.

## The rules (tubekeep-core `sharing.rs`, tested there)

1. *Public pages* off: every page under `/s/` is "not found", share links included.
2. **Never public** beats everything: a video on it, or of a channel or in a playlist on it, is never shown, even
   through a link made for it.
3. Otherwise a video is shown when the **Public** list names it, its channel or a playlist that holds it, or when
   the visitor came through a **share link** that does.
4. A link opens only what it names: a link to one video opens no other, a channel's link opens that channel's videos.
5. Only videos with a media file: a public page has nothing else to show.

Lists take one line per thing, by shape: a video id, a channel id (`UC…`), a playlist id (`PL…`, `UU…`, tubekeep's
own `tk-…`), or a YouTube link to one of them (`watch?v=`, `youtu.be/`, `/channel/`, `list=`). A line that names
nothing is refused when the settings are saved: a typo must not silently publish or hide nothing.

## Share links

Made by an administrator with the **Share** button of a video's page or a channel's page (or `POST /api/v1/shares`).
A token is 128 random bits (32 hex digits): unguessable, and only tokens of that shape reach the index. A link can
expire after a number of days, counts the pages served through it, and is removed in Settings → Sharing; a
removed or expired link is "not found". A link stays in the index when the library is rebuilt.

## Why it is safe to open to the world

- **Nothing from outside `/s/`.** A video's page loads the web app's built files from `/s/app/` (only built files:
  scripts, styles, icons) and reads JSON from `/s/api/videos/<id>` (or `/s/l/<token>/api/…`): the video as the app
  knows it, for nobody (no one's progress, lists or history), with its file, thumbnail and subtitles under the same
  `/s/` paths, and only what the settings show; comments and the live chat only when comments are shown. Its
  Content-Security-Policy runs the app's own script and nothing else: `default-src 'none'; script-src 'self';
  style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' blob:; connect-src 'self';
  base-uri 'none'; form-action 'none'; frame-ancestors 'none'`. The list pages are HTML made by the server, with
  no script at all (`default-src 'none'; img-src 'self'; media-src 'self'; style-src 'self'; …`). Any other
  address under `/s/` is the same "not found" page. Behind a sign-in proxy only `/s/` needs to be open.
- **Every text is escaped** (`& < > " '`): titles, descriptions, comments, channel names.
- **Read-only.** Every `/s/` route answers GET and HEAD only; POST, PUT, PATCH, DELETE and OPTIONS get 405, on
  every path, shown or not (tested). The one thing a visit writes is a share link's view count. Making and removing
  links is `/api/v1/shares`, which needs an administrator's sign-in.
- **No user.** The `/s/` routes read no session, no API token and no `Remote-User`; what is shown depends only on
  the settings and the link. A proxy in front should still send `Remote-User` empty there (the reference
  configuration does), but tubekeep does not rely on it.
- **One answer for "no".** Not allowed, not in the library, a bad token, a broken file: the same 404 page, so the pages
  cannot be used to find out what the library holds.
- **Narrow file access.** A video's file, thumbnail or subtitle is served only after the same check as its page; a
  subtitle name must look like `en.vtt` / `pt-BR.auto.vtt` and be one of the video's tracks; paths come from the
  index and never contain `..`.
- **Not indexed, no referrer, no framing**: `X-Robots-Tag: noindex, nofollow`, `Referrer-Policy: no-referrer`,
  `X-Frame-Options: DENY`, `Cross-Origin-Resource-Policy: same-origin`.

## Behind a proxy

Put only `/s/` outside the sign-in (Authelia, an SSO), and keep everything else behind it. nginx normalises the path
before matching, so `/s/../api/` is matched as `/api/` and stays protected. Rate-limit `/s/` per client, with a
generous burst (a player asks for many byte ranges while seeking). The reference: 20 requests/s, burst 200.

## Not yet

- A search box on the public list.
- Sharing a single video from a playlist page.
