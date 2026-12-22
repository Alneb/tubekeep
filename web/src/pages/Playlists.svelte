<script>
  // Every YouTube playlist in the archive and the signed-in user's own, own first; a new one from here.
  import { get } from "../lib/api.js";
  import { go } from "../lib/router.svelte.js";
  import Head from "../lib/Head.svelte";
  import { newPlaylist } from "../lib/actions.js";
  import Icon from "../lib/Icon.svelte";
  import { count } from "../lib/format.js";

  let lists = $state(null);
  let error = $state(null);

  $effect(() => {
    get("/playlists").then((l) => (lists = l), (e) => (error = e.message));
  });
  const own = $derived((lists ?? []).filter((p) => p.mine));
  const youtube = $derived((lists ?? []).filter((p) => !p.mine));

  async function make() {
    try {
      const p = await newPlaylist();
      if (p) go(`/playlist/${encodeURIComponent(p.id)}`);
    } catch (x) {
      error = x.message;
    }
  }
</script>

{#snippet grid(items)}
  <div class="tk-grid">
    {#each items as p (p.id)}
      <article class="tk-card tk-stack">
        <span class="tk-thumb">
          {#if p.thumb_url}<img src={`${p.thumb_url}?w=320`} srcset={`${p.thumb_url}?w=320 320w, ${p.thumb_url}?w=640 640w`} sizes="360px" alt="" loading="lazy" decoding="async" />{:else}<Icon name="list" size={30} />{/if}
          <span class="tk-dur"><Icon name="list" size={12} />{p.items}</span>
        </span>
        <div class="text">
          <div class="tk-title" title={p.title}>{p.title}</div>
          <div class="tk-sub">{p.mine ? "Yours" : p.channel_name || "YouTube playlist"} · {p.held === p.items ? count(p.items, "video") : `${p.held} of ${p.items} archived`}</div>
        </div>
        <a class="link" href={`/playlist/${encodeURIComponent(p.id)}`} aria-label={p.title}></a>
      </article>
    {/each}
  </div>
{/snippet}

<Head title="Playlists" n={lists?.length || null}><button class="tk-btn" onclick={make}><Icon name="plus" size={17} />New playlist</button></Head>
{#if error}<p class="tk-error">{error}</p>{/if}
{#if lists}
  {#if own.length}<section class="tk-section"><h2 class="tk-h3">Yours</h2>{@render grid(own)}</section>{/if}
  {#if youtube.length}<section class="tk-section"><h2 class="tk-h3">From YouTube</h2>{@render grid(youtube)}</section>{/if}
  {#if !lists.length}<p class="tk-empty"><Icon name="list" size={34} />No playlists yet. Make one here, or save a video to one from its page. YouTube playlists appear when you subscribe to one or import them from TubeArchivist.</p>{/if}
{/if}
