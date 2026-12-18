<script>
  // Continue watching, then the newest videos in the library.
  import { get } from "../lib/api.js";
  import VideoCard from "../lib/VideoCard.svelte";
  import VideoList from "../lib/VideoList.svelte";

  let cont = $state([]);
  let mine = $state({});
  let total = $state(null);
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
  <div class="tk-section-head"><h2>Recently uploaded</h2>{#if total}<span class="n">{total}</span>{/if}<a class="more" href="/library">Library</a></div>
  <VideoList path="/videos" bind:total empty="The library is empty. Add a video from Downloads, or run tubekeep add <url>." />
</section>
