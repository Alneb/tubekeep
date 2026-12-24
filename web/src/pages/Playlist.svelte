<script>
  // One playlist: its entries in order. Entries the archive does not hold stay in their place, greyed, with a
  // link to YouTube. The user's own playlist can be renamed, reordered, trimmed and deleted.
  import { del, get, patch, put } from "../lib/api.js";
  import { go } from "../lib/router.svelte.js";
  import Head from "../lib/Head.svelte";
  import { ask, sure } from "../lib/dialogs.svelte.js";
  import { isOwn } from "../lib/own.js";
  import Icon from "../lib/Icon.svelte";
  import VideoCard from "../lib/VideoCard.svelte";
  import { count } from "../lib/format.js";

  let { id } = $props();
  let p = $state(null);
  let error = $state(null);
  let busy = $state(false);

  function load() {
    const want = id;
    error = null;
    get(`/playlists/${encodeURIComponent(want)}`).then((x) => want === id && (p = x), (e) => (error = e.message));
  }
  $effect(() => {
    p = null;
    error = null;
    load();
  });

  const href = (vid) => `/watch/${vid}?list=${encodeURIComponent(id)}`;
  const first = $derived(p?.entries.find((e) => e.card));

  async function order(ids) {
    busy = true;
    try {
      await put(`/playlists/${encodeURIComponent(id)}/items`, { videos: ids });
      load();
    } catch (e) {
      error = e.message;
    } finally {
      busy = false;
    }
  }
  const ids = () => p.entries.map((e) => e.id);
  function move(i, by) {
    const l = ids();
    [l[i], l[i + by]] = [l[i + by], l[i]];
    order(l);
  }
  const drop = (i) => order(ids().filter((_, j) => j !== i));
  async function rename() {
    const a = await ask({ title: "Rename the playlist", ok: "Save", field: { label: "Title", value: p.title } });
    if (!a?.text.trim()) return;
    try {
      await patch(`/playlists/${encodeURIComponent(id)}`, { title: a.text.trim() });
      load();
    } catch (x) {
      error = x.message;
    }
  }
  async function remove() {
    if (!(await sure("Delete this playlist?", `“${p.title}” goes; its videos stay in the library.`, "Delete"))) return;
    try {
      await del(`/playlists/${encodeURIComponent(id)}`);
      go("/playlists", { replace: true });
    } catch (x) {
      error = x.message;
    }
  }
</script>

{#if error}{#if !p}<Head title="Playlist" />{/if}<p class="tk-error">{error}</p>{/if}
{#if p}
  <Head title={p.title} n={p.held === p.items ? count(p.items, "video") : `${p.held} of ${p.items} archived`} />
  <p class="tk-hint">
    {#if p.mine}Your playlist.{:else}YouTube playlist{p.channel_name ? ` by ${p.channel_name}` : ""} · as of {p.updated_at.slice(0, 10)} · <a class="tk-link" href={`https://www.youtube.com/playlist?list=${p.id}`} target="_blank" rel="noreferrer">on YouTube</a>{/if}
    {#if p.description}<br />{p.description}{/if}
  </p>
  <div class="tk-chips">
    {#if first}<a class="tk-btn primary" href={href(first.id)}><Icon name="mark" size={16} />Play all</a>{/if}
    {#if p.mine}
      <button class="tk-btn" onclick={rename}><Icon name="edit" size={16} />Rename</button>
      <button class="tk-btn quiet-danger" onclick={remove}><Icon name="trash" size={16} />Delete playlist</button>
    {/if}
  </div>
  <div class="tk-pl-entries">
    {#each p.entries as e, i (e.pos)}
      <div class="tk-pl-entry">
        <span class="n">{i + 1}</span>
        {#if e.card}
          <VideoCard v={e.card} compact href={href(e.id)} />
        {:else}
          <div class="absent">{e.title || e.id}{e.channel_name ? ` · ${e.channel_name}` : ""}{#if isOwn(e.id)}: no longer in the library{:else}: not archived · <a class="tk-link" href={`https://www.youtube.com/watch?v=${e.id}`} target="_blank" rel="noreferrer">YouTube</a>{/if}</div>
        {/if}
        {#if p.mine}
          <div class="tools">
            <button class="tk-icon-btn" disabled={busy || i === 0} onclick={() => move(i, -1)} aria-label="Move up"><Icon name="up" size={16} /></button>
            <button class="tk-icon-btn" disabled={busy || i === p.entries.length - 1} onclick={() => move(i, 1)} aria-label="Move down"><Icon name="down" size={16} /></button>
            <button class="tk-icon-btn" disabled={busy} onclick={() => drop(i)} aria-label="Remove from playlist"><Icon name="x" size={16} /></button>
          </div>
        {/if}
      </div>
    {/each}
    {#if !p.entries.length}<p class="tk-empty"><Icon name="list" size={34} />Empty. Add videos with Save under a video, or from a video's menu in a list.</p>{/if}
  </div>
{/if}
