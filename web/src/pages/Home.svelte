<script>
  // Continue watching, then the library in the order chosen here (newest uploads first unless changed; the choice
  // is remembered in this browser).
  import { get, qs } from "../lib/api.js";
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
</script>

{#if cont.length}
  <section class="tk-section">
    <div class="tk-section-head"><h2>Continue watching</h2></div>
    <div class="tk-row">{#each cont as v (v.id)}<VideoCard {v} mine={mine[v.id]} />{/each}</div>
  </section>
{/if}
<section class="tk-section">
  <div class="tk-section-head">
    <h2>Videos</h2>{#if total}<span class="n">{total}</span>{/if}
    <select class="tk-input tk-sort" value={sort} onchange={(e) => pick(e.currentTarget.value)} aria-label="Order">
      {#each sorts as [o, label]}<option value={o}>{label}</option>{/each}
    </select>
    <a class="more" href="/library">Library</a>
  </div>
  {#key path}<VideoList {path} bind:total empty="The library is empty. Add a video from Downloads, or run tubekeep add <url>." />{/key}
</section>
