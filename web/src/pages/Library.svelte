<script>
  // The whole collection, filtered by type; `gone` = only what YouTube no longer serves.
  import { qs } from "../lib/api.js";
  import { go, param, route } from "../lib/router.svelte.js";
  import VideoList from "../lib/VideoList.svelte";
  import { count } from "../lib/format.js";

  let { gone = false } = $props();
  const kinds = [["", "All"], ["video", "Videos"], ["short", "Shorts"], ["live", "Live"]];
  const sorts = [["newest", "Newest"], ["oldest", "Oldest"], ["added", "Recently archived"], ["title", "Title"], ["longest", "Longest"], ["shortest", "Shortest"]];
  const seen = [["", "Any"], ["false", "Unwatched"], ["true", "Watched"]];
  const kind = $derived((route.search, param("kind") || ""));
  const sort = $derived((route.search, param("sort") || ""));
  const watched = $derived((route.search, param("watched") || ""));
  let total = $state(null);
  const path = $derived(`/videos${qs({ kind, sort, watched, gone: gone ? "true" : "" })}`);
  // Change one of the URL's choices, keep the others.
  const pick = (k, v) => go(`${route.path}${qs({ kind, sort, watched, [k]: v })}`, { replace: true });
</script>

<div class="tk-section-head">
  <h2>{gone ? "Gone from YouTube" : "Library"}</h2>
  {#if total !== null}<span class="n">{count(total, "video")}</span>{/if}
</div>
{#if gone}<p class="tk-hint">Videos YouTube no longer serves (private, deleted, members-only) that this archive kept.</p>{/if}
{#snippet filters()}
  {#each kinds as [k, label]}
    <button class="tk-chip" class:on={kind === k} onclick={() => pick("kind", k)}>{label}</button>
  {/each}
  <span class="n">·</span>
  {#each seen as [w, label]}
    <button class="tk-chip" class:on={watched === w} onclick={() => pick("watched", w)}>{label}</button>
  {/each}
  <select class="tk-input tk-sort" value={sort || "newest"} onchange={(e) => pick("sort", e.currentTarget.value === "newest" ? "" : e.currentTarget.value)} aria-label="Sort">
    {#each sorts as [o, label]}<option value={o}>{label}</option>{/each}
  </select>
{/snippet}
<VideoList bulk {filters} {path} bind:total empty={gone ? "Nothing has disappeared from YouTube so far." : "No videos of this type."} />
