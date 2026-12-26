# The Android app

tubekeep as an app of its own, for Android 8 and newer: the library, a player made for fingers, and videos kept on the
phone.

## Install

Download `tubekeep.apk` from the [latest release](https://github.com/Alneb/tubekeep/releases/latest), open it, and allow
your browser to install apps when Android asks. Then type your server's address and sign in. The app looks on GitHub once
a day for a newer release and offers it in its settings.

It knows tubekeep's own sign-in, and Authelia or porter in front of it, with codes, passkeys and security keys (those need
Android 14 and an app that offers the key).

## What it does

- **Add from YouTube:** share a video to tubekeep, and your server downloads it.
- **Watch:** double tap to skip, hold for double speed, swipe for brightness and volume in full screen, pinch to fill the
  screen, drag down for the small player.
- **Without the picture in front of you:** it goes on in the background, or in a small window over other apps.
- **Without a network:** *Download* under a video keeps it on the phone, with its captions and chapters. What you watch
  offline is told to the server later.
- SponsorBlock, dislikes, captions, dubs, speed, loop and a sleep timer.

AV1, VP9 and H.264 play as the phone can: *Settings → This phone* says whether its chip does it. A phone without an AV1
chip decodes it in software, which may be too slow for large pictures.

## Build it

```sh
ANDROID_HOME=~/Android/Sdk bash android/build.sh --check
```

Android only updates an app that is signed with the same key. Make one, keep it safe, and never change it:

```sh
keytool -genkeypair -keystore tubekeep.jks -alias tubekeep -keyalg RSA -keysize 4096 -validity 20000
```

For releases made by GitHub, add the secrets `ANDROID_KEYSTORE_B64` (`base64 -w0 tubekeep.jks`) and
`ANDROID_KEYSTORE_PASSWORD`.
