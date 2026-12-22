<script>
  // Continue watching, then the library in the order chosen here (newest uploads first unless changed; the choice
  // is remembered in this browser).
  import { get, qs } from "../lib/api.js";
  import Head from "../lib/Head.svelte";
  import Icon from "../lib/Icon.svelte";
  import Sort from "../lib/Sort.svelte";
  import VideoCard from "../lib/VideoCard.svelte";
  import VideoList from "../lib/VideoList.svelte";

  let cont = $state([]);
  let mine = $state({});
  let total = $state(null);
  const sorts = [
    ["newest", "Recently uploaded"], ["added", "Recently archived"], ["oldest", "Oldest uploads"],
    ["title", "By title"], ["longest", "Longest"], ["shortest", "Shortest"],
  ];
  const KEY = "tubekeep.home.sort";
  let sort = $state(sorts.some(([o]) => o === localStorage.getItem(KEY)) ? localStorage.getItem(KEY) : "newest");
  const path = $derived(`/videos${qs({ sort: sort === "newest" ? "" : sort })}`);
  function pick(o) {
    sort = o;
    localStorage.setItem(KEY, o);
  }
  $effect(() => {
    get("/continue")
      .then(async (c) => {
        cont = c;
        if (c.length) mine = await get(`/mine?ids=${c.map((v) => v.id).join(",")}`);
      })
      .catch(() => {});
  });
  // Watched, or started over: it no longer waits to be finished.
  const changed = (what, v) => ["watched", "unwatched", "deleted"].includes(what) && (cont = cont.filter((x) => x.id !== v.id));
</script>

{#snippet name()}
  <h1 class="tk-home-name"><span class="tk-logo ground" data-phone><Icon name="mark" size={12} /></span><span class="phone-off">Home</span><span data-phone>tubekeep</span></h1>
{/snippet}
<Head {name} />
{#if cont.length}
  <section class="tk-section">
    <div class="tk-section-head"><h2>Continue watching</h2></div>
    <div class="tk-row">{#each cont as v (v.id)}<VideoCard {v} mine={mine[v.id]} {changed} />{/each}</div>
  </section>
{/if}
<section class="tk-section tk-feed">
  <div class="tk-section-head">
    <h2>Videos</h2>{#if total}<span class="n">{total.toLocaleString()}</span>{/if}
    <span class="tk-grow"></span>
    <a class="tk-btn" href="/library">Library</a>
    <Sort value={sort} {sorts} onpick={pick} />
  </div>
  {#key path}<VideoList view="grid" {path} bind:total empty="The library is empty. Add a video with Add, subscribe to a channel, or run tubekeep add <url>." />{/key}
</section>
