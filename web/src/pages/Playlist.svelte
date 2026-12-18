<script>
  // One playlist: its entries in order. Entries the archive does not hold stay in their place, greyed, with a
  // link to YouTube. The user's own playlist can be renamed, reordered, trimmed and deleted.
  import { del, get, patch, put } from "../lib/api.js";
  import { go } from "../lib/router.svelte.js";
  import Icon from "../lib/Icon.svelte";
  import VideoCard from "../lib/VideoCard.svelte";
  import { count } from "../lib/format.js";

  let { id } = $props();
  let p = $state(null);
  let error = $state(null);
  let renaming = $state(false);
  let title = $state("");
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
  async function rename(e) {
    e.preventDefault();
    try {
      await patch(`/playlists/${encodeURIComponent(id)}`, { title: title.trim() });
      renaming = false;
      load();
    } catch (x) {
      error = x.message;
    }
  }
  async function remove() {
    if (!confirm(`Delete the playlist “${p.title}”? The videos stay in the library.`)) return;
    try {
      await del(`/playlists/${encodeURIComponent(id)}`);
      go("/playlists", { replace: true });
    } catch (x) {
      error = x.message;
    }
  }
</script>

{#if error}<p class="tk-error">{error}</p>{/if}
{#if p}
  <div class="tk-section-head">
    {#if renaming}
      <form class="tk-search-page" onsubmit={rename}>
        <input class="tk-input" bind:value={title} aria-label="Playlist title" maxlength="200" />
        <button class="tk-btn primary" disabled={!title.trim()}>Save</button>
        <button class="tk-btn" type="button" onclick={() => (renaming = false)}>Cancel</button>
      </form>
    {:else}
      <h2>{p.title}</h2>
      <span class="n">{p.held === p.items ? count(p.items, "video") : `${p.held} of ${p.items} archived`}</span>
    {/if}
  </div>
  <p class="tk-hint">
    {#if p.mine}Your playlist.{:else}YouTube playlist{p.channel_name ? ` by ${p.channel_name}` : ""} · as of {p.updated_at.slice(0, 10)} · <a href={`https://www.youtube.com/playlist?list=${p.id}`} target="_blank" rel="noreferrer">on YouTube</a>{/if}
    {#if p.description}<br />{p.description}{/if}
  </p>
  <div class="tk-chips">
    {#if first}<a class="tk-btn primary" href={href(first.id)}><Icon name="play" size={16} />Play all</a>{/if}
    {#if p.mine}
      <button class="tk-btn" onclick={() => ((title = p.title), (renaming = true))}><Icon name="edit" size={16} />Rename</button>
      <button class="tk-btn" onclick={remove}><Icon name="trash" size={16} />Delete playlist</button>
    {/if}
  </div>
  <div class="tk-pl-entries">
    {#each p.entries as e, i (e.pos)}
      <div class="tk-pl-entry">
        <span class="n">{i + 1}</span>
        {#if e.card}
          <VideoCard v={e.card} compact href={href(e.id)} />
        {:else}
          <div class="absent">{e.title || e.id}{e.channel_name ? ` · ${e.channel_name}` : ""} — not archived · <a href={`https://www.youtube.com/watch?v=${e.id}`} target="_blank" rel="noreferrer">YouTube</a></div>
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
    {#if !p.entries.length}<p class="tk-hint">Empty. Add videos with “Save” under a video.</p>{/if}
  </div>
{/if}
