# Browser extension and phone

## The extension

For Firefox, Chrome and their relatives. It adds buttons to YouTube:

- on a video: **Download**, **Watch later** and **Subscribe**, or a mark that you have it already;
- on a channel or playlist: **Subscribe** and **Download all**;
- on any video under the pointer: download and watch later;
- in the right-click menu of YouTube links on every website.

### Install

Download it from the [releases page](https://github.com/Alneb/tubekeep/releases).

- **Firefox, LibreWolf, Zen**: open the `.xpi` file. If a release has none, LibreWolf and Zen can
  install the `.zip` through *Install Add-on From File*, after `xpinstall.signatures.required` is set
  to `false` in `about:config`.
- **Chrome, Chromium, Edge**: unpack the `.zip` into a folder that stays. Open `chrome://extensions`,
  turn on *Developer mode*, choose *Load unpacked* and pick the folder. To update, replace its
  content and press *Reload*.

Then open the extension's options and enter tubekeep's address.

It uses the sign-in of your browser, also behind a single sign-on proxy: sign in to tubekeep once,
and the extension is signed in. If you are signed out, it opens tubekeep and sends the video
afterwards. An [API token](API.md#tokens) also works.

### Helping the server

Two options, both off, for when [YouTube refuses the server](YOUTUBE.md#po-tokens-and-cookies). They
need an administrator:

- **Make PO tokens for the server in this browser.** Works while the browser is open. It may open a
  YouTube tab in the background.
- **Send my YouTube cookies.** The server then uses that Google account whenever YouTube asks for a sign-in.

### Permissions

The extension talks to YouTube's pages and your server, and nothing else. Access to your server is
asked for when you enter its address. Access to YouTube's cookies is used only by the option above.

## On a phone

Open tubekeep in the phone's browser and choose *Install* or *Add to home screen*. On Android,
tubekeep then appears in the share menu of the YouTube app: share a video and choose *Watch later* or
*Add*. This needs HTTPS.
