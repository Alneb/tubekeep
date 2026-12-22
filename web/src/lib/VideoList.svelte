<script>
  // A grid of videos that loads more as you scroll. `path` is an API path answering a page ({items,total,page,
  // size}); `pick` finds the page in another shape (search); `onfirst` sees the whole first answer. The user's
  // `filters`: the page's own row of choices, which the Select button joins.
  // progress is overlaid per page from /mine. Changing `path` starts over.
  import { untrack } from "svelte";
  import { del, get, put } from "./api.js";
  import { session } from "./session.svelte.js";
  import Icon from "./Icon.svelte";
  import { tasks } from "./tasks.svelte.js";
  import VideoCard from "./VideoCard.svelte";

  let { path, pick = (r) => r, onfirst = null, empty = "Nothing here yet.", total = $bindable(null), row = false, bulk = false, filters = null } = $props();
  // Bulk: "Select" turns the cards into checkboxes; the bar acts on every chosen video, one request each.
  let selecting = $state(false);
  let chosen = $state(new Set());
  let working = $state(null);
  let lists = $state([]);
  let target = $state("");
  const pick1 = (id) => {
    const s = new Set(chosen);
    s.has(id) ? s.delete(id) : s.add(id);
    chosen = s;
  };
  async function each(label, fn) {
    const ids = [...chosen];
    let done = 0;
    working = `${label} 0 / ${ids.length}`;
    try {
      for (const id of ids) {
        await fn(id);
        working = `${label} ${++done} / ${ids.length}`;
      }
      chosen = new Set();
      selecting = false;
      restart();
    } catch (e) {
      error = e.message;
    } finally {
      working = null;
    }
  }
  async function startSelect() {
    selecting = true;
    lists = (await get("/playlists")).filter((p) => p.mine);
  }
  async function toPlaylist() {
    if (!target) return;
    const cur = (await get(`/playlists/${encodeURIComponent(target)}`)).entries.map((e) => e.id);
    const add = [...chosen].filter((id) => !cur.includes(id));
    working = "Adding…";
    try {
      await put(`/playlists/${encodeURIComponent(target)}/items`, { videos: [...cur, ...add] });
      chosen = new Set();
      selecting = false;
    } catch (e) {
      error = e.message;
    } finally {
      working = null;
    }
  }
  function removeAll() {
    if (confirm(`Delete ${chosen.size} video${chosen.size === 1 ? "" : "s"} and everything kept with them? This cannot be undone.`))
      each("Deleting", (id) => del(`/videos/${id}`));
  }
  let items = $state([]);
  let mine = $state({});
  let error = $state(null);
  let loading = $state(false);
  let sentinel = $state();
  let page = 0;
  let gen = 0;

  async function more() {
    if (loading || (total !== null && items.length >= total)) return;
    const g = gen;
    loading = true;
    try {
      const sep = path.includes("?") ? "&" : "?";
      const r = await get(`${path}${sep}page=${page + 1}&size=${row ? 12 : 48}`);
      if (g !== gen) return;
      if (page === 0) onfirst?.(r);
      const p = pick(r);
      page = p.page;
      total = p.total;
      items = [...items, ...p.items];
      if (p.items.length) {
        const m = await get(`/mine?ids=${p.items.map((v) => v.id).join(",")}`);
        if (g === gen) mine = { ...mine, ...m };
      }
    } catch (e) {
      if (g === gen) error = e.message;
    } finally {
      if (g === gen) loading = false;
    }
  }

  function restart() {
    gen++;
    stale = false;
    items = [];
    mine = {};
    total = null;
    page = 0;
    error = null;
    loading = false;
    more();
  }

  $effect(() => {
    path;
    untrack(restart);
  });
  // Something finished downloading or refreshing: the first page may have changed. Reloaded at most every few
  // seconds (a run finishes many), and never under someone scrolled past the first page or choosing videos:
  // the list would jump back to the top. Those get a button instead.
  let seen = tasks.changes;
  let stale = $state(false);
  let later;
  $effect(() => {
    const c = tasks.changes;
    if (c === seen) return;
    seen = c;
    if (selecting || page > 1) return void (stale = true);
    clearTimeout(later);
    later = setTimeout(() => !selecting && page <= 1 && restart(), 3000);
  });
  $effect(() => () => clearTimeout(later));
  $effect(() => {
    if (!sentinel || row) return;
    const io = new IntersectionObserver((es) => es[0].isIntersecting && more(), { rootMargin: "800px" });
    io.observe(sentinel);
    return () => io.disconnect();
  });
</script>

{#snippet select()}{#if bulk && total && !selecting}<button class="tk-btn tk-select" onclick={startSelect}><Icon name="check" size={16} />Select</button>{/if}{/snippet}
{#if filters}
  <div class="tk-chips">{@render filters()}{@render select()}</div>
{:else if bulk && total && !selecting}
  <div class="tk-bulk">{@render select()}</div>
{/if}
{#if bulk && selecting}
  <div class="tk-bulk on">
      <span class="n">{chosen.size} chosen</span>
      <button class="tk-btn" onclick={() => (chosen = new Set(items.map((v) => v.id)))}>All shown</button>
      <button class="tk-btn" disabled={!chosen.size || working} onclick={() => each("Marking", (id) => put(`/videos/${id}/watched`, { watched: true }))}>Mark watched</button>
      <button class="tk-btn" disabled={!chosen.size || working} onclick={() => each("Marking", (id) => put(`/videos/${id}/watched`, { watched: false }))}>Mark unwatched</button>
      {#if path.startsWith("/later")}
        <button class="tk-btn" disabled={!chosen.size || working} onclick={() => each("Removing", (id) => put(`/videos/${id}/later`, { later: false }))}>Remove from Watch later</button>
      {:else}
        <button class="tk-btn" disabled={!chosen.size || working} onclick={() => each("Saving", (id) => put(`/videos/${id}/later`, { later: true }))}>Watch later</button>
      {/if}
      {#if lists.length}
        <select class="tk-input tk-sort" bind:value={target} aria-label="Playlist"><option value="">Add to playlist…</option>{#each lists as p (p.id)}<option value={p.id}>{p.title}</option>{/each}</select>
        <button class="tk-btn" disabled={!chosen.size || !target || working} onclick={toPlaylist}>Add</button>
      {/if}
      {#if session.me?.admin}<button class="tk-btn" disabled={!chosen.size || working} title="The next nightly refresh takes them first"
        onclick={() => each("Queueing", (id) => put(`/videos/${id}/refresh`, { queued: true }))}><Icon name="refresh" size={16} />Refresh</button>{/if}
      {#if session.me?.admin}<button class="tk-btn danger" disabled={!chosen.size || working} onclick={removeAll}><Icon name="trash" size={16} />Delete</button>{/if}
      <button class="tk-btn tk-done" onclick={() => ((selecting = false), (chosen = new Set()))}>Done</button>
      {#if working}<span class="n">{working}</span>{/if}
  </div>
{/if}
{#if stale && !selecting}
  <button class="tk-btn tk-stale" onclick={() => (document.querySelector(".tk-main")?.scrollTo(0, 0), restart())}>New downloads: show them</button>
{/if}
{#if error}
  <p class="tk-error">{error}</p>
{:else if total === 0}
  <p class="tk-empty">{empty}</p>
{/if}
<div class={row ? "tk-row" : "tk-grid"}>
  {#each items as v (v.id)}
    {#if selecting}
      <div class="tk-pick" class:on={chosen.has(v.id)} role="checkbox" aria-checked={chosen.has(v.id)} tabindex="0"
        onclick={(e) => { e.preventDefault(); pick1(v.id); }} onkeydown={(e) => (e.key === " " || e.key === "Enter") && (e.preventDefault(), pick1(v.id))}>
        <span class="box"><Icon name="check" size={14} /></span>
        <VideoCard {v} mine={mine[v.id]} />
      </div>
    {:else}
      <VideoCard {v} mine={mine[v.id]} />
    {/if}
  {/each}
  {#if loading && !items.length}
    {#each { length: row ? 4 : 8 } as _}<div class="tk-card tk-skel" aria-hidden="true"><div class="tk-thumb"></div><div><i></i><i></i></div></div>{/each}
  {/if}
</div>
{#if !row}<div bind:this={sentinel} class="tk-sentinel">{#if loading && items.length}Loading…{/if}</div>{/if}
