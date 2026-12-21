# Comments: how many, when, and at what cost

tubekeep keeps as many comments as it can without making YouTube throttle the server. It does that in two passes,
and it never throws a kept comment away.

## What a comment costs (measured)

yt-dlp (2026.10) reads comments from YouTube's `next` API, one page per request
(`yt_dlp/extractor/youtube/_video.py`, `_comment_entries`):

- one request brings a page of **~20 top-level comments**;
- a thread's replies need **their own request**, which brings **~10 replies**; more replies, more requests;
- a reply limit of 0 makes no reply request at all.

So top-level comments are the cheap ones, and a cap of 10 replies per thread spends exactly one request per thread.
Measured on "Me at the zoo" (jNQXAC9IVRw, 2026-12-08), 200 comments each:

| yt-dlp `max_comments` (total, parents, replies, per thread) | requests | top-level comments kept |
|---|---|---|
| `200,all,all,5` | 38 (35 for reply threads) | 38 |
| `200,all,all,10` | 22 (20 for reply threads) | 20 |
| `200,all,0` (no replies) | ~11 (one per 20) | 200 |

The old setting, `1000,all,all,all`, spent all 1000 comments of that video on **2 threads**: one thread alone had 589
replies, fetched 10 per request.

## The two passes

1. **With the download**: up to `max` comments (default 1000), at most `replies_per_thread` replies per thread
   (default 10, one request each). When YouTube says the video has no more comments than the cap, every reply is
   taken: everything fits, and there is nothing to choose. A popular video costs about 100 requests here.
   *When* (`when`, Settings → Comments → When) says where this pass goes:
   - `with_download` (the default): in the probe before the video, the same page load the download then reuses.
     A comment problem fails the video, which is tried again later;
   - `after_filing`: a yt-dlp call of its own per video once the downloads are done, as TubeArchivist does (it
     fetches comments after the whole queue, in its post-processing). The next video never waits for them: the
     runner asks for them when nothing else is queued, one video at a time with its usual pause, and a task that
     arrives meanwhile goes first. One page load more per video, but a comment problem only leaves a note: the
     video stays, and the refresh brings the comments later (also when a stop or a restart came first).
2. **The deeper pass**: once per video, at the first refresh at least `deep_after_days` (default 7) after
   publication, when most comments have arrived. Up to `deep_max` (default 5000), the same per-thread rule. It rides on
   the refresh's own yt-dlp call (no second page load) and is **merged** into what was kept. Rationed: at most
   `deep_per_night` (default 2) per refresh run, the youngest videos first (the ladder runs before the slice);
   the rest wait for the next nights. Videos imported from TubeArchivist skip it unless `deep_imported` is on:
   they came with TA's comments, and making up for them all at once after an import (~250 requests per video)
   is what got a server behind YouTube's bot wall in December 2026.

Both pause `pause_ms` (default 500) between requests (`--sleep-requests`), and both run inside the runner, which does
one video at a time with its 10 s ± 50 % pause between videos. A rate limit stops the run (as for downloads, see
REFRESH.md); any other failure of the comment pass costs nothing: the refresh is redone without comments, and the
deeper pass waits for the next refresh.

Measured live on the same video (deep pass capped at 1500, 0.5 s pause): **119 s**, 1478 new comments merged, 978
from the download kept although not reached again: **2478 comments in 181 threads**, from 1000 in 2.

Why 5000 by default and not more: at ~10 comments a request on popular videos, 5000 is ~500 requests, ~7 minutes
for that one video, once. 10 000 doubles that per popular video, which is where a refresh night full of them starts
to look like a scraper. Videos with fewer comments cost far less (everything fits). Raise it if your library is
small; lower `pause_ms` only if you never see rate limits.

## Merging: nothing is dropped

`<stem>.comments.json.zst` stays yt-dlp's flat list. A pass is merged by comment id:

- new comments are added with `_first_seen` (unix seconds);
- comments seen again get `_last_seen`; when the text changed, the earlier text goes to `_edits [{text, until}]`;
- comments the pass did not reach are **kept unchanged**. Absence is not proof of deletion: a capped pass does not
  reach every comment. A comment whose `_last_seen` is older than the latest pass was simply not seen by it.

The pass is recorded as `comments_deep_at` in `<stem>.tubekeep.json`, so a rebuilt index does not run it again.

## Settings

In `<library>/.tubekeep/settings.json` (missing keys take their defaults), edited with `tubekeep config`, the API
(`GET`/`PUT /api/v1/settings`, administrators) or *Settings → Comments* in the UI, which also shows the rough cost.
The runner reads the file at the start of each task.

```text
tubekeep config                                      # everything, defaults filled in
tubekeep config set downloads.comments.max 3000
tubekeep config set downloads.comments.sort new
tubekeep config reset downloads.comments.max
```

| key (`downloads.comments.…`) | default | meaning |
|---|---|---|
| `max` | 1000 | at download; 0 = no comments at all |
| `replies_per_thread` | 10 | when the video has more comments than the pass takes |
| `deep_max` | 5000 | the deeper pass; 0 = never; not below `max` |
| `deep_after_days` | 7 | days after publication |
| `deep_per_night` | 2 | deeper passes per refresh run, youngest first |
| `deep_imported` | false | the deeper pass for videos imported from TubeArchivist too |
| `pause_ms` | 500 | between requests to YouTube |
| `sort` | `top` | `top` (YouTube's ranking) or `new` |

Values that look like typos are refused (`max` over 100 000, a pause over a minute, a deeper pass smaller than the
first).

## Not yet

- Repeating the deeper pass (say yearly) to catch late comments and record edits again: the merge supports it; only
  the schedule is missing.
- Comments of videos downloaded before this existed get their deeper pass at their next refresh, `deep_per_night`
  at a time.
