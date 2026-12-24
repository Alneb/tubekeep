# Getting along with YouTube

YouTube slows down or blocks addresses that ask for too much. tubekeep does one thing at a time with
pauses between, and the defaults suit a home connection.

## Messages and what to do

| message | what tubekeep does | what you can do |
|---|---|---|
| Sign in to confirm you're not a bot | waits three hours | usually nothing. If it stays, use [PO tokens or cookies](#po-tokens-and-cookies), and longer pauses |
| Too many requests | waits 30 minutes | nothing |
| No network | waits five minutes | check the connection |
| Age restricted, or members only | marks the item as failed | add cookies of an account that may watch it |
| A challenge could not be solved, or formats are missing | stops | update yt-dlp: set `TUBEKEEP_YTDLP_UPDATE` ([INSTALL.md](INSTALL.md#environment)) |

**Downloads** shows how long a wait lasts and can end it early.

## PO tokens and cookies

Both make YouTube trust the server more. The [browser extension](EXTENSION.md#helping-the-server)
can provide them.

- **PO tokens**: your browser makes them when needed. No account is involved, so try this first. A
  separate token provider also works (**Settings → Downloads**).
- **Cookies**: used only when YouTube asks for a sign-in: age-restricted, members-only and private
  videos, private playlists, and the "not a bot" check (then for three hours). Those requests run as
  that Google account. Use a spare one, as YouTube may restrict it.

Cookies from a browser you keep using stop working within hours, because the browser renews its
session. For cookies that last, sign in to YouTube in a **private window**, export the cookies with
a "cookies.txt" add-on, close the window, and upload the file in **Settings → Cookies**.

## Quality and size

**Settings → Downloads** sets the largest resolution, the preferred codecs and the file type. Custom
yt-dlp format strings work too. **Statistics → Big files** can download large videos again in a
smaller size.

## Comments and subtitles

Comments cost many requests. By default tubekeep takes up to 1,000 with the download and, a week
later, once more up to 5,000. **Settings → Comments** changes this.

Subtitles written by people are always kept in the languages you choose. Automatic captions come in
the video's own language. Machine translations are fetched later, a few each night, since YouTube
limits them the most.

## Speed

`tubekeep config set downloads.rate_limit_kib 5000` limits the bandwidth.
`downloads.pause_seconds` is the pause between videos (10, randomly up to half longer or shorter).
