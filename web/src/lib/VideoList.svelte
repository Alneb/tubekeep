<script>
  // Videos that load more as you scroll, as a list (the default) or a grid (`settings.view`, one choice for every
  // page; `view` fixes it). `path` is an API path answering a page ({items,total,page,size}); `pick` finds the page in
  // another shape (search); `onfirst` sees the whole first answer. `filters`: the page's own row of choices, which the
  // Select button and the list/grid switch join. `sort` and `onsort`: the order, changed by the list's headings.
  // `own`: all of one channel, which then goes unsaid. The user's progress is overlaid per page from /mine. Changing
  // `path` starts over.
  import { untrack } from "svelte";
  import { del, get, put } from "./api.js";
  import { session } from "./session.svelte.js";
  import { isOwn } from "./own.js";
  import Icon from "./Icon.svelte";
  import { tasks } from "./tasks.svelte.js";
  import VideoCard from "./VideoCard.svelte";
  import VideoRow from "./VideoRow.svelte";
  import { sure } from "./dialogs.svelte.js";
  import { setSetting, settings } from "./settings.svelte.js";
  import { count } from "./format.js";
  import { myPlaylists, newPlaylist } from "./actions.js";

  let { path, pick = (r) => r, onfirst = null, empty = "Nothing here yet.", total = $bindable(null), row = false, bulk = false, filters = null, view = null, own = false, sort = null, onsort = null, icon = "library" } = $props();
  const list = $derived(!row && (view ?? settings.view) === "list");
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
    lists = await myPlaylists();
  }
  async function toPlaylist() {
    if (!target) return;
    if (target === "new") {
      if (await newPlaylist([...chosen])) (chosen = new Set()), (selecting = false);
      target = "";
      return;
    }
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
  async function removeAll() {
    if (await sure(`Delete ${count(chosen.size, "video")}?`, "The files and everything kept with them (subtitles, comments, pictures, history) are removed from the disk. This cannot be undone.", "Delete"))
      each("Deleting", (id) => del(`/videos/${id}`));
  }
  let items = $state([]);
  let mine = $state({});
  let error = $state(null);
  let loading = $state(false);
  let sentinel = $state();
  let page = 0;
  let end = false; // a page brought nothing new
  let gen = 0;

  async function more() {
    if (loading || end || (total !== null && items.length >= total)) return;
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
      // A download between two pages moves everything on by one: the last of the page before comes again.
      const have = new Set(items.map((v) => v.id));
      const fresh = p.items.filter((v) => !have.has(v.id));
      end = !fresh.length;
      items = [...items, ...fresh];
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
    end = false;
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
    // The margin counts only for the element that scrolls, not for the window. An observer tells changes only: after
    // each page a new one looks again, for a window so large that the end of the list is still in view.
    items.length;
    const io = new IntersectionObserver((es) => es[0].isIntersecting && more(), { root: sentinel.closest(".tk-main"), rootMargin: "800px" });
    io.observe(sentinel);
    return () => io.disconnect();
  });
  // Something was done to one video from its menu: shown at once, without starting the list over.
  function changed(what, v) {
    if (what === "edited") get(`/videos/${v.id}`).then((x) => (items = items.map((i) => (i.id === x.id ? { ...i, ...x } : i))), () => {});
    else if (what === "deleted" || (what === "later" && !v.later && path.startsWith("/later")) || (what === "unwatched" && path.startsWith("/history"))) {
      items = items.filter((x) => x.id !== v.id);
      total -= 1;
    } else if (what === "watched") mine[v.id] = { ...(mine[v.id] ?? { position_s: 0 }), watched_at: new Date().toISOString() };
    else if (what === "unwatched") mine[v.id] = { position_s: 0, watched_at: null };
  }
  const pickable = (v) => (selecting ? (e) => {
    if (e.type === "keydown" && e.key !== " " && e.key !== "Enter") return;
    e.preventDefault();
    pick1(v.id);
  } : null);
</script>

{#snippet tools()}
  {#if bulk && total && !selecting}<button class="tk-chip tk-select" onclick={startSelect} title="Choose several"><Icon name="check" size={16} /><span class="word">Select</span></button>{/if}
  {#if !view && !row}
    <div class="tk-seg" role="group" aria-label="Show as">
      <button class:on={list} aria-pressed={list} onclick={() => setSetting("view", "list")} aria-label="List" title="List"><Icon name="rows" size={18} /></button>
      <button class:on={!list} aria-pressed={!list} onclick={() => setSetting("view", "grid")} aria-label="Grid" title="Grid"><Icon name="library" size={17} /></button>
    </div>
  {/if}
{/snippet}
{#snippet head(label, asc, desc = asc, cls = "")}
  {@const on = (sort || "newest") === asc || (sort || "newest") === desc}
  {#if onsort}<button class={cls} class:on aria-label={`Sort by ${label.toLowerCase()}`} onclick={() => onsort((sort || "newest") === asc ? desc : asc)}>{label}{#if on}<Icon name={(sort || "newest") === asc ? "down" : "up"} size={14} />{/if}</button>
  {:else}<span class={cls}>{label}</span>{/if}
{/snippet}

{#if !selecting && (filters || (bulk && total) || (!view && !row && total))}
  <div class="tk-chips tk-filters"><div class="choices">{@render filters?.()}</div><span class="tk-grow"></span>{@render tools()}</div>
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
      <select class="tk-input" bind:value={target} onchange={toPlaylist} disabled={!chosen.size || working} aria-label="Add to a playlist"><option value="">Add to playlist…</option>{#each lists as p (p.id)}<option value={p.id}>{p.title}</option>{/each}<option value="new">New playlist…</option></select>
      {#if session.me?.admin}<button class="tk-btn" disabled={!chosen.size || working} title="The next nightly refresh takes them first"
        onclick={() => each("Queueing", (id) => (isOwn(id) ? null : put(`/videos/${id}/refresh`, { queued: true })))}><Icon name="refresh" size={16} />Refresh</button>{/if}
      {#if session.me?.admin}<button class="tk-btn danger" disabled={!chosen.size || working} onclick={removeAll}><Icon name="trash" size={16} />Delete</button>{/if}
      {#if working}<span class="n">{working}</span>{/if}
      <button class="tk-btn tk-done" onclick={() => ((selecting = false), (chosen = new Set()))}>Done</button>
  </div>
{/if}
{#if stale && !selecting}
  <button class="tk-btn tk-stale" onclick={() => (document.querySelector(".tk-main")?.scrollTo(0, 0), restart())}>New downloads: show them</button>
{/if}
{#if error}
  <p class="tk-error">{error}</p>
{:else if total === 0}
  <p class="tk-empty"><Icon name={icon} size={34} />{empty}</p>
{/if}
{#if list && items.length}
  <div class="tk-list" class:own>
    <div class="tk-vrow head"><span></span>{@render head("Video", "title")}<span class="chan">Channel</span>{@render head("Date", "newest", "oldest", "date")}{@render head("Length", "longest", "shortest", "num")}<span class="quality">Quality</span><span class="num size">Size</span><span>State</span><span></span></div>
    {#each items as v (v.id)}<VideoRow {v} {own} mine={mine[v.id]} {changed} pick={pickable(v)} on={selecting && chosen.has(v.id)} />{/each}
  </div>
{:else}
  <div class={row ? "tk-row" : "tk-grid"}>
    {#each items as v (v.id)}<VideoCard {v} {own} mine={mine[v.id]} {changed} pick={pickable(v)} on={selecting && chosen.has(v.id)} />{/each}
    {#if loading && !items.length}
      {#each { length: row ? 4 : 8 } as _}<div class="tk-card tk-skel" aria-hidden="true"><div class="tk-thumb"></div><div><i></i><i></i></div></div>{/each}
    {/if}
  </div>
{/if}
{#if !row}<div bind:this={sentinel} class="tk-sentinel">{#if loading && items.length}Loading…{/if}</div>{/if}
