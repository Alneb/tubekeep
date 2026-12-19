<script>
  // Every YouTube playlist in the archive and the signed-in user's own, own first; a new one from here.
  import { get, post } from "../lib/api.js";
  import { go } from "../lib/router.svelte.js";
  import Icon from "../lib/Icon.svelte";
  import { count } from "../lib/format.js";

  let lists = $state(null);
  let error = $state(null);
  let making = $state(false);
  let title = $state("");

  $effect(() => {
    get("/playlists").then((l) => (lists = l), (e) => (error = e.message));
  });
  const own = $derived((lists ?? []).filter((p) => p.mine));
  const youtube = $derived((lists ?? []).filter((p) => !p.mine));

  async function make(e) {
    e.preventDefault();
    if (!title.trim()) return;
    try {
      const r = await post("/playlists", { title: title.trim() });
      go(`/playlist/${encodeURIComponent(r.id)}`);
    } catch (x) {
      error = x.message;
    }
  }
</script>

{#snippet grid(items)}
  <div class="tk-grid">
    {#each items as p (p.id)}
      <a class="tk-card" href={`/playlist/${encodeURIComponent(p.id)}`}>
        <div class="tk-thumb tk-pl-thumb">
          {#if p.thumb_url}<img src={`${p.thumb_url}?w=320`} srcset={`${p.thumb_url}?w=320 320w, ${p.thumb_url}?w=640 640w`} sizes="360px" alt="" loading="lazy" decoding="async" />{/if}
          <span class="tk-dur"><Icon name="list" size={12} /> {p.items}</span>
        </div>
        <div class="tk-meta">
          <div class="text">
            <div class="tk-title" title={p.title}>{p.title}</div>
            <div class="tk-sub">{p.mine ? "Yours" : p.channel_name || "YouTube playlist"} · {p.held === p.items ? count(p.items, "video") : `${p.held} of ${p.items} archived`}</div>
          </div>
        </div>
      </a>
    {/each}
  </div>
{/snippet}

<div class="tk-section-head">
  <h2>Playlists</h2>
  <button class="tk-btn" onclick={() => (making = !making)}><Icon name="plus" size={16} />New playlist</button>
</div>
{#if making}
  <form class="tk-search-page" onsubmit={make}>
    <input class="tk-input" bind:value={title} placeholder="Playlist title" aria-label="Playlist title" maxlength="200" />
    <button class="tk-btn primary" disabled={!title.trim()}>Create</button>
  </form>
{/if}
{#if error}<p class="tk-error">{error}</p>{/if}
{#if lists}
  {#if own.length}<h3 class="tk-h3">Yours</h3>{@render grid(own)}{/if}
  {#if youtube.length}<h3 class="tk-h3">From YouTube</h3>{@render grid(youtube)}{/if}
  {#if !lists.length}<p class="tk-hint">No playlists yet. Make one here, or save a video to one from its page. YouTube playlists appear when you subscribe to one or import them from TubeArchivist.</p>{/if}
{/if}
