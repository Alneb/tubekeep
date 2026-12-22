# Jellyfin

The library works in Jellyfin as it is. Add its folder as a library of type **Shows**, with **Nfo** as
the metadata reader and the online sources turned off. Channels are shows, years are seasons and
videos are episodes.

## Syncing what you watched

tubekeep can keep watched marks and positions the same on both sides. It needs Jellyfin 10.9 or
newer, and no plugin.

1. In Jellyfin, make a key under **Dashboard → API Keys**.
2. Give it to tubekeep as the environment variable `TUBEKEEP_JELLYFIN_TOKEN`.
3. In tubekeep, open **Settings → Jellyfin**. Enter Jellyfin's address and say which accounts belong
   together. One person can have several accounts on either side.
4. Press **Check**. It shows what a sync would change, and changes nothing.

The sync runs every 15 minutes. When both sides changed, the newer change wins. tubekeep also asks
Jellyfin to look for new files after each download.

A Jellyfin API key has full access to Jellyfin, so give it only if you want the sync.

On the command line: `tubekeep jellyfin sync --dry-run`.
