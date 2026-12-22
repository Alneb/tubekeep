<script>
  // The whole collection, filtered by type and by watched or not, in an order; `gone` = only what YouTube no longer
  // serves. The choices live in the address.
  import { qs } from "../lib/api.js";
  import { go, param, route } from "../lib/router.svelte.js";
  import Head from "../lib/Head.svelte";
  import Sort from "../lib/Sort.svelte";
  import VideoList from "../lib/VideoList.svelte";
  import { count } from "../lib/format.js";

  let { gone = false } = $props();
  const kinds = [["", "All"], ["video", "Videos"], ["short", "Shorts"], ["live", "Live"]];
  const seen = [["false", "Unwatched"], ["true", "Watched"]];
  const kind = $derived((route.search, param("kind") || ""));
  const sort = $derived((route.search, param("sort") || ""));
  const watched = $derived((route.search, param("watched") || ""));
  let total = $state(null);
  const path = $derived(`/videos${qs({ kind, sort, watched, gone: gone ? "true" : "" })}`);
  // Change one of the address's choices, keep the others.
  const pick = (k, v) => go(`${route.path}${qs({ kind, sort, watched, [k]: v })}`, { replace: true });
  const order = (o) => pick("sort", o === "newest" ? "" : o);
</script>

<Head title={gone ? "Gone from YouTube" : "Library"} n={total === null ? null : count(total, "video")}><Sort value={sort} onpick={order} /></Head>
{#if gone}<p class="tk-hint">Videos YouTube no longer serves (private, deleted, members-only) that this archive kept.</p>{/if}
{#snippet filters()}
  {#each kinds as [k, label]}
    <button class="tk-chip" class:on={kind === k} aria-pressed={kind === k} onclick={() => pick("kind", k)}>{label}</button>
  {/each}
  <span class="gap"></span>
  {#each seen as [w, label]}
    <button class="tk-chip" class:on={watched === w} aria-pressed={watched === w} onclick={() => pick("watched", watched === w ? "" : w)}>{label}</button>
  {/each}
{/snippet}
<VideoList bulk {filters} {path} {sort} onsort={order} bind:total icon={gone ? "gone" : "library"}
  empty={kind || watched ? "No video fits these choices." : gone ? "Nothing has disappeared from YouTube so far." : "The library is empty. Add a video with Add, or subscribe to a channel."} />
