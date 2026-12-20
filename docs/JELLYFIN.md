# Jellyfin

**Optional.** Jellyfin plays tubekeep's library without anything on this page, and tubekeep runs the same
without Jellyfin: with no `jellyfin.url` set (the default) it never contacts Jellyfin and logs nothing about it.
The sync below needs an API key only because watched state lives in Jellyfin's database, which its HTTP API is
the supported way into; a Jellyfin key can do what an administrator can, so give one only if you want the sync.

tubekeep's library is already a Jellyfin TV library: every channel is a show (`tvshow.nfo`, `poster.jpg`),
every video an episode with its `.nfo`, thumbnail and subtitles beside it (see [LAYOUT.md](LAYOUT.md)). Point a
Jellyfin library ("Shows", metadata from the `.nfo` files) at the library folder and it needs no plugin.

Each upload year is a season. Episodes carry no number, as with TubeArchivist's plugin by default, so
Jellyfin orders them by air date (the upload date in the `.nfo`). Versions before 0.2.4 wrote a number made
of the month, day and hour (`10417` for 4 January, 17:00); the server takes it out of the existing `.nfo`
files when it starts, including the ones Jellyfin saved. Jellyfin shows the change after a scan, and an item
that keeps its old number needs Refresh metadata → Replace all metadata.

What Jellyfin cannot know on its own is what you watched in tubekeep, and the other way round. The sync keeps
**watched** and the **resume position** the same on both sides.

## Setting it up

1. In Jellyfin: Dashboard → API Keys → add one for tubekeep.
2. Give the key to tubekeep in its environment as `TUBEKEEP_JELLYFIN_TOKEN` (an environment file or a secret).
   It is not a setting on purpose: `settings.json` is shown to every administrator and goes into backups.
3. In Settings → Jellyfin (or with `tubekeep config set`):
   - `jellyfin.url`: Jellyfin's address as tubekeep reaches it, e.g. `http://jellyfin:8096`;
   - `jellyfin.users`: who is who, `[{"tubekeep": "ana", "jellyfin": "ana"}, {"tubekeep": "ana", "jellyfin": "living-room"}]`.
     One tubekeep user may have several Jellyfin users (a TV account and a phone account), and one Jellyfin
     user may serve several tubekeep users (one person who signs in two ways): each pair keeps its own agreed
     states, so what one account watches reaches the other through Jellyfin, one sync later;
   - `jellyfin.library` (optional): only items of this Jellyfin library, by name;
   - `jellyfin.every_minutes`: how often the server syncs (15 by default; 0 = only by hand);
   - `jellyfin.scan_after_downloads` (on by default): after a download run that brought videos, ask Jellyfin to
     scan that library (`POST /Items/{library}/Refresh`, or `/Library/Refresh` for all), so they show up at once.
   Settings → Jellyfin says what is in effect: Off (no address), waiting for an API key (an address but no key:
   nothing is sent), no user pairs (only the scan after downloads), or On. `serve` logs the same line at start.
4. Check first: Settings → Jellyfin → **Check**, or `tubekeep jellyfin sync --dry-run`, reads both sides and says
   what a sync would change, changing nothing. `tubekeep jellyfin users` lists Jellyfin's user names.

Jellyfin saves files of its own beside the videos (its `.nfo`, `<stem>.trickplay/`, `season.nfo`, artwork).
`rebuild` ignores them, and deleting a video removes the ones named after it.

## How it decides

Each run lists the user's items in Jellyfin once (pages of 1000) and reads the user's state in tubekeep. Items
are matched to videos by the id in the file name: `… [<id>].<ext>` (tubekeep's layout) or `<id>.<ext>`
(TubeArchivist's), so Jellyfin's library may point at either; items that are not videos in this library (films,
shows) are left alone.

For every pair it keeps the state both sides last agreed on, per video:

- only one side differs from it: that side changed, and the change is copied to the other;
- both differ: the more recent change wins (tubekeep's last change against Jellyfin's `LastPlayedDate`);
- nothing agreed yet (the first run): watched on either side stays watched; otherwise the more recent position.

An agreement belongs to the Jellyfin item it was made with. When the library moves (pointed at another folder,
such as TubeArchivist's then tubekeep's), Jellyfin sees the same videos as new items with no played state: for
those nothing is agreed yet, so the first-run rule applies and nothing watched here is unwatched. The new item
then learns the state from tubekeep.

Positions less than 15 s apart count as the same, and the position of a watched video does not matter. A second
run right after the first changes nothing. A write that fails is reported and tried again next time.

Requests: one listing per pair and run (`GET /Items?userId=…&Recursive=true&Fields=Path`, plus `/Users` once),
and one `POST /UserItems/{item}/UserData` per item that has to change in Jellyfin. Jellyfin 10.9 or later.

## Compared with TubeArchivist's plugin

TubeArchivist does this from inside Jellyfin, in its metadata plugin (TubeArchivistMetadata):

| | TA's plugin | tubekeep |
|---|---|---|
| runs in | Jellyfin (a plugin, its own settings page) | tubekeep (Jellyfin's HTTP API, no plugin) |
| users | one Jellyfin user → TA; TA → a list of Jellyfin users; TA has one watched state for everyone | pairs; per-user state on both sides |
| Jellyfin → TA | at Jellyfin's start | every `every_minutes`, and on request |
| TA → Jellyfin | every 60 s: two TA requests per video per user, then Jellyfin's state is overwritten | one listing per pair, a write only where something differs |
| both directions on | a stale value on one side can undo a change on the other | the last agreed state tells which side changed |
| matching | the file name is the id (TA's layout) | `[id]` in the name, or TA's layout |

When moving from TubeArchivist, turn the plugin's two progress syncs off (or remove the plugin) once tubekeep
syncs: two syncs writing the same Jellyfin state would fight.

## Routes

`GET /api/v1/jellyfin` (status: whether the key is there, the last result), `GET /api/v1/jellyfin/users`,
`POST /api/v1/jellyfin/sync {dry_run}`: administrators; see [API.md](API.md).
