# Sharing

tubekeep can show chosen videos to people without an account, on pages under `/s/`. It is off until
you turn it on in **Settings → Sharing**.

- **Share links.** The **Share** button on a video or channel makes a link that only its holders can
  open. It can expire, counts its visits, and is removed in the settings.
- **Public.** Videos, channels and playlists on the *Public* list have a page at `/s/v/<id>`. You can
  also turn on a public list of them at `/s/`.
- **Never public.** What is on this list is never shown, not even through a link.

Visitors get the player and the title. You choose whether they also see the description, the
subtitles and the comments. They cannot reach anything else, and nothing they do is saved.

Playlists and channels are written as ids or YouTube links, one per line.

## Behind a sign-in proxy

Let `/s/` through without a sign-in, and nothing else:

```nginx
limit_req_zone $binary_remote_addr zone=tubekeep_share:10m rate=20r/s;

location /s/ {
    limit_req zone=tubekeep_share burst=200 nodelay;
    proxy_pass http://127.0.0.1:8090;
    proxy_set_header Remote-User "";
}
```

The pages are read-only, ask search engines not to list them, and answer "not found" for everything
that is not shared.
