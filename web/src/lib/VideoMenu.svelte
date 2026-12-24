<script>
  import Menu from "./Menu.svelte";
  import { get } from "./api.js";
  import { editVideo } from "./edit.svelte.js";
  import { isOwn } from "./own.js";
  import { go } from "./router.svelte.js";
  import { session } from "./session.svelte.js";
  import { shell } from "./shell.svelte.js";
  import { videoMenu } from "./videoMenu.svelte.js";
  import { myPlaylists, newPlaylist, removeVideo, setLater, setQueued, setWatched, toggleInPlaylist } from "./actions.js";

  const m = $derived(videoMenu.open);
  let full = $state(null); // what the list does not say: on Watch later, on which playlists, waiting for a refresh
  let lists = $state(null);
  $effect(() => {
    const id = m?.v.id;
    full = lists = null;
    if (!id) return;
    get(`/videos/${id}`).then((x) => m?.v.id === id && (full = x), () => {});
    myPlaylists().then((l) => m?.v.id === id && (lists = l), () => {});
  });
  const pages = $derived.by(() => {
    if (!m) return null;
    const { v, changed } = m;
    const watched = !!m.mine?.watched_at;
    const later = !!full?.later;
    const rows = [
      { icon: "play", label: "Play", on: () => go(`/watch/${v.id}`) },
      { icon: "clock", label: later ? "Remove from Watch later" : "Watch later", on: async () => (await setLater(v.id, !later), changed?.("later", { ...v, later: !later })) },
      { icon: "list", label: "Save to a playlist", to: "playlists" },
      { icon: "check", label: watched ? "Mark as not watched" : "Mark as watched", on: async () => (await setWatched(v.id, !watched), changed?.(watched ? "unwatched" : "watched", v)) },
      { icon: "channels", label: "Go to the channel", on: () => go(`/channel/${v.channel_id}`) },
      ...(v.media_url ? [{ icon: "download", label: "Download the file", href: v.media_url, download: true }] : []),
      ...(isOwn(v.id) ? [] : [{ icon: "external", label: "Open on YouTube", href: `https://www.youtube.com/watch?v=${v.id}`, out: true }]),
    ];
    if (session.me?.admin) {
      const queued = !!full?.refresh.queued;
      if (isOwn(v.id)) rows.push({ icon: "edit", label: "Edit details", on: () => editVideo(v, () => changed?.("edited", v)) });
      else rows.push({ icon: "refresh", label: queued ? "Do not refresh it next" : "Check on YouTube again", on: () => setQueued(v.id, !queued) });
      rows.push({ line: true }, { icon: "trash", label: "Delete…", danger: true, on: async () => (await removeVideo(v)) && changed?.("deleted", v) });
    }
    return {
      main: { title: v.title, rows },
      playlists: {
        title: "Save to a playlist",
        rows: [
          ...(lists ?? []).map((p) => {
            const on = !!full?.playlists.some((x) => x.id === p.id);
            return { label: p.title, toggle: on, on: async () => { const now = await toggleInPlaylist(v.id, p.id); full.playlists = now ? [...full.playlists, p] : full.playlists.filter((x) => x.id !== p.id); } };
          }),
          ...(lists && !lists.length ? [{ note: "No playlists of yours yet." }] : []),
          { icon: "plus", label: "New playlist…", on: () => newPlaylist([v.id]) },
        ],
      },
    };
  });
</script>

{#if m}{#key m}<Menu {pages} anchor={m.anchor} sheet={m.sheet || shell.phone} width={250} onclose={() => (videoMenu.open = null)} />{/key}{/if}
