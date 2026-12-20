# Getting videos in: the browser extension and the phone

Two ways to send a YouTube video to tubekeep without opening it: a browser extension (Firefox and Chrome, one
code base in `extension/`) and, on a phone, tubekeep's own share sheet (see [UI.md](UI.md#the-share-sheet)).
Both offer the same two buttons, **Watch later** (download it and put it on your own Watch later list) and
**Add** (just download it); every download is kept. Both use `POST /api/v1/queue`
([API.md](API.md)), so adding a video twice is harmless: the second time answers "Already in the library".

## What the extension does

- **Buttons in YouTube's own places**, in YouTube's look (its colours, light or dark; its pill buttons):
  - beside the channel's *Subscribe* on a video's page: tubekeep's *Subscribe* / *Subscribed* for the channel,
    *Download* (✓ *In tubekeep* once kept: a link to the video in tubekeep) and *Watch later*;
  - on a channel's page and a playlist's page: *Subscribe* and *Download all*. *Subscribe* follows what comes
    out next; *Download all* takes everything the channel has, once (the server's `all`: a backfill scan; made
    on a channel not yet followed it is a paused subscription, shown on the Subscriptions page, and *Subscribe*
    turns it into a followed one);
  - every click answers: a spinner while it is sent, then the new state in colour (blue ✓ kept, amber 🕒 queued,
    red on an error), a short pulse and a note under the button saying what happened. *Watch later* shows whether
    the video is on your list (a tick, blue) and a second click takes it off. Until 0.2.3 a queued video still looked
    absent for up to a minute (the extension's copy of the queue was not updated) and *Watch later* never changed;
  - on any video card the pointer rests on: ⬇ (✓ kept, opens it; 🕒 queued) and *Watch later*, as two small
    buttons under the card's title and details. They used to float over the thumbnail, where YouTube's hover
    preview covered them as soon as it started playing; the text block is never covered. It is one element that
    moves to the card under the pointer (event delegation), so no markup is added per card and long pages cost
    nothing. The text block is found by shape, not by class name: from the card's title heading up to the first
    block taller than the title that does not hold the picture (YouTube renamed these classes to camelCase in
    late 2026; a list of known names is only the fallback). Moving onto the preview does not count as leaving the
    card. A card with no text block gets the buttons over the thumbnail's corner, as before.
  States come from the background script, which keeps the subscriptions, the channels' handles and the queue
  for a minute. A page of thumbnails asks once: the background loads that list one time for all of them, and
  the page shares one question per video. Every request gives up after 20 seconds with "slow to answer" (a
  server whose disk is busy, e.g. with a media scan, otherwise left the buttons spinning for good), and an
  error is not remembered: the next hover asks again. YouTube navigates without reloading: the buttons follow (its `yt-navigate-finish` event and a
  mutation observer). They can be switched off in the options. The design follows TubeArchivist's companion
  extension ([CREDITS.md](CREDITS.md)).
- **The context menu** on any YouTube link, on any site (*Add to tubekeep → Add to my Watch later / Just add*), and on a
  video page itself. The answer comes as a notification.
- **The toolbar popup**: the current tab's video with the two choices, what the runner is doing, and the first
  items of the queue.
- The toolbar badge shows the last answer for 5 seconds: ✓ sent or already kept, ! a problem, … waiting for
  sign-in.

Channels and playlists are refused by the server for now ("arrive with subscriptions"); the answer says so.

## Signing in: the browser's own session

TubeArchivist's companion extension sends an API token in an `Authorization` header; behind a sign-in proxy
such as Authelia that request is redirected to the sign-in page unless the proxy lets the token through, which
is the likely reason it "does not work well". This extension does not need that:

- every request goes to the server with the browser's cookies (`credentials: "include"`) and the host
  permission for the server's address, which the options page asks for when the address is saved. Whatever
  signs the user in to the web UI, the proxy's session cookie or tubekeep's own login, signs in the extension
  too. No token, no proxy rule, nothing to rotate;
- requests are made with `redirect: "manual"`: a redirect (the proxy sending us to its portal) or a 401
  (tubekeep's own login) means **sign in**, never "error";
- then the send is **parked**, a tab opens on tubekeep (the proxy shows its sign-in page there), and once
  tubekeep knows who we are the parked sends go out by themselves, with a notification. "Knows" is seen two
  ways: the tab loads a tubekeep page again (the proxy redirects back after sign-in), or a poll of
  `/api/v1/me` every 2.5 s succeeds (tubekeep's own sign-in form does not reload the page). Parked sends are
  dropped after 10 minutes without a sign-in;
- an **API token** can still be set in the options (`Bearer tk_…`, a *queue only* token is enough), for setups
  where requests reach tubekeep without a cookie, for example a proxy rule that lets the API through.

Any signed-in user may add videos; removing them from the queue and deleting stay with administrators.

No CORS is involved: an extension with host permission is not bound by it, and tubekeep sends no CORS headers.

## Lending your YouTube session (PO tokens, cookies)

When YouTube answers the server with "Sign in to confirm you're not a bot", a browser can vouch for it. Both
options are in the extension's options page, need an administrator's sign-in, and ask for the youtube.com
permission when turned on.

- **Make PO tokens for the server in this browser.** YouTube binds a PO token to one session or one video, so one
  copied from a browser is no use for the next video: tokens are made when yt-dlp needs them. tubekeep's yt-dlp
  plugin asks the server (`POST /pot/mint`); the extension waits for such jobs (`GET /api/v1/pot/next`, a long
  poll, restarted every minute by an alarm) and runs YouTube's own minting code (the page's WebPoClient, the way
  yt-dlp-getpot-wpc does) in a youtube.com tab, in the page's world (`scripting`). A YouTube tab you have open is
  used; otherwise one opens in the background and is closed after 10 idle minutes. While a browser stands by
  (asked within 90 s), yt-dlp also asks as YouTube's mobile site (`mweb`), which with tokens gives every format.
  With no browser, the server answers yt-dlp at once and nothing changes.
- **Send my YouTube cookies** (and, optionally, again whenever YouTube changes them, at most every 10 minutes, as
  TubeArchivist's extension's "continuous sync"): youtube.com's cookies from the cookie store YouTube is open in
  (a Firefox container's own) go to `PUT /api/v1/settings/cookies` as a Netscape file. Signed in, the server then
  downloads as that Google account: use a spare one. Cookies alone make YouTube serve fewer formats; with PO
  tokens on as well, `mweb` brings them back.

## Permissions, and why

| permission | why |
|---|---|
| `storage` | the address, the sign-in method and its token, the buttons on/off; parked sends (session storage, gone with the browser) |
| `contextMenus` | *Add to tubekeep* on YouTube links and pages |
| `notifications` | the answer to a context-menu send, and to a send that waited for sign-in |
| `activeTab` | the popup reads the current tab's address, only when it is opened |
| `scripting` | PO tokens: runs YouTube's own minting code in a youtube.com tab (only with that option on) |
| `cookies` | *Send my YouTube cookies*: reads youtube.com's cookies (only on that click, or with sync on) |
| `alarms` | restarts the PO-token wait every minute (a background script that slept loses it) |
| host permission for **youtube.com** | asked when one of the two options above is turned on (optional) |
| host permission for **your server only** | asked at run time (optional), so the install asks for nothing broad |
| content script on `www.youtube.com`, `m.youtube.com` | the buttons; it reads the page's address and links, and adds its own elements |

The extension never sends anything anywhere but the server you set. With PO tokens on it opens youtube.com in a
tab of yours (when none is open), as you would.

## Install

Each GitHub release carries the extension: `tubekeep-extension-<version>.zip` (any browser) and, when the
release was signed, `tubekeep-firefox-<version>.xpi` (Firefox and its forks, signed by Mozilla). Every install
below is permanent unless it says otherwise.

- **Chrome / Chromium / Edge**: unpack the zip somewhere it can stay, `chrome://extensions` → *Developer mode* →
  *Load unpacked* → that folder. It survives restarts; Chrome reminds you now and then that a developer-mode
  extension is on. Updating = replace the folder's contents, then *Reload* on the extension's card.
- **Firefox** (140 or newer): open the signed `.xpi` (drag it onto a window, or *Add-ons* → ⚙ → *Install Add-on
  From File*). Unsigned, the release Firefox only takes it as a temporary add-on (`about:debugging` → *Load
  Temporary Add-on*, gone at restart).
- **Zen, LibreWolf and other Firefox forks**: the signed `.xpi` the same way. Forks that honour
  `xpinstall.signatures.required = false` in `about:config` (Zen and LibreWolf do; Firefox release ignores it)
  also install the unsigned zip permanently: *Install Add-on From File* → the zip.
- From the source: `npx web-ext build --source-dir extension` makes the same zip.

**Signing** (for the `.xpi`): Mozilla signs *unlisted* add-ons for self-distribution automatically, in minutes,
and never lists them on addons.mozilla.org. With an addons.mozilla.org account, create API credentials
(Developer Hub → *Manage API Keys*) and store them as the repository's Actions secrets `AMO_JWT_ISSUER` and
`AMO_JWT_SECRET`; the release workflow then signs every `v*` tag. Without them a release carries only the zip.
The manifest's version must equal the tag (the workflow checks), and Mozilla signs each version once: bump
`extension/manifest.json` with every release.

Then the options page opens from the popup: set the address you open tubekeep at, *Save and check*, allow the
permission. "Connected as …" means it works; "Sign in …" means open tubekeep once in this browser.

One manifest serves both browsers: `background.service_worker` for Chrome, `background.scripts` for Firefox
(each ignores the other's key), `browser_specific_settings.gecko` for Firefox's add-on id.

## Code

- `extension/lib.js`: the pure parts (the video id of a link, the server address however typed, what an answer
  means, an add's answer in words). Also imported by the web UI's share sheet: one copy.
- `extension/background.js`: the only code that talks to the server; the context menu; parking and sending
  after sign-in; the badge and notifications.
- `extension/content.js`: the buttons on YouTube. `popup.*`, `options.*`, `style.css` (tubekeep's palette, light or dark with
  the system). Icons are drawn by `web/scripts/icons.py`.

## Tests

- `npm test` in `web/` covers `lib.js` (addresses, redirect and 401 → sign in, a 200 HTML page is not success,
  answers in words).
- `npm run extension -- <base url> <name> <password> <video id>` in `web/`: the extension loaded into a full
  Chromium (`CHROMIUM=…`, default the system one; Playwright's headless shell cannot load extensions) against the
  real binary: the options check, a send while signed out (parked, tubekeep opens), signing in on tubekeep's form
  and the send going out by itself, the popup's status and an immediate send, and the buttons on YouTube's video,
  channel and playlist pages and on a thumbnail (YouTube is faked by the test with its markup: it never contacts
  Google). A copy of the
  extension with the host permission already granted is used: a headless browser cannot click *Allow*.

Not tested automatically: Firefox, and a real sign-in proxy.
