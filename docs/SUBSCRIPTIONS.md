# Subscriptions and schedule

A subscription is a channel or playlist that tubekeep checks for new videos.

Subscribe from **Subscriptions**, a channel's page, the [browser extension](EXTENSION.md), or the
command line. You can give a channel, a handle, a playlist, or any video of the channel.

```sh
tubekeep sub add https://www.youtube.com/@handle --limit shorts=off
```

- A new subscription downloads what comes out **from now on**. For the back catalogue, use
  **Download older videos** on the channel's page.
- Limits say how many of the newest videos, shorts and streams each check looks at: a number, `all`
  or `off`.
- Streams are downloaded after they end, premieres once they are out.
- A video you deleted with **delete and ignore** does not come back.
- Unsubscribing keeps the downloaded videos.

## Schedule

**Settings → Schedule**:

| | default |
|---|---|
| check subscriptions | every 8 hours |
| look at kept videos again ([why](LAYOUT.md#when-a-video-changes-on-youtube)) | at 03:00 |
| back up the index | at 04:00, the newest 7 kept |

## Notifications

**Settings → Notifications** takes [Apprise](https://github.com/caronc/apprise) addresses, one per
line, such as `ntfy://ntfy.sh/my-topic` or `tgram://token/chat`. Choose which events to hear about:
finished downloads, new videos found, or problems.
